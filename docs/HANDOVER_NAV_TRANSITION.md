# NavTransition Slide-Transition Development Handover Document

> **Status (2026-09)**: This handover has completed its historical mission. The `nav3-inspired` branch has been fully merged into
> `v2` (6 API gaps + a configurable transition spec); the branch has been deleted. Of the §11.5 "not done" items, custom
> duration/curve and per-entry overrides are already marked [x] (implemented) by `navigation3.md` §5-20/21;
> predictivePop, ListDetail two-pane transitions, and movableContentOf were evaluated and dropped (see
> the open-item notes in `navigation3.md` §5). This document is kept as a process archive and is no longer updated.

> **Handover from**: winia architecture audit session (deepseek)
> **Handover to**: GLM (zcode environment)
> **Date**: 2026-02 (in progress)
> **Branch**: `nav3-inspired` (based on v2, 4 audit commits ahead + afa6350)

---

## 1. Project Background

winia is a Rust GUI framework (modeled on Jetpack Compose, winit + skia-safe). Current work:

1. **Architecture audit Phase 3/4** (completed and committed; see the §7 commit history)
2. **Navigation3 navigation-layer development** (current work, `winia/src/nav.rs`)

The navigation layer mirrors AndroidX Navigation3 (NavBackStack / NavEntry / NavDisplay / SceneStrategy / SaveableStateHolder / transitionSpec).

## 2. Current Task

Implement the **slide transition animation (NavTransition)** in NavDisplay in `winia/src/nav.rs`, mirroring Nav3's `transitionSpec / popTransitionSpec` (AnimatedContent two-page transition):

- **push** (forward): the new page slides in from the right (+100px), the old page slides out to the left (-100px)
- **pop** (backward): reversed — the old page slides out to the right (+100px), the new page slides in from the left (-100px)
- simultaneous cross-fade (old page alpha 1→0, new page stays at alpha=1)
- 300ms EaseInOutCubic
  > NOTE (later work, `exp/nav-shared-transition`): the default CURVE is now `EaseOutCubic` — a scene swap
  > is a cross-fade, and an ease-in-out curve keeps the entering scene nearly invisible for the first part
  > of the transition (winia's own `EaseInOutCubic` table at those progress points:
  > 0.0002 / 0.0102 / 0.0409 / 0.1038 / 0.2223 / 0.4321 / 0.6816 — below 10 % for the first 29 % of the
  > duration). The duration default is still 300 ms. Pinned by
  > `nav::tests::default_transition_spec_is_a_fast_out_300ms_fade`; see docs/navigation3.md.
- two-page Stack layering (old page slides out on the lower layer, new page slides in on the upper layer); the old page is removed once the animation completes

> ⚠ 2026-08-29 spec update (user acceptance decision): the 100px small offset + always-opaque new page was judged as
> "appearing in place then shifting" (visually unreasonable); changed to the **Android full-width slide-in form** — see §11 item 6.

## 3. Completed Work (uncommitted)

`winia/src/nav.rs` currently carries a large set of uncommitted changes (532 inserted lines per git diff), including:

### 3.1 Entry state pool (mirrors Nav3 SaveableStateHolder)
- `EntryStateScope` + `ENTRY_STATE_SCOPE` (CompositionLocal, `LazyLock<CompositionLocal<EntryStateScope>>`)
- `remember_entry_state<T>()`: slot key = `(entry key hash, call-order seq, TypeId)`, stored in `Arc<Mutex<HashMap<(u64,u32,TypeId), Box<dyn Any>>>>`
- `clear_entry_state(key, pool)`: cleaned up on pop (mirrors Nav3 removeState)
- `key_hash()`: **hand-written FNV-1a hasher** (⚠ do not use DefaultHasher — its seed is random and slot keys would drift)
- the counter is reset via `set_silent(0)` every frame (seq is assigned by call order within the entry)

### 3.2 NavKey trait extension
- extended from `Clone + PartialEq + Eq + Debug + 'static` to `+ Hash` (needed so the state-preserving decorator can pin composite keys)

### 3.3 NavTransition (slide transition state machine)

> ⚠ The formulas/specs in this section are outdated — the implementation has switched to spec-driven (`NavTransitionSpec` primitives),
> see §11.6 and the current docs in `winia/src/nav.rs`.

```rust
struct NavTransition<K: NavKey> {
    current: State<Option<K>>,   // currently displayed entry key
    previous: State<Option<K>>,  // old entry key in transition (cleared after the animation completes)
    forward: State<bool>,        // push=true / pop=false
    progress: State<f32>,        // 1→0: 1 = old page fully shown, 0 = new page fully shown
}
```
- `init()`: all 4 States via `ctx.remember` (stable across frames)
- `detect()`: called every frame. When `target != current.peek()`:
  1. `previous.set(current)` (the old page enters transition)
  2. `forward.set(stack_len > prev_len)` (direction)
  3. `current.set(target)`
  4. **`progress.set_silent(1.0)`** (reset the start point — the previous animation ended at 0; without a reset, push_animatable sees peek==target and skips directly)
  5. `push_animatable(progress, 0.0, 300ms EaseInOutCubic)` (curve now `EaseOutCubic` — see the note above)
  - completion detection: `previous.is_some() && progress < 0.001 → previous.set(None)`
- `render()`: Stack layers the two pages. Each page gets `Modifier::new().fill_max_size().graphics_layer(move || ...)`; the animation closure **peeks progress with zero recomposition**:
  - old page (lower layer): `translation_x = if fwd { -(1.0-p) } else { 1.0-p } * 100.0`, `alpha = p`
  - new page (upper layer): `translation_x = if fwd { p } else { -p } * 100.0`, `alpha = 1.0`

### 3.4 NavEntryDecorator (mirrors Nav3 NavEntryDecorator)
- `NavEntryDecorator<K>` trait: `on_pop()` + `wrap()` (default renders as-is)
- `RememberStateDecorator`: wraps with a pinned composite key `ctx.key(key.clone(), |ctx| entry.build(ctx))`
- `BackStackAwareDecorator`: placeholder (on_pop emits a debug_log)
- NavDisplay ships with `vec![Box::new(RememberStateDecorator)]` by default; `add_decorator()` appends more

### 3.5 NavDisplay::build refactor
- entry state pool: `ctx.remember(|| Arc::new(Mutex::new(HashMap::new())))`
- on_pop detection: the `prev_stack` State is compared with the previous frame; removed entries → `clear_entry_state` + decorator `on_pop`
- SinglePane branch: `NavTransition::init` + `detect` + `render` (replaces the original Crossfade)
- ListDetail branch: the two-pane branch also provides EntryStateScope (counter + provides)
- before each entry renders: `counter.set_silent(0)` + `ENTRY_STATE_SCOPE.provides(scope, ...)`

### 3.6 Tests
- `remember_state_decorator_preserves_entry_state`: Detail(7) count → push Settings → pop → counter continues from the old value
- added a `Settings` variant to `TestRoute`

## 4. Problems Encountered (critical!)

### 4.1 Fixed: progress not reset → the second animation never starts
**Symptom**: the first navigation animates; from the second on, there is no transition.
**Root cause**: after the animation ends, progress stays at 0.0. The second `push_animatable(progress, 0.0)` sees `peek()==target(0.0)` and returns directly.
**Fix**: reset via `self.progress.set_silent(1.0)` inside detect.

### 4.2 Fixed: the offset formula directions were inverted
**Symptom**: during the animation the new page slid toward the right instead of sliding in from the right, then snapped back to its original position at the end.
**Root cause**: the original formula `new: (1-p)*100` (p=1 start 0, p=0 end +100 — slides rightward); `old: -p*100` (at p=1 it is -100, at p=0 it is 0 — jumps in from the left).
**Fix**: changed to
- new page: `fwd ? p : -p` * 100 (push slides from +100 to 0, pop from -100 to 0)
- old page: `fwd ? -(1-p) : (1-p)` * 100 (push slides from 0 to -100, pop from 0 to +100)

### 4.3 Pending verification: position offset after multiple animations (user reported "after a few more animations it is wrong")
**Current status**: the formula and progress reset are fixed, but **not yet fully verified**. Analyzing the screenshot pos_check.png with mimo-vision, the user saw "content shifted left overall, large blank area on the right" — but this may be a mid-animation frame, or a real bug.

**Suspects**:
1. When the `progress` animation is interrupted (rapid consecutive navigations), set_silent(1.0) races the in-flight animation — push_animatable cancels the old animation (same state, different target → the retain is removed), but set_silent runs before the push; the ordering needs confirmation
2. **After the animation completes, progress stays at 0.0**, but in `render()` the new page uses `translation_x = fwd ? p : -p` — at p=0 the new page is back in place ✅. And **the old page has already been removed** by then (previous.set(None)), so nothing should linger
3. **ListDetail mode has no transition** (the two panes switch directly) — the mode-toggle button is in the demo
4. There may also be a call-position drift issue with the `ctx.remember` in `init` and the in-closure `ctx.remember(|| State::new(0u32))` (counter) inside `render`

## 5. How to Debug and Verify

### 5.1 Build and Run
```bash
# Build (note: nav.rs uses CRLF — git will convert to LF; harmless)
cargo build -p winia
cargo build -p winia --example nav_demo --features debug-server

# Run (must pass --features debug-server to get the ws debug port)
./target/debug/examples/nav_demo.exe
# DevTools WebSocket → ws://localhost:9998
```

### 5.2 Debug tools (tools/ directory)
| Tool | Purpose |
|---|---|
| `tools/ws_nav_click.py <port> <x> <y>` | click + print the tree (d/u simulate press/release; the tree includes absolute coordinates) |
| `tools/ws_nav3_state.py <port>` | print state (back-stack/pages/counts) |
| `tools/ws_conv_shot.py <port> <out.png>` | screenshot (max_size 30MB) |

**Note**: the demo port is **9998** (not the tools' default 10160/10162) — the port must be passed explicitly.

### 5.3 Verification procedure (multiple navigations)

> ⚠ The coordinates/±100px assertions in this section are based on the old layout and old formulas — the button layout has changed (the demo added a "Transition"
> button, shifting everything down) and the transition is now spec-driven. Defer to §11.6 and the actual tree dump.

```bash
# Once the demo is up:
# Home page buttons: mode toggle (92,95), open Detail (73,196)
# Detail page buttons: count+1 (73,196), open Settings (73,244), back (73,292)
# Settings page button: back to Detail (63,172)  ← the only button there!

# Full verification chain:
python tools/ws_nav_click.py 9998 73 196   # Home → Detail
python tools/ws_nav_click.py 9998 73 244   # Detail → Settings
python tools/ws_nav_click.py 9998 63 172   # Settings → Detail (back)
python tools/ws_nav_click.py 9998 73 244   # Detail → Settings (again)
python tools/ws_nav_click.py 9998 63 172   # Settings → Detail (back again)
# at each step check that the abs coordinates of the back-stack and page titles are sane (should be (16,51) and (16,123))
```

**Mid-animation verification**: immediately after the click (0ms delay), take a screenshot or read the tree to inspect transition intermediate frames:
- on push the new page should slide in from the right (from beyond +100px) — the screenshot should show content shifted right
- on pop the new page should slide in from the left (from beyond -100px) — the screenshot should show content shifted left
- after the animation completes, content should return to normal coordinates such as the original (16,123)

### 5.4 Screenshot analysis
```bash
python tools/ws_conv_shot.py 9998 /tmp/frame.png
# analyze with mimo-vision (API key already updated):
# mcp__mimo-vision__analyze_image { image_path, prompt: "describe the content position" }
```

## 6. Code to Read

| File | Key points |
|---|---|
| `winia/src/nav.rs` | **Primary work site**. NavTransition (~lines 265-373), NavDisplay::build (~lines 505-660), EntryStateScope/remember_entry_state (~lines 30-110) |
| `winia/src/animation.rs` | `push_animatable` (from line 151) — same-target dedup, cancels the old animation on a different target, inherits velocity; `Animatable` internals |
| `winia/src/modifier.rs` | `GraphicsLayerParams` (line 1955) — `translation_x/y` units are **logical px**; graphics_layer application (line 2634, `current += next`) |
| `winia/src/render.rs` | line 62, `canvas.translate((gl.translation_x, gl.translation_y))` — how translation is applied |
| `winia/src/components/animated_visibility.rs` | lines 170-216 — **reference for a correct slide implementation** (`off = (1-p)*48`, `SlideDirection::Left => translation_x = -off`) — note it uses **visible 0→1 semantics** (p=0 hidden, p=1 shown), opposite to NavTransition's 1→0 |
| `winia/src/core/composer.rs` | `remember` (line 227), `remember_at_key` (line 259), `key()`, the slot_table mechanism |
| `winia/src/core/state.rs` | `State::get/set/set_silent/peek` semantics — get registers a dependency and triggers recomposition, set_silent does not notify, peek reads during render with zero recomposition |
| `winia/examples/nav_demo.rs` | demo pages (Home/Detail/Settings) and button layout |
| `docs/navigation3.md` | Nav3-mirroring design doc |
| `docs/render_modifier_analysis.md` | render/modifier analysis (uncommitted, for reference) |

## 7. Commit History (completed portion)

```
afa6350 feat(nav): Navigation3-style navigation layer — SceneStrategy multi-pane + Crossfade transition
4455416 feat(platform): Phase 4 — ScaleFactor recomposition + composing color capture + E2E tests + legacy API cleanup (audit Phase 4)
486830f refactor(text-field): point 4, direction B — clean up dual selection source dead code (audit Phase 3.4)
c963f82 fix(text-field): point 3 — blink brought into the effect lifecycle + Undo snapshot includes composing_range + Preedit char boundaries + Deleted clamp (audit Phase 3.3)
4ec97e1 fix(lazy): direction 1 — build is aware of the real viewport; measure/build convergence settles across frames (audit Phase 3.2)
e1a685f fix(lazy): height cache migrated to per-item keys (option A) — after data insert/remove/reorder, heights and scroll position follow by key
```

**Currently uncommitted** (git status):
```
 M docs/navigation3.md          (NavTransition doc, 41 lines added)
 M winia/examples/nav_demo.rs   (35 lines added)
 M winia/src/nav.rs             (478 lines added — the main change)
?? docs/render_modifier_analysis.md
 ?? nav_view.png                (screenshot, deletable)
 ?? pos_check.png               (screenshot, deletable)
```

## 8. Tests

```bash
cargo test -p winia --lib   # 644 passing (including 5 nav tests)
```

The nav module tests live at the bottom of `winia/src/nav.rs` in `#[cfg(test)] mod tests` (10 of them):
- `back_stack_push_pop_works` / `back_stack_remove_last_and_clear` (stack operations)
- `nav_display_renders_top_entry` (push/pop end-state rendering + animation advancement)
- `list_detail_scene_renders_both_entries` (two-pane)
- `remember_state_decorator_preserves_entry_state` (state pool: covers return-state preservation + pop cleanup)
- `transition_midframe_renders_both_pages` (both pages in the same tree at a transition mid-frame)
- `pop_slideout_does_not_repollute_entry_state_pool` (slide-out draining prevents re-polluting the pool)

## 9. Environment Notes

- Working directory: `D:\Projects\winia`
- Demo process cleanup: `taskkill //F //IM nav_demo.exe`
- Branch: `nav3-inspired` (ahead of v2)
- the mimo-vision API key has been updated to `sk-lH24WVmg6JTpVS2akMzI17PdgT5VQfXedsK9K2uosGKI8hJ8kBdoZWB6zOM1INLM` (`D:/mcp/mimo_vision_mcp.py:24`, takes effect after an MCP restart)
- nav.rs uses CRLF line endings (git will convert to LF; a normal warning)

## 10. Suggested Next Steps

1. **Fully verify repeated animations**: run the full §5.3 verification chain and confirm no position offset after repeated push/pop
2. **Screenshot animation mid-frames**: capture immediately after the click and confirm push/pop directions are correct (new page slides in from the right/left)
3. **Check animation interruption**: whether rapid consecutive navigation (clicking mid-animation) behaves — the push_animatable cancel logic
4. **ListDetail mode**: whether the two-pane mode toggle also needs a transition (currently none)
5. commit once verification passes (suggest splitting into two commits: one for the state pool/decorator, one for NavTransition)

## 11. Takeover Outcome (GLM, 2026-08-29, uncommitted, pending acceptance)

Every §10 item has been addressed:

1. **Multiple-animation verification passed** (double-verified via tree coordinates + temporary instrumentation logs: 17+ navigations including 60ms-interval interruptions,
   all animations started and completed, and progress settled to zero at rest).
2. **Found and fixed the startup/at-rest offset bug** (the real root cause of both §4.3 suspects): `progress` initialized to 1.0
   and nothing zeroed it when no transition ran → Home sat at +100px on startup (nav_view.png / pos_check.png are the old scenes of
   this bug). Fix: initial value 0.0 + a render-layer `active = previous.is_some()` gate condition (always settles in place with no transition).
   The "interruption race" suspected in §4.3 did not recur after the set_silent(1.0) reset fix (13+ interruptions, all correct).
3. **Additional fixes after two-way subagent review**:
   - P0: `add_decorator` used to apply only the last decorator's wrap — changed to chain-wrap the entire list
     (`NavEntryDecorator::wrap` signature changed to take an `inner` closure, first decorator outermost, mirroring Nav3);
   - P1: the slide-out layer drains in a read-only scope (while the old page slid out over 300ms, per-frame content re-runs had been re-inserting pool slots already cleaned by
     removeState);
   - P1: a one-frame flash when navigating again mid-transition (skip the `set_silent(1.0)` reset while an animation is in flight,
     keeping the old animation via same-target dedup so it smoothly continues on its original timeline);
   - docs fully synced (Crossfade → NavTransition slide transition; the unused ctx parameter removed from
     `remember_entry_state`; the docs now note that plain remember does not guarantee survival across pop/push).
4. **All 7 tests pass** (added the two regressions `transition_midframe_renders_both_pages` and
   `pop_slideout_does_not_repollute_entry_state_pool`).
5. not done (follow-ups): no transition animation for the ListDetail two-pane toggle; custom duration/curve for the transition's shared tween,
   per-entry metadata overrides, predictivePop (docs/navigation3.md §5.4); cross-position
   preservation with plain remember needs framework-level slot identity support.
6. **Configurable transition spec (mirroring Compose, 2026-08-29)**: the transition API mirrors Nav3
   transitionSpec / popTransitionSpec — `NavDisplay::transition_spec` /
   `pop_transition_spec`, each = `NavTransitionSpec { enter, exit }` (mirroring
   ContentTransform; `NavEnter`/`NavExit` primitives: None/Fade/Slide/Slide+Fade,
   offsets `SlideOffset::Fraction/Px` mirror Compose's `{ it }` full-width closure). **Default is fade
   (Nav3's own default; androidx uses tween(700) — winia 300ms; the curve was later changed to the fast-out `EaseOutCubic`, see the §1 NOTE)**;
   Android full-width slide = the `horizontal_slide()` convenience pair (selected by default in the demo). Key semantics:
   - the spec is **snapshotted** when a transition starts (mirroring Nav3's evaluation timing — changing the config mid-flight does not affect the in-progress transition);
   - `NavExit::None` = the old page is kept as-is until the transition ends (mirrors ExitTransition.None, not an instant disappearance;
     an instant switch happens only when enter and exit are both None, which also cleans up in-progress transitions to prevent ghost pages);
   - layer order sets z by direction (push: new page on top / pop: old page on top — mirroring Nav3's targetContentZIndex direction
     rule; androidx currently ignores a user-set zIndex as well);
   - a full-size click-blocking layer during transitions (winia hit testing ignores graphics_layer offsets — otherwise buttons on a sliding page
     could be misclicked in their original hit boxes, e.g. repeated back taps draining the stack).
   The "Transition" button at the top of the demo cycles through the 4 specs for a live feel; the offset basis is captured via the new
   `Modifier.on_size_changed` (mirroring Compose onSizeChanged);
   instrumentation confirmed push cur tx 568→0 and prev 0→-170 fading out, pop reversed, and zero at rest.
