# Modifier Node (open extension point, merged into `v2`)

> Status: merged into `v2` (`4ca3aea`, fast-forwarded from `17962ee`, 9 commits).
> Real migrations total 12 nodes (2026-09): Slider track (the first) → ProgressIndicator ×4 →
> Divider ×1 → wavy ×4 + loading ×1 → Scrollbar ×1 (`ScrollbarNode`, shared by the three
> Vertical/Horizontal/Lazy components). Anonymous `.draw()` closures in production code are down to zero
> (the residue is only dual-path test comparisons + the non-Modifier `sw.draw`/`paragraph.draw`).
> Goal: turn the Modifier from a "closed enum" into
> an "open node" — third parties can implement custom behavior without touching the core.
>
> Background: `ModifierElement` is a `pub(crate)` closed enum (`modifier.rs`) with 50+ variants,
> with all behavior scattered across four match sites: `measure_node` / `render_pass1` / `hit_test` / `app.rs`.
> Adding a new behavior = edit the enum + edit four sites + a full rebuild; outside authors cannot write custom behavior.

## 1. Design: dual-track coexistence

```text
Modifier { elements: Vec<ModifierElement>,   // old track: closed enum, internal implementation
           nodes: Vec<ModifierNode> }        // new track: open nodes, third-party extension
```

- The old builders (`background/clickable/on_pointer_event/…`) keep pushing enum elements as before, with zero behavior change.
- New extensions go through nodes: the five builders `draw_node / click_node / pointer_node / key_node / layout_node`.
- `then` merges both tracks (`elements.extend + nodes.extend`).
- `param_eq` (the Skip decision): enums follow the existing rules + nodes compare `node_key()` sequences.
- Priority principle: **enum first, node fallback**. When an enum consumes an event on the same node in the same phase (returns true / hits),
  the node no longer receives it. This keeps the old behavior stable during migration.
- `debug` tree: `describe_modifier` appends `node(<key>)` entries, visible via the `t` command.

## 2. The five node kinds (Draw/Click/Pointer/Key/Layout-Type-A)

### DrawNode (draw) — the counterpart of Compose DrawModifierNode

```rust
pub trait DrawNode: Debug + Send + Sync {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect);
    fn node_key(&self) -> String { type_name::<Self>().into() }  // default; nodes with parameters MUST override
}
```

- Location: drawn uniformly after the enum chain in `render_pass1` (consistent with the comment after the P1-1 fix; before that the node
  drew first and the enum after, so mixing them got covered — fixed, regression test `node_track_draw_after_enum_background`).
  ⚠ Chain order is not preserved: enum content such as icons/images also draws before the node (the exact chain order waits for DrawWrapNode, §4.3).

- Location: the `render_pass1` background layer (drawn uniformly after the enum chain, same layer semantics as Background).
- Reuse: `render::draw_background_for_node(canvas, rect, color, shape)` is public,
  so custom backgrounds need not reimplement the drawing logic.
- Example: the `modifier.rs` test `TestBgNode` (the node equivalent of Background).

### ClickNode (click) — the counterpart of Compose clickable semantics

```rust
pub trait ClickNode: Debug + Send + Sync {
    fn on_click(&self);
    fn interaction(&self) -> Option<MutableInteractionSource> { None }
    fn node_key(&self) -> String { type_name::<Self>().into() }  // default; nodes with parameters MUST override
}
```

- First-only semantics (P1-2): per Modifier only the first ClickNode takes effect (matching the enum `on_click()`
  taking the first Clickable); the `node_clicks()` iterator is kept for future multicast (not enabled yet).

- Wiring: `fire_click_along_path` (shared by the main tree + overlays), the two press-ripple sites
  (`clickable_interaction().cloned().or(node_click_interaction())`),
  keyboard Enter/Space activation, and the debug `c` click. Five sites in total, all "fallback when the enum does not hit".
- Note: `clickable_interaction()` returns a `&` reference, which a node inside `Arc<dyn>` cannot provide —
  keep the original function and add the cloning `node_click_interaction()` alongside it. Do not try to unify the signatures.
- Example: the test `TestClickNode` (a counter; clicking twice = 2).

### PointerNode (raw pointer) — the counterpart of Compose PointerInputModifierNode

```rust
pub trait PointerNode: Debug + Send + Sync {
    fn on_pre(&self, _ev: &PointerEvent) -> bool { false }    // tunnel outside→in
    fn on_event(&self, _ev: &PointerEvent) -> bool { false }  // bubble inside→out
    fn node_key(&self) -> String { type_name::<Self>().into() }  // default; nodes with parameters MUST override
}
```

- Wiring: `dispatch_ptr_event` gains 3 lines each in tunnel/bubble (enum first, stop on consumption, same coordinate source).
- ⚠ Gesture routing isolation (P0-1): PointerNode does **not** participate in `has_gesture()` — gesture target selection
  only recognizes the TapOn/DragOn enums (including decorative nodes would steal the outer tap; fixed + regression test
  `pointer_node_does_not_steal_outer_tap_target`). PointerNode receives only raw
  down/move/up; attach the corresponding enum as well if you want gesture callbacks.
- Coordinates: the `ev.position` a node receives is the same local coordinates as enum handlers (scroll subtraction included).

### KeyNode (keyboard) — the counterpart of Compose KeyInputModifierNode

```rust
pub trait KeyNode: Debug + Send + Sync {
    fn on_pre(&self, _ev: &KbEvent) -> bool { false }    // tunnel root→focused
    fn on_event(&self, _ev: &KbEvent) -> bool { false }  // bubble focused→root
    fn node_key(&self) -> String { type_name::<Self>().into() }  // default; nodes with parameters MUST override
}
```

- Wiring: `dispatch_key_to_focus` gains 3 lines each in Preview/Bubble.
- Tests use a real PerWindow + Composer to assemble the tree (end-to-end, not bare nodes).

### LayoutNode Type A (constraint transform) — the counterpart of Compose LayoutModifier

```rust
pub trait LayoutNode: Debug + Send + Sync {
    fn transform(&self, inner: Constraints) -> Constraints;
    fn node_key(&self) -> String { type_name::<Self>().into() }  // default; nodes with parameters MUST override
}
```

- Insertion point: applied in series after resolved_size in `measure_node` (min/required can override the node).
- Purity MUST (P1-6): `transform` MUST be a pure function of "key parameters + State::get" —
  reading external mutable state is forbidden; constant folding caches by incoming, so impurity means stale. Dynamic values register layout dependencies via the inner `get`,
  avoiding compose-triggered re-measurement. Full take-over (Type B) is shelved (see §5).

### The node_key MUST rules (P1-3, same text in each trait's rustdoc)

- Nodes with parameters MUST override and include **all static visual parameters**; write-back channels (State write-backs) and
  transient animated values (per-frame progress/alpha) MUST NOT go into the key; callback fields are treated as equal.
- The default implementation returns the TypeId name (enough for parameterless nodes; forgetting to override with parameters causes silent false Skip hits).

## 3. Third-party usage (copy the shape)

```rust
use winia::modifier::{DrawNode, Modifier, Shape, Color};

#[derive(Debug)]
struct MyBadge { color: Color }

impl DrawNode for MyBadge {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        winia::render::draw_background_for_node(canvas, rect, &self.color, &Shape::Circle);
    }
    fn node_key(&self) -> String {
        format!("mybadge:{:?}", self.color)  // parameter change → Enter (must include all parameters)
    }
}

// Usage:
Modifier::new().size(48.0, 48.0).draw_node(MyBadge { color })
```

The `node_key` must include **all static visual parameters** (color/shape/switches/values); omitting one means a Skip
false hit (stale values linger). Write-back channels and transient animated values (per-frame progress/alpha) must be excluded —
they are read directly via `peek` at render time, and putting them in the key makes animations Enter every frame (P1-2). Closure/callback-type fields follow the enum
precedent — treated as equal (callback re-creation does not trigger Enter); to refresh on callback change, put a version number/
boolean switch into the key. The full MUST rules are at the end of §2.

## 4. Known limitations (deliberately not done)

1. ~~No LayoutNode~~ → ✅ landed (Type-A constraint transform, see §5).
2. ~~No onAttach/onDetach~~ → ✅ the convention is settled: **not needed**. A node does not hold composition-time State,
   the state is created by `remember` inside build and cloned into the node (State is an Arc). The state's life
   cycle follows the slot, and node removal is reclaimed with the slot. A render-time `get` registers no dependency (render is already outside the dependency frame,
   exactly like the enum Background color_fn) — state-driven updates rely on the build-time `get` registering
   compose/layout dependencies + render-time `peek` evaluation (measured: `node_track_stateful_draw_follows_state`).
   Wanting to register via `get` inside the node is a misunderstanding; do not open that door.
3. ~~No ordering semantics~~ → ✅ Partially resolved: **DrawWrapNode landed**
   (`exp/draw-wrap-node`, v2 2026-09). `DrawWrapNode` trait with `draw_before`
   (background layer, same slot as DrawNode) + `draw_after` (above children and
   above ripple, inside the scroll translate — same stack as ripple).
   `draw_after` receives `&Modifier` so shape inference (nearest Background/Border,
   same logic as `draw_ripple`) works unchanged. Verified by 4 pixel tests
   (`wrap_before_paints_at_background_layer` / `wrap_after_covers_background_layer` /
   `wrap_after_covers_child_text` / `wrap_after_covers_enum_ripple` incl. counter-proof
   without wrap) + 1 Skip key test (`wrap_node_key_drives_skip`).
   - Ripple migration: **still deferred, deliberately**. The mechanism is proven, but
     Ripple runs fine as an enum and migration buys zero user-visible change for
     1–2 days of load-bearing-wall work. Revisit when Ripple needs new semantics
     (e.g. new M3 ripple spec) or a real third-party indication demand appears —
     same "build when forced" rule that shelved LayoutNode-B.
4. **Trait object overhead**: one extra vtable + Arc per node. On the hot path (measure) a Type-A node
   only adds one transform call (MinWidth level, negligible overhead); the draw/input paths are acceptable;
   large-scale lists still need real measurement (unmeasured — do not assert).
5. ~~`padding(…).size(…)` in that order did not take effect~~ → fixed (2026-10-25). `padding` is a
   size step now (`SizeStep::Padding`, see the chain in section 5) and deflates the constraints in
   chain order, so `padding_vertical(16).size(200, 48)` reports **200x80** (as Compose does) and
   `size(200, 48).padding_vertical(16)` reports 200x48 (the padding is absorbed by the fixed size).
   `BottomSheetScaffold`'s snackbar slot is placed by its measured height, chain-order padding is
   correct now, and `a_snackbar_slot_that_pads_itself_is_measured_with_the_padding` lost its
   `#[ignore]` with the assertion changed to "placed by its padded extent" (584 = 720 - 56 - 80).
   - Window-inset padding is a chain step too (`SizeStep::InsetPadding`): each inset is resolved
     from the window state and consumed at its element's position, so it behaves exactly like
     element padding in every order. `consumeWindowInsets` is the consume-only step.

## 5. Next step: LayoutNode pre-research conclusions

Subject of the pre-research: `measure_node` (`layout/node.rs:1382-1715`). The constraint chain has 8 segments:

```text
incoming
 → resolved_size (Size/tighten, dynamic State evaluation + dependency registration)
 → min (MinWidth/Height, raises min, clamped by max)
 → required (RequiredSize, overrides directly, ⚠ must come after size)
 → fixed (Fixed/Dp/Px compatibility branch)
 → aspectRatio (derives a size from the current constraints and fixes the child's constraints to it — Compose's `AspectRatioNode`)
 → padding (offset(pad), child constraints shrink)
 → insets (windowInsetsPadding: resolved from the window state and consumed here, at its chain position)
 → fill (min=max, saves the viewport before scroll)
 → scroll (writes the viewport back to node fields; lazy keeps unbounded, ordinary switches to unbounded)
 → policy.measure / leaf branch
 → post-processing: add the padding back → clamp a scroll container back to its viewport → cache and report
```

### Conclusion: progress in two types, do not do full take-over at once

**Type A: constraint transform (do first, low risk)**

```rust
pub trait LayoutNode: Debug + Send + Sync {
    /// Takes incoming, outputs the constraints for the next stage (the counterpart of Compose LayoutModifier).
    fn transform(&self, inner: Constraints) -> Constraints;
    fn node_key(&self) -> String;
}
```

- Insertion point: after resolved_size and before padding (same as the existing chain order). Multiple Type-A nodes
  transform in series in mount order.
- Migratable: MinWidth/Height (raises min), RequiredSize (overrides), AspectRatio
  (handled separately in the post-measure segment; needs a second hook `adjust_size(size, inner) -> Size`).
- Constant folding: `cached_constraints` stores incoming, and node parameter changes already trigger dirty via
  `param_eq`/`node_key` — the folding semantics are naturally preserved, no extra design needed.
- Pilot suggestion: PaddingNode (the offset transform + the place-time offset; the two segments need to be paired).

**Type B: full take-over (do later, high risk)**

```rust
fn measure(&self, children: &[usize], inner: Constraints) -> (Size, Vec<Placement>);
```

- Conflict points: ① policy ownership (today the policy is an independent parameter passed by the component, separate from the modifier chain —
  who wins between a Type-B node and the policy?); ② place responsibilities (`policy.place`, the
  padding offset, and the offset mirror are three segments after measure; who runs them once Type B takes over?);
  ③ scroll side effects (viewport write-back, fling_limit, and lazy content sync are scattered along the chain,
  and a Type-B bypass loses the scrolling semantics).
- Recommendation: defer Type B. After Type A has validated the folding/dirty semantics, re-evaluate whether it is worth it.
  The current policy mechanism is already sufficient (custom layouts go through component-level MeasurePolicy, as in BadgedBox),
  and no real demand for modifier-level layout has been forced by a demo — do not build it for symmetry.

### Decision: Type A validated (`6464439`), Type B shelved

- Type-A pilot (MinWidthNode): static promotion works + constant folding is preserved + State-driven updates avoid
  compose-triggered re-measurement; all three pass. Insertion point after resolved_size (`layout/node.rs`).
- The three Type-B conflicts (policy ownership / place responsibilities / scroll side effects) are unresolved, and no real demand has
  forced it — not built for symmetry.

## 6. Test matrix

| Location | Cases | Coverage |
|---|---|---|
| `modifier::node_track_tests` | draw pixels / click reachable without enum / param_eq / then merging / pointer assembly+fingerprint / key assembly+fingerprint / layout static+folding / layout State-driven / stateful drawing+dependency convention | 9 items |
| `app::pointer_dispatch_coord_tests` | dual-track order+coordinates / enum-consumed blocking | 2 items |
| `app::key_node_dual_track_tests` | PerWindow end-to-end tunnel+bubble | 1 item |
| `slider::tests` | node_key full-parameter coverage / node pixel fidelity / debug-tree visibility (feature-gated) | 3 items |
| Full suite | `cargo test -p winia --lib` | 727 passing (`animate_scroll_to_item` is timing-sensitive flaky, see below) |

## 9. The first real migration: the Slider track (`SliderTrackNode`)

Migration target selection criteria: ① an anonymous closure (no name, no key, no debug visibility) ② many parameters
  (the Slider draws with 9 parameters; the old `CustomDraw` closure had no branch in `param_eq` → fell to
  `_ => false` → always **Enter** with redundant re-runs; P1-1 correction: the migration benefit is "eliminating redundant Enters"
  rather than "a precision loss from always Skip") ③ pixel tests as a backstop.
Switch meets ① but is deeply enum-coupled (14 match sites), Divider is too simple to be representative — Slider is the middle ground.

### Migration steps (a checklist to copy)

1. Define a named struct (all draw parameters + the write-back State + the interaction source), `#[derive(Debug)]`,
   visibility `pub(crate)` (P1-4: third parties copy the shape with their own types and do not reuse this node; values are not clamped
   and `min>max` is not normalized on the build side; the node does no validation).
2. `impl DrawNode`: `draw` reuses the original drawing function (`draw_slider` is kept as is,
   `pub(crate)` untouched); `node_key` includes the **static visual parameters** (colors/value/switches/source id),
   while the write-back channel (`track_width`) and transient animated values (per-frame values like `focus_alpha`) are excluded —
   the latter are read directly via `peek` at render time (P1-2; `focused` is covered indirectly via `thumb_active`).
   `-0.0/0.0` produce different keys but draw the same (conservatively extra Enter, harmless, P2-3).
3. Build side: `.draw(closure)` → `.draw_node(Struct { … })`; the variables the closure captured
   become struct fields (the compiler enforces completeness — a missing field is a compile error; that is the hidden benefit of naming).
4. Add three tests: full key coverage (colors/min/max/steps changes ne + write-back value changes eq,
   P0-2) / a real dual-path pixel comparison (same-parameter node path vs old closure path byte-for-byte eq, P0-1) /
   debug-tree visibility (`#[cfg(feature = "debug-server")]`-gated).
5. Keep the original drawing function (reused inside the node, callable from unit tests/elsewhere) + sync the component doc
   (the architecture section of `docs/slider.md`, P1-3) — migration is not deletion.
6. Ask before migrating (P1-6: the three questions the Slider paradigm does not cover; answer them before migrating Switch/Divider):
   (a) Do transient animations go into the key? (If they do, Enter every frame; if not, you need the "exclude + peek redraw" convention)
   (b) Does the layer match? (draw_node draws uniformly after the enum chain and preserves no chain order; above-content style
   things like an unbounded ripple change z-order if copied as is) (c) What does the render-time evaluation capture?
   (A build-time snapshot changes Dynamic semantics; storing a Modifier in the node raises Debug/key issues;
   `to_bits` jitters on NaN).

### Measured lessons

1. **`source_id()` had to be added**: `MutableInteractionSource` has no public identity (`PartialEq`
   compares internal State ids). Add `pub fn source_id(&self) -> u32` (`input/interaction.rs`,
   taking the pressed State id, with the same semantics as PartialEq and stable across clones). Do not format the
   whole source with `Debug` (the State address changes every frame, key jitter means it never Skips).
2. **Tests need the `DrawNode` import**: `node_key()` is a trait method, so the test module needs
   `use crate::modifier::DrawNode` (a compile error `E0599` means exactly this).
3. **Sources created in the same frame get different ids**: `MutableInteractionSource::new()` produces a fresh id every time —
   key tests must share one source instance and test source swaps separately. Production has no such problem (remember is stable across frames).
4. **Debug-tree tests need feature gating**: `build_tree_json` is an empty stub without the feature,
   so gate the tests with `#[cfg(feature = "debug-server")]` (added after stepping on it once).
5. **The `{:?}` inside node_key gets long** (SliderColors expands every field) — poor debug-tree readability
   but no correctness impact. A short fingerprint (fnv compression) could be added to the key later; completeness comes first for now.
6. **format placeholder counts**: 9 parameters written as 8 `{}` placeholders is a compile error — count carefully, and prefer writing them on separate lines.

## 8. Appendix: the root cause of `animate_scroll_to_item_animates_offset` flakiness (outside the branch, recorded)

- Symptom: occasionally `23980 vs 23966` in full runs (a 13px gap against a 5px threshold); always passes when run alone.
- Root cause: `step_animations_until_done` (`layout/lazy/tests.rs`) decided convergence with
  `sleep(20ms)` plus `(v-last) < 0.5 && frames > 5` — the tail of a spring moves less than 0.5 per
  frame, so the loop stopped with 13 px still to go and the assertion fired. On a loaded machine the
  frame intervals jitter and the criterion triggers early.
- Unrelated to this branch (the change set never touched springs or scrolling; the same failure was
  reproduced on a clean tree).
- ✅ Fixed (v2, 2026-09): the new `step_animations_until_target(state, target, max)`
  helper — the caller holds TEST_SERIAL (under serial execution `has_animation_for_state` no longer misjudges through a window),
  and convergence uses the dual condition "animation table drained + within <5px of the target" (same threshold as the final assertion); `animate_scroll_to_item`
  cases to it. The gap between the two criteria explains it: the engine's done threshold is 0.01
  against the old 0.5 px criterion (50x), so triggering early in the tail was inevitable. Verified:
  10/10 on its own, 28/28 for the `lazy` module, 730/730 for the full suite (`--test-threads=1`).

## 7. Commit history (branch `exp/modifier-node`, deleted, all content merged into v2)

1. `88a3cdc` Draw+Click dual-track baseline (including the debug-tree node entries)
2. `c013e03` PointerNode dual-track
3. `555c057` KeyNode dual-track
4. `b17cf8d` the design doc `modifier-node.md`
5. `6464439` the LayoutNode Type-A constraint-transform pilot
6. `0fdf563` the stateful-node convention + chain-order conclusion
7. `6f6e749` the Slider track migrated to SliderTrackNode (the first real migration, §9)

## 10. Follow-up migrations (v2, 2026-09, the branch is merged and deleted)

| Batch | Nodes | Commits | Key points |
|---|---|---|---|
| ProgressIndicator ×4 | LinearDeterminate/Indeterminate + CircularDeterminate/Indeterminate | `daba461` + review `66c3c88` | infinite animations are peeked and stay out of the key (probe for question a); the review added `changed(draw_stop)` + a switching test; 5 new tests |
| Divider ×1 | DividerNode | `4cb7f0d` | the padding inset decoupled into four f32s (dynamic padding snapshot semantics); a note on Hairline's dual NaN semantics; 2 new tests |
| wavy ×4 + loading ×1 | Linear/CircularWavy(In)determinate + LoadingIndicatorNode | `97e862d` | the path cache `Arc<Mutex>` stays out of the key (hand-written Debug); `amplitude_token` goes into the key; 4 new tests |
| Scrollbar ×1 | ScrollbarNode (shared by the Vertical/Horizontal/LazyScrollbar components) | `12e179a` + follow-ups `bac42eb`/`232d3e1`/`f494263`/`30da727`/`6cf0846`/`8916eb3`/`0885cce`/`6e47a19`/`da8a58b`/`465dbea`/`392011c` | fade:State moved into the node's draw-time peek (a build snapshot bug); the wheel no longer blind-searches; the offset pulse + a single effect wake-snapshot; review P0 fixes (clamp panic/viewport get/drag_cancel); extracted `scrollbar_build_shared`; grab preserved; edge pulse + reverse mirroring; Lazy adaptation |

Verification that anonymous `.draw()` closures in production code are at zero: the residue of `grep -rn "\.draw(" winia/src` is only
the dual-path test comparisons (7 sites, kept deliberately) + `sw.draw` (wgpu backend) / `paragraph.draw`
(skia calls, not Modifier). The full suite is 742 green.

## 11. Lifecycle and chain order (added 2026-12)

Previously the dual track had only the "whoever hits first consumes" priority, with no mount timing and no cross-track order. This section records the two things that were added.

### Chain order

`Modifier` is still two vectors (`elements` read from 252 sites, `nodes` read by 10 passes), plus a new `chain: Vec<ChainEntry>`
recording the written order; `Modifier::chain()` yields `ChainRef::Element` / `ChainRef::Node` in order. `then()` re-
indexes, and `split_parent_data()` rebuilds the chain for both halves (a split redefines the cross-half order).

Note: today `chain()` is used only by the lifecycle; the draw and input passes still consume in the original order, **not** in chain order. Switching to chain order would
change the relative position of `clip`/`alpha` and custom draw nodes — a visible behavior change, left for a separate measured round.

### Lifecycle

The six node traits gain three default methods:

```rust
fn on_attach(&self) {}
fn on_update(&self) {}
fn on_detach(&self) {}
```

- Identity = `(variant, node_key())`, the same key as the Skip fingerprint: a rebuilt but equal node is not a new node and is not attached again.
This identity has a direct consequence: if a parameter included in `node_key()` changes (say `node_key` mixes in a color), the node is treated as
"old key gone + new key appeared" and goes through detach + attach rather than update. A node that needs "parameter changes only update" must either
drop that parameter from the key and read it from internal state, or accept the rebuild semantics — both are legal, but it must be intentional.
- attach happens in `LayoutNode::new`; update/detach happen at the three materialize sites that replace a modifier;
- `LayoutNode::drop` detaches in reverse order, wraps callbacks in `catch_unwind`, and a user callback panic does not interrupt cleanup.
- Callbacks take `&self`: nodes are shared via `Arc`, every placement shares the same instance, and state must be interior-mutable.

Verification: five tests in `layout/node/modifier_node_tests.rs` (attach once on the first frame, no repeat across frames, a new instance triggers update, a key disappearing
triggers detach, drop in reverse order), plus the three chain-order tests in `modifier::tests`.

