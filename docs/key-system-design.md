# Winia Key System Design (Final)

> Branch: `key-stability-research`
> Status: **implemented** (396 unit tests all green + 29 demos verified in practice)
> Design evolution: the first draft proposed "compile-time replacement of remember/next_key/animate with numbered versions" — during implementation, per-base independent counting proved to solve the root cause of drift, so **the replacement mechanism was dropped and only statement injection kept** (final; see §9 evolution record); later additions: the seq chain hash (fixes scroll freeze) and overlay active parameterization (fixes flicker/cannot-close).

---

## 1. Background and Problem

### 1.1 What key does

key is the composition system's **cross-frame identity** — composition, materialization, and layout all recover objects by key:

| Phase | Recovered by key | Location |
|---|---|---|
| Composition | `start_slot(key)` matches the slot (Enter/Skip) | composer.rs |
| Composition | `remembered.get(key)` recovers State | composer.rs |
| Materialization | `prev_node_by_key` restores/reuses the node | materialize.rs |
| Materialization | `prev_nodes.get(key)` restores the measure cache | materialize.rs |
| Layout | `find_node_id_by_slot_key` restores focus | node.rs |
| dirty propagation | `mark_dirty_path_scope(key)` | composer.rs |

**How far an invalidation spreads** (the one place winia is deliberately coarser than Compose): a
`State` write marks the slot that READ it plus every ancestor on the path to it — the ancestors are
marked so the walk can reach the reader at all (a clean group's body does not run, so its children are
never visited). When the reader is a SCOPE (a `#[composable]` body reading state outside any container
group), the scope's DIRECT children are marked with it, and nothing deeper. That one extra level exists
because winia cannot compare a value captured by a closure the way Compose compares a lambda parameter:
`let v = state.get(); Child::new().build(ctx, |ctx| … v …)` must re-enter `Child` or it keeps rendering
the value it captured last frame. Compose invalidates only the reading scope. A component whose body
feeds values that cannot be compared at all (fresh `Arc<dyn Fn>` callbacks, as `NavigationSuiteScaffold`
hands its items) asks for the whole subtree with `ComposeCtx::mark_subtree_dirty()`.

**An unstable key = all three phases misaligned**.

### 1.2 Drift root cause and the fix

**Old mechanism**: the in-statement ordinals of remember/next_key were counted by the runtime (`remember_path_counters`, counted per base and cleared every frame) — a conditional branch (`if show_placeholder`) inserting/removing a remember shifts the ordinals of later remembers with the **same base** → key drift → the wrong object is reused (the placeholder reuses the empty-input node's `[0,0]` measure cache → renders invisibly).

**Fix (two independent mechanisms combined)**:

1. **Statement ids fixed at compile time** (the macro injects `enter_stmt(id)`) → base = fnv(scope, statement id, iteration seq) is determined at compile time — remembers in different statements have **different bases**, and ordinals are counted **independently per base** (`path_counters`/`remember_path_counters` per-base) — inserting/removing one remember only affects later remembers **within the same statement**; no cross-statement drift.
2. **Within the same statement**, a change in the number of remembers → ordinal shift → key change → **state reset** (same semantics as Compose: predictable, no conflicts).

### 1.3 Lessons from practice (text-field-v2)

- placeholder `show_placeholder` toggling → remember ordinal shift → the alpha State is recreated every frame → the animation restarts from 0 every frame → continuous recomposition
- Fix path: `ctx.key(role)` explicitly pins the base (slot) + macro-izing the component build (`#[composable]` — internal statement injection)
- Conclusion: **cross-statement ordinal shifts are a bug (eradicated by per-base counting); within-statement shifts are Compose semantics (reset)**.

---

## 2. Core Principles

1. **Every key derives from the "call-site key"** — a component instance does not generate its own key; the position calling it decides (same semantics as Compose)
2. **Call-site base fixed at compile time**: `fnv(scope hash, statement id, iteration seq)` — the macro injects the statement id; iteration seq = **fnv hash of the full child_counters chain of the slot tree** (position, not execution count — start_slot runs unconditionally every frame, so Skip/Enter alternation while scrolling does not drift)
3. **In-statement ordinals allocated independently per base** (per-base counter) — no drift across statements; multiple instances within one statement are distinguished by the per-base ordinal + iteration seq together
4. **No stable key source → panic** — silent degradation is not allowed
5. **Lists/dynamic structures**: the user provides an explicit fallback via `ctx.key()` (Compose semantics)

---

## 3. Anatomy of a key

```
final key  = mix_key(base, per-base ordinal)     = fnv(base, ordinal), full 64-bit mix
base       = call-site chain hash (fixed at compile time)    ← identity source
ordinal    = the Nth call under this base (runtime, per-base independent count) ← distinguishes instances within one statement
```

⚠ Concatenation schemes are unusable: `(base << 32) | sequence number` discards the high 32 bits of base and `base high 32 bits | sequence number` discards the low 32 bits — the identity space shrinks to 2^32 (birthday paradox: ~50% collision probability after ~4300 call sites; checkbox loop children collide immediately). `mix_key = fnv(base, sequence number)` mixes the full 64 bits and loses no entropy.

**Iteration seq (multiple instances in a for loop)**: `enter_stmt`'s seq component = the fnv hash of the full `child_counters` chain of the slot tree (`sibling_position`). The chain includes the parent-level index — statements inside a content closure hash differently per row → no collisions between rows. The position is stable across frames (start_slot runs unconditionally every frame), so Skip/Enter alternation on some rows while scrolling does not drift (replacing the old execution count — the count was cleared every compose + not executed on Skip frames → drift → dup-key; root cause of the animation_demo scroll freeze).

**The three sources of base (by priority)**:

| Source | Value | Stable |
|---|---|---|
| `ctx.key(id)` explicit scope | fnv(id, call chain) | ✅ guaranteed by the user |
| Macro-injected statement (`enter_stmt`) | fnv(scope, statement id, iteration seq) | ✅ fixed at compile time |
| None → **panic** | — | fail-fast |

**The key to instance isolation**: base uses the **call chain** (top of STMT_STACK = the call-site statement) — after component methods are macro-ized, all 16 fields share the **same in-component statement id/scope**, and only the **parent call site** (a separate statement id inside the content closure) differs — `start_scope_callchain`'s key = try_stable_base() (the parent call-site chain) → multi-instance isolation.

---

## 4. Macro Design (inject only, no replacement)

### 4.1 What the macro does

**`#[composable]` expansion (all injection, no replacement)**:

```rust
// Source
#[composable]
fn my_ui(ctx: &mut ComposeCtx) {
    let a = ctx.remember(|| 0);
    let b = ctx.animate_float_as_state(1.0, spec);
    Column::new().build(ctx, |ctx| { Text::new("x").build(ctx); });
}

// Expanded
fn my_ui(ctx: &mut ComposeCtx) {
    let __composable_scope = ctx.start_scope_callchain(fn_hash);  // RAII scope
    let a = { let __stmt_guard = ctx.enter_stmt(0u32); ctx.remember(|| 0) };
    let b = { let __stmt_guard = ctx.enter_stmt(1u32); ctx.animate_float_as_state(1.0, spec) };
    {
        let __stmt_guard = ctx.enter_stmt(2u32);
        Column::new().build(ctx, |ctx| {
            { let __stmt_guard = ctx.enter_stmt(3u32); Text::new("x").build(ctx); }  // also injected inside the content closure
        });
    }
}
```

- **`ctx.remember` / `ctx.next_key` / `ctx.animate_*_as_state` kept as-is** — no replacement, no `_at` variants (final; see §9)
- Statement ids (0/1/2/3...) fixed at compile time in source order — structural changes do not drift
- Iteration seq: `enter_stmt` uses the **fnv hash of the full child_counters chain of the slot tree** (`sibling_position`) — start_slot runs unconditionally every frame (Skip frames included) → the position is stable across frames and **does not drift with execution count** (replacing the old execution count — Skip/Enter alternation while scrolling made the execution count drift → seq ≠ iteration position → key drift → dup-key panic; root cause of the animation_demo scroll freeze). The chain includes the parent-level index: statements inside a content closure hash differently per row → no collisions between rows

### 4.2 The two injection modes

**Mode A: `#[composable]` (full injection, default)**

- RAII scope (`start_scope_callchain`, Drop ends the scope automatically — supports return values / early return)
- Every statement **containing a ctx call** gets `enter_stmt(id)` injected (smart injection — pure-calculation statements get zero guards)
- Recursively injects content closure bodies (parameter name == ctx_ident)
- Fits: complex UI functions, component build methods

**Mode B: `#[composable_keyed]` + `keyed_stmt!` (lightweight)**

```rust
#[composable_keyed]                  // injects only the RAII scope, not the statement id
fn light_ui(ctx: &mut ComposeCtx) {
    let x = ctx.remember(|| 0);      // the scope provides a stable base
    keyed_stmt!({                    // marks the statement → injects enter_stmt (including recursion inside the block)
        Text::new("x").build(ctx);
    });
}
```

- When expanded, `keyed_stmt!` **recursively injects the statements inside the block** (attribute macros cannot see function-like macro content — keyed_stmt does its own injection); sibling components and nested content closures inside the block all get statement ids
- Statement ids start numbering from **call-site position hash + 1** (offset) — different keyed_stmt call sites do not step on each other, and do not collide with the id of keyed_stmt's own guard (= the position hash)
- A next_key inside an unmarked component call has no stable source → runtime panic (fail-fast)

### 4.3 Designating the composable parameter name

`#[composable(c)]` / `#[composable_keyed(c)]` designate the composable parameter identifier (default `ctx`):

```rust
#[composable(c)]
fn my_ui(c: &mut ComposeCtx) {
    c.remember(|| 0);
    Column::new().build(c, |c| { ... });   // the content closure parameter name must follow c
}
```

- Content closure recognition = closure parameter name == the macro's ctx_ident (an explicit contract, no guessing) — `|c|` gets injected, `|ctx|` does not
- `keyed_stmt!` supports a prefix: `keyed_stmt!(c; { ... })` (plain blocks default to `ctx`)

### 4.4 RAII scope (supports return values)

- `start_scope_callchain(fallback)`: key = try_stable_base() (the call chain) or fallback (empty call chain — tests / composition top level)
- `ScopeGuard` Drop → end_scope — supports functions returning values and early return (fixes the leak hazard of explicit end_scope)
- fn_hash = fnv(signature@source location) — methods with identical signatures (build on different structs) are distinguished by source location

### 4.5 Smart injection (reducing expansion bloat)

**Principle: only statements "containing a ctx composable call" get `enter_stmt` injected** — pure-calculation statements get zero guards and zero expansion:

```rust
// Injected (contains ctx) — enter_stmt(id)
{ let __stmt_guard = ctx.enter_stmt(3); TextField::new(...).build(ctx); }
{ let __stmt_guard = ctx.enter_stmt(9); let a = ctx.remember(|| 0); }

// Not injected (pure computation) — zero guards
let w = width - 32.0;
let label = format!("{} items", count);
```

- `stmt_uses_ctx` decides recursively (method receiver / call arguments / content closures / control-flow bodies)
- The decision errs conservative, and is safe in direction: **a missed detection ends in panic (safe); over-injection is harmless (performance)**

---

## 5. Determining a stable key

```rust
pub(crate) fn try_stable_base(&self) -> Option<u64> {
    if let Some(&k) = self.key_override_stack.last() {
        // ctx.key(id): the explicit id is mixed with the call chain (**no iteration seq** — when a list
        // reorders, the same id changes position but keeps its base, so the fallback stays stable; 16 fields with the same role are isolated by scope_src/sid,
        // and multiple instances are distinguished by the per-base counter)
        Some(fnv(k, chain_hash_no_seq().unwrap_or(0)))
    } else {
        chain_hash()   // top of the STMT_STACK (the macro-injected statement) → fnv(scope, statement id, iteration seq)
    }
}
```

- **Stable = the current call site sits on a compile-time-known key chain** (macro-injected statement / ctx.key scope)
- No stable source → `panic_no_stable_key` (fail-fast, with actionable information)
- Test path (cfg!(test)): degrades to a path hash (tests control their own structure; drift is the tests' responsibility)

---

## 6. Three layers of fallback

| Layer | Check | Result |
|---|---|---|
| Compile time (macro) | statement injection + `#[composable(c)]` parameter-name validation | injected means stable; parameter-name mismatch → compile-time panic |
| Runtime (composer) | `try_stable_base` | stable source present = continue; absent = **panic** (with fix options) |
| Materialization (defense) | `collect_node_keys` dup-key detection | two nodes with the same slot_key = **panic** (with node position/size) |
| Compose tail (invariant repair, `compose()`) | `prune_stale_child_links` (`core/materialize.rs`) | **Slot identity rule**: a node must be reachable from `arena.root` or from `transition_layer` — exactly once. A detached flight ghost is a legitimate root, so the layer seeds the walk. Listings owned by an unreachable parent are stale and are cleared; a repeated child index inside a reachable parent collapses to one. It runs for EVERY composer on EVERY compose — the call sits in `compose()` right after `retain_shared_sources`, not inside a hook that can return early — and BEFORE the prev drain, so a stale listing's node is still reclaimed. `parent_id` is deliberately NOT consulted: a measured case had it naming a node that no longer existed. |

---

## 7. Component Macro-ization Inventory (Current State) — What Needs Macro-izing

### 7.1 Criteria (both conditions must hold)

**Macro-izing = the component becomes a "self-contained composition unit"**. Prerequisites:

1. **It uses `remember`/`next_key`/`animate_*` internally** — otherwise macro-izing is pointless (adds scope/injection overhead for nothing)
2. **Invalidation of internal State need not be perceived by the parent container** — macro-izing introduces an internal scope that becomes the dependency-registration target; if an internal `State.get()` invalidation must bubble up to the parent (the parent re-runs), the internal scope intercepts it → the parent Skips → the logic breaks

**Practical test**: look at who "needs to know" about the dependencies registered by internal `State.get()` — only itself → macro-ize; the parent / content closure needs to know → do not macro-ize.

### 7.2 Current inventory (verified in practice)

| Category | Components | Status |
|---|---|---|
| Self-contained leaf/interactive components | Text/Button/Card/Checkbox/TriStateCheckbox/`checkbox_impl`/Icon/IconButton/IconToggleButton/Image/RichText/SelectionContainer/Switch/TextField/Window `build` | ✅ `#[composable]` |
| effect | `LaunchedEffect::build`/`DisposableEffect::build`/`remember_coroutine_scope`/`observe_watch`/`attach_cleanup` | ✅ `#[composable]` |
| overlay | Popup/Dialog/DropdownMenu `build` | ✅ `#[composable]` |
| **Layout containers** | **Column/Row/Stack** | ❌ **not macro-ized** — top-level `State.get()` in the content closure (e.g. ps computation) must register on the container itself (child change → container Enters → content re-runs); macro-izing introduces an internal scope that intercepts → parent Skips → the linkage breaks (checkbox_demo's select-all not propagating was exactly this; that demo has been rebuilt and now derives the parent state inside the container's content closure per this rule) |
| **Animation containers** | **AnimatedVisibility/Crossfade/AnimatedContent/AnimatedSize** | ❌ **not macro-ized** — the internal `progress.get()` per-frame check (fade-out finished/removed) needs the parent container to re-run every frame; macro-izing → parent Skips → the check freezes → stale content/broken animation |
| **Containers passing caller closures through** | **Chip (`build_chip`)/SplitButtonLayout** | ❌ **not macro-ized** — `label`/`leading`/`trailing` are caller closures passed as-is to the theme scope; top-level `State.get()` in the closure only refreshes if registered on the parent container. Both do use `animate_*`/`remember` internally, but that state is consumed by the component itself (satisfying conditions 1 and 2); the closures themselves do not enter the component scope |

**Lesson learned**: container-type components (with a content closure whose internal state dependencies must bubble to the parent) **must not be macro-ized**; leaf/self-contained components (internal state consumed only by themselves) **benefit greatly from macro-izing**. The 16 macro-ized components + effect + overlay all satisfy both conditions.

**Measured counts** (counted by **file**, not the same basis as the 16 counted by **component** in the previous line — one file can contain multiple macro-attributed functions): 45 files under `components/` contain a restartable group, 39 of them `#[composable]`; the 6 not macro-ized are the four animation containers + `chip` + `split_button` (counted by actual attribute lines, ignoring mentions in comments). Layout containers Column/Row/Stack are not in this count — they live under `layout/`. `docs/component-authoring.md` §1.2 records the same numbers.

**`start_restartable_group` is not a scope**: it only `push`es a key grouping and `set_current_scope(false)` (`runtime/composer/engine.rs`), establishing no composition scope. So for the components in the last three rows of the table above, even if they use `remember`/`animate_*` internally, "internal state consumed by the component itself" and "the dependency-registration target of the closures" remain two different things — adding `#[composable]` would insert, out of thin air, exactly the scope layer the latter forbids.

### 7.3 Overlay lifecycle (Popup/Dialog parameterization)

**Popup/Dialog must be parameterized with `new(visible)`** (aligning with `DropdownMenu::new(expanded)`) — build **always executes** and calls `ctx.record_overlay_active(id, visible)` to record the active state:

- **Explicit close** (`visible=false`) → sync_overlays **deletes** on active=false (triggering on_dismiss first)
- **Registrant Skip** (a frame where the main tree is unchanged; build did not execute → no record this frame) → **kept**

**Why not wrap with `if visible { Popup::new()...build() }`**: when build does not execute, a main-tree Skip frame and an explicit close are **indistinguishable** at the slot layer — the old implementation inferred closing from recomposed+alive, misjudged Skip frames as closes → deleted → rebuilt next frame → **flicker** (root cause of the overlay_demo Popup flicker). Recording active explicitly during composition is the only correct solution.

---

## 8. Versus Compose

Source of the Compose side: `compose-runtime` 1.12.1, read from
`runtime-android-1.12.1-sources.jar` (`SlotTable.kt`, `Composer.kt`, `GapComposer.kt`,
`Composables.kt`). The in-repo `reference/compose/` tree does not carry the runtime module — it
holds foundation, material, material3 and animation-core only, and those contain no
compiler-generated group calls — so nothing in this section comes from it.

**The two systems agree that a position's identity is fixed at compile time, and disagree on what
that identity is used for.** Compose derives it from the source location; winia derives it from a
statement ordinal (§8.4). And where Compose spends that identity only on finding the *group* —
inside a group its remembered values are addressed by a sequential cursor — winia spends it on
every remembered value, because a macro cannot address a slot by position.

### 8.1 What Compose does

The contract on every group-open call states it plainly — `Composer.startRestartGroup(key: Int)`,
`startReplaceGroup`, `startMovableGroup`, `startReplaceableGroup`:

> `@param key A compiler generated key based on the source location of the call.`

The runtime never computes this key. The Kotlin compiler plugin emits it as a constant and the
runtime consumes it. Consequences worth knowing:

| mechanism | Compose implementation | where |
| --- | --- | --- |
| Group match | Same position at the same index reuses the group with no lookup at all; a mismatch builds a `GapPending` from the previous frame's sibling keys | `GapComposer.start` |
| Sibling index | `keyMap` is `by lazy`, so a run that stays in position never pays for building it | `GapPending.keyMap` |
| Lookup on mismatch | `keyMap.removeFirst(joinedKey)` — an exact-key multimap over the previous frame's siblings, consumed in generation order | `GapPending.getNext` |
| Skip body | `shouldExecute` / `skipToGroupEnd` walk the reader to the group's end; the body never runs | `GapComposer.shouldExecute` |
| Remembered values | `remember` → `Composer.cache` → `nextSlotForCache` → `SlotReader.next`, i.e. **`slots[currentSlot++]`** — a position in the group, no key, no hash | `Composables.kt`, `GapComposer.cache`, `SlotTable.next` |
| Explicit `key()` | The runtime function body is just `block()`; the compiler rewrites the call into `startMovableGroup(reuseKey, dataKey)` | `Composables.kt` |
| Loop instances | `rGroupIndex` (this group's ordinal among its parent's children) is folded into `compositeKeyHashCode` | `GapComposer.updateCompositeKeyWhenWeEnterGroupKeyHash` |
| `sourceInformation` | Tooling only, participates in no key, and is documented as safe for R8 to strip | `Composer.sourceInformation` |

The rows most often misread are the last one and the derived hash. `sourceInformation` is not the
key source — the key is the separate `key: Int` parameter. And `currentCompositeKeyHash` (not listed
above because it is an output, not a mechanism) is a *derived* hash for callers that need to map
externally stored state onto a location; it is not what the slot table matches on.

### 8.2 What winia does, side by side

| dimension | Compose 1.12.1 | winia |
| --- | --- | --- |
| Call-site key | Compiler-generated constant, derived from the source location | Macro-injected statement id, derived from an incrementing counter |
| Key priority | Source location | Statement ordinal (see 8.4) |
| Remembered value | Sequential slot inside the group (`slots[currentSlot++]`) | `HashMap<slot_key, value>`, probed by key |
| Per-statement ordinal | Compiler group stack | Per-base runtime counter (`path_counters`), independent per statement |
| Loop instance | `rGroupIndex`, folded into the composite hash | FNV over the `child_counters` chain (`sibling_position`), stable across frames |
| Explicit key | `key(keys...)`, rewritten at compile time | `ctx.key(id, ..)`, pushed on `key_override_stack` at runtime |
| Reuse index build | `keyMap` built lazily, only on a position mismatch | `prev_node_by_key` rebuilt after every `layout()`, plus a refill in `Composer::compose` when a second compose in one frame finds it drained |
| Node reuse | Group match, then `MoveNode` / `InsertNode` changes | `prev_node_by_key` lookup, then a child-count structural signature, then rebuild |
| State reset on structural change | Yes, and predictable | Yes, and predictable |
| Failure mode when no stable key exists | None — the compiler always produces one | Runtime panic (`panic_no_stable_key`), by design |

### 8.3 Why winia cannot use the sequential cursor

This is the root of the divergence, not a difference in ambition.

Compose can address a remembered value by position because the compiler plugin owns code
generation for the whole function body: it knows how many slots the group contains and which one
the current call is. `cache()` therefore needs only a cursor increment.

A `#[composable]` attribute macro sees syntax, not types or generated code. It can wrap a statement
and it can rewrite an expression, but it cannot make the runtime know "this is the third slot of
this group" without threading that number through every call. The runtime alternative — a unique
key per position plus a map — is what winia uses. The cost is a hash probe per remembered value
and a key computation per `next_key()`; the gain is an attribute macro of a few hundred lines
instead of a compiler backend, with no migration for caller code. §9 records that the
compile-time-replacement variant was built and then dropped for this reason.

### 8.4 Open difference: ordinal, not location

The Compose contract is "based on the source location"; winia's statement id is a counter. The
consequence is worth stating explicitly because it is easy to mistake for a bug:

`inject_stmt_ids` increments its counter for **every** statement and only then decides whether the
statement mentions `ctx`, so a statement that produces no guard still consumes an id. Inserting a
pure-calculation statement in the middle of a `#[composable]` body therefore shifts every later
id by one, and with it every later key: `remember`ed state at those positions is rebuilt,
animations restart, nodes are re-created. Measured on a body covering every statement form: 19
guards carried ids up to 40, the gaps being exactly the statements that were skipped.

Two properties bound the damage. Ids are stable across **runtime** structure: whether an `if`
branch or a list item is taken this frame does not move any id, so what the counter makes fragile
is source editing, not composition. And the tail expression of a body is deliberately left
unwrapped (wrapping it would turn the block's value into `()`), so it carries no id of its own; its
inner blocks are still injected.

Deriving the id from `Span::start()` (line, column, via `proc-macro2`'s `span-locations`) would
match Compose's stated contract and make an unrelated edit cost nothing. Both halves of that were
measured on stable:

- A statement written by the user reports its real position, so positions distinguish siblings
  (`5:4`, `6:4`, `7:4`, `8:4`, `12:4` for a five-statement body).
- A statement **synthesised by a macro** reports the position of the `parse_quote!` site inside the
  macro, not of the user's code — measured `3:0..3:20`, a legal-looking coordinate that carries no
  user meaning. Every synthetic statement in one expansion therefore reports the *same* position.

That second result is the reason this is not a drop-in change. A position id needs an explicit
collision rule — a same-position counter mixed into the id, plus a fallback to the ordinal when a
position is the macro's own — or a generated body would collapse every one of its statements onto
one key. The migration also reprices every existing key once, so it belongs to a deliberate change
rather than a drive-by edit.

---

## 9. Design Evolution Record (2026-08-12)

**First draft position** (old version of `docs/key-system-design.md`): macro-replace remember/next_key/animate with compile-time numbered versions (`remember_at(FN_HASH, SID, SEQ)` three params + 7 animate `_at` variants) — "zero runtime ordinal allocation".

**Implementation conclusion**: the replacement mechanism was **dropped** — per-base independent counting already eradicates cross-statement drift (§1.2), and within-statement ordinal changes are Compose semantics (reset). The replacement mechanism would introduce the three params fn_hash/sid/seq, 7 animate `_at` variants, and a macro replacer (~300 lines) — high complexity, limited benefit.

**Final design**:

- The macro only does **statement injection** (enter_stmt + RAII scope) — conceptually the simplest ("call-site position = key identity")
- `remember`/`next_key`/`animate_*_as_state` **kept as-is** — no `_at` variants, no fn_hash/sid/seq
- Runtime `try_stable_base` + per-base ordinals are the only key source
- Added: `#[composable(c)]` parameter-name designation, the `keyed_stmt!(c; ...)` prefix, and keyed_stmt recursive injection inside the block
- Benefit: macro code roughly halved (-300 lines of replacer), API surface unchanged (zero migration for user code), lower risk

**Evolutions retained** (vs. the first draft):

| Evolution | Description |
|---|---|
| scope key = call-chain hash | `start_scope_callchain` — multi-instance isolation implemented at the scope layer (first draft used a signature hash) |
| fn_hash = signature@source location | distinguishes build methods with the same signature on different structs |
| `ctx.key()` mixes the call chain | the same id across call sites (16 fields with the same role Label) does not collide |
| `compose!` macro | root closure for test/nested scenarios (line:column hash) |
| dup-key materialization panic | debug warning upgraded to a hard panic (fail-fast) |

**2026-08-13 addendum (evolutions after the scroll-freeze and overlay fixes)**:

| Evolution | Description |
|---|---|
| **iteration seq = slot-tree chain hash** | `enter_stmt`'s seq changed from an "execution count" (STMT_SEQ, cleared every compose + not executed on Skip frames → scroll drift → dup-key) to the **fnv of the full child_counters chain** (`sibling_position`) — start_slot runs unconditionally every frame → position stable across frames. Removed STMT_SEQ/SCOPE_SRC_STACK. Fixes animation_demo scroll freeze (WS reproduced 60 scrolls → 0 dup-key) |
| **mix_key full 64-bit mix** | key = `fnv(base, sequence number)` (`mix_key`) — concatenation schemes (`<< 32` or `high 32 bits |`) both truncate base to a 32-bit identity space (high collision probability at 2^32); mixing loses no entropy (found in review, `acf3e6a`) |
| **overlay active parameterization** | Popup/Dialog changed to `new(visible)` (aligning with DropdownMenu::new(expanded)) — build always executes + `record_overlay_active` records active during composition; sync deletes when active=false (explicit close), keeps when no record (Skip frame). Fixes overlay flicker (retain mis-deleting) + Dialog cannot close |

---

## 10. References

- Existing implementation: `try_stable_base`/`panic_no_stable_key` (composer.rs), `enter_stmt`/`start_scope_callchain` (composer.rs), `collect_node_keys` (materialize.rs)
- Macro implementation: winia-macros `#[composable]`/`#[composable_keyed]`/`keyed_stmt!`/`compose!`/`app_root!`
- Lessons from practice: `docs/developer-guide.md` 5.3 Stable Key
