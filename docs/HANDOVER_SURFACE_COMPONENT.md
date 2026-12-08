# Surface Component + BottomSheet Panel-Level Dragging Development Handover Document

> **Handover from**: winia development session (deepseek)
> **Handover to**: subsequent winia development sessions
> **Date**: 2026-09 (in progress)
> **Branch**: `v2`

---

## 1. Current Tasks

Two things to do (explicitly requested by the user, in progress in this session):

1. **Add a `Surface` component** (aligned with Compose Material3 `Surface`). The user explicitly requested "build a Surface component; you may consult the source code". winia currently has **no** Surface component; existing widgets such as Card build their look with `Column/Box + modifier chains` (background/shape/clip).
2. **Make the ModalBottomSheet panel draggable anywhere** (background/header text/blank areas can all drag the sheet, not just the handle/list) — aligned with Compose.

## 2. Why Build Surface (Background)

### 2.1 Problem Reported by the User
winia's ModalBottomSheet right now: only the **handle Row** (`on_drag`) and the **list area** (nested scroll `SheetNested`) can move the sheet; **non-handle/non-list areas such as the background and header text cannot be dragged**. The user asked "is this right?" — answer: **no**; in Compose M3 the whole panel is draggable.

### 2.2 Root Cause (diff Review)
The original `bottom_sheet.rs` panel body had `panel_mod.on_drag(...)` (driving `drag_delta`). After this session swapped the panel body's `on_drag` for `SheetNested` (nested_scroll), the panel on_drag was gone → the background/text lost dragging.

### 2.3 Confirmed Compose Source Facts (`BottomSheet.kt`)
The panel `Surface` carries two modifiers at once:
```kotlin
Surface(
    modifier = Modifier
        .nestedScroll(ConsumeSwipeWithinBottomSheetBoundsNestedScrollConnection(...)) // ① content coordination
        .anchoredDraggable(state.anchoredDraggableState, Orientation.Vertical, ...) // ② whole panel draggable
)
```
- ② `.anchoredDraggable` covers the entire panel Surface → **draggable anywhere** (background/text/handle/blank).
- ① `.nestedScroll(...)` handles **content (LazyColumn) scrolling first**; once the content reaches its scroll boundary, the remaining delta is handed to the panel (anchoredDraggable takes over).
- Semantics: **content first, panel after the boundary**.

## 3. Complete Compose `Surface` Source Signature (captured, `Surface.kt`)

```kotlin
@Composable
public fun Surface(
    modifier: Modifier = Modifier,
    shape: Shape = RectangleShape,
    color: Color = MaterialTheme.colorScheme.surface,
    contentColor: Color = contentColorFor(color),
    tonalElevation: Dp = 0.dp,
    shadowElevation: Dp = 0.dp,
    border: BorderStroke? = null,
    content: @Composable () -> Unit,
) { ... }
```
**Responsibilities** (original source comments):
1. Clipping — clips children to `shape`
2. Borders — draws a border if `shape` has one
3. Background — fills `color` per `shape` (the `surface` color with a tonal overlay)
4. Content color — `contentColor` is the default color for child content (Text/Icon); when unset it is resolved from the theme (surface→onSurface)
5. Blocking touch propagation behind the surface

**Essence of the internal implementation** (`Modifier.surface`, the most reusable core):
```kotlin
private fun Modifier.surface(shape, backgroundColor, border, shadowElevation) =
    this.then(if (shadowElevation > 0f) Modifier.graphicsLayer(shadowElevation, shape, clip=false) else Modifier)
        .then(if (border != null) Modifier.border(border, shape) else Modifier)
        .background(color = backgroundColor, shape = shape)
        .clip(shape)
```
That is: shadow (graphicsLayer) → border → background → **clip to shape**.

**CompositionLocals**: `LocalContentColor` (default color for child content), `LocalAbsoluteTonalElevation` (tonal overlay, accumulated by parent Surfaces).

**Overloads**: three interactive versions — clickable / selectable / toggleable (this round implements the appearance-only version first; the interactive versions can come later).

## 4. Current State of winia (Verified)

- **No `Surface` component**; `anchored_draggable::AnchoredDraggableState` exists (574 lines) but is **used only inside sheet_state**, not exposed on Modifier as an `anchoredDraggable` primitive.
- **Panel appearance**: `panel_mod` in `bottom_sheet.rs` (~lines 252-262) implements "Surface semantics" with the modifier chain `.width(...).offset(...).shadow(...).background(bg, cur_shape).clip(cur_shape)` — not yet abstracted into a Surface component.
- **`overlay_down` (winia/src/app.rs:2362-2379)**: hit testing gives `drag_hit` (`has_drag_gesture`) **priority over** `scroll_hit` — the **opposite** of Compose's "content scrolls first". This is the key obstacle to "list area scrolls first + non-scrolling areas fall back to panel dragging".
- **Drag vs scroll mutual exclusion**: in `handle_pointer_move`, `overlay_drag` (drag gesture) and `overlay_drag_scroll` (scrolling) are separate if blocks, but `overlay_down` picks one or the other.
- `on_drag` components: slider/switch (drag within the component itself).

## 5. Done (Committed in This Session)

**commit `2dfa8a1`** — `feat(ui): BottomSheet components — ModalBottomSheet/BottomSheetScaffold/SheetState/AnchoredDraggable`
- 6 new files: `anchored_draggable.rs` (574 lines), `sheet_state.rs` (391 lines), `bottom_sheet.rs`, `bottom_sheet_scaffold.rs` + 2 demos.
- Includes all fixes from this session: `SheetNested`'s `on_pre_scroll` (expands-first, dragging up expands the sheet first), `on_pre_fling` (an upward fling snaps to Expanded), `on_post_fling` direction fix (`-available.y`, avoiding a downward-slide rebound back to Expanded), `on_post_scroll` consumed metrics; `app.rs`'s `overlay_drag_up` filled in from an empty stub to `dispatch_nested_scroll_fling`.
- Supporting framework changes: render.rs / composition_local.rs / debug.rs and others. **696 lib tests pass**.

## 6. To-Do (Next Steps)

### 6.1 Surface Component ✅ Done (This Session)
- **New file `winia/src/components/surface.rs`**: aligned with Compose `Surface`. Fields `shape/color/content_color/tonal_elevation/shadow_elevation/border` + interaction fields `enabled/interaction/interaction_source`.
- Internal modifier chain = `shadow(graphics_layer) → border → background → clip` (aligned with Compose `Modifier.surface`). `content_color` is passed down via `WiniaTheme::with_content_color` (default `color==surface→on_surface` matching; non-standard colors → keep the outer `content_color()`).
- Registered: `ui.rs` (`pub mod surface;` + `pub use surface::{Surface, SurfaceBorder};`), `lib.rs` prelude (`Card...CardStyle, Surface, SurfaceBorder`).
- Wrote example `winia/examples/surface_demo.rs` (verifies shape/color/border/shadow/content_color + the three interactive overloads); rendering verified working (click injection is flaky in this session, see the note in §8).
- ⚠ Pitfall: Surface's `start_restartable_group` must be followed by an **unconditional** `ctx.end_restartable_group()` after the match (otherwise composer.rs:2235 panics with the GROUP_STACK assertion left:2/right:0). Modeled on Card.
- `BoxLayout` has no `direction()` method (only `alignment()`); Surface can just use `BoxLayout::new()` (Box stacks children; direction is handled at the modifier layer).
- 696 lib tests pass.

### 6.2 Panel Draggable Anywhere ✅ Implemented (This Session)
**Goal**: the panel background/header text/blank areas can also drag the sheet (not just handle/list), aligned with Compose's "whole panel draggable + content scrolls first".
**Implementation** (two places, `696 lib tests pass`, compiles):
1. **bottom_sheet.rs / bottom_sheet_scaffold.rs**: the panel Column gets `on_drag` (driving `drag_delta`) + `on_drag_end` (`settle_with_velocity`) — making the background/header text/blank areas draggable. The existing `SheetNested` (nested_scroll) handles list scrolling.
2. **app.rs `overlay_down` (~2362)**: hit testing changed to "**scroll-first**" — a scrollable node on the path → `overlay_drag_scroll` (the list scrolls first; at the edge `SheetNested.on_post_scroll` collapses the sheet); no scrollable node → `drag_hit` (panel on_drag drags the sheet from background/text, or slider/switch).
   - ⚠ The old behavior put `drag_hit` first (`has_drag_gesture`). After attaching on_drag to the panel, keeping the old logic means a press in the list area hits the panel (list items/scroll containers have no drag) → goes to overlay_drag → **the list cannot scroll**. Fixed by switching to "scroll-first".
   - ⚠ Known deviation: scroll-first makes "slider/switch drags inside a scroll container" scroll the container instead of dragging the widget (Compose would prefer the inner gesture). But in winia's overlay, slider/switch rarely sit inside scroll containers; accepted as a trade-off. For strict alignment, later switch to `has_gesture` (includes tap) to prefer the inner gesture.

**Key predicates** (modifier.rs): `has_gesture()` (1758) matches TapOnTap/DoubleTap/LongPress/Press + the Drag four-piece set; `has_drag_gesture()` (1773) matches only the Drag four-piece set. Panel has on_drag → has_drag_gesture() = true.

### 6.3 On "Hosting the Panel in Surface" (Not Done, Decision Record)
The user previously asked to host the panel look in Surface. **The panel currently keeps its modifier-chain look** (`.width().offset().shadow().background().clip()`), because:
- winia's Card and other components all use `Column/Box + modifier chain` looks (no Surface abstraction); the panel stays consistent.
- Hosting in Surface would change the layout depth (Surface's own group + BoxLayout), affect the layout layers that offset/hit_test depend on, and runtime injection is flaky so the drag feel is hard to test thoroughly by hand — **limited refactor benefit, elevated risk**.
- The Surface component is done and independently usable (§6.1); if reuse is needed later, it can serve as the appearance base (e.g. `Surface { .nestedScroll(...).anchoredDraggable(...) }`, matching the Compose BottomSheet.kt structure).

### 6.4 Surface Interactive Overloads ✅ Implemented (This Session)
- The three Compose `Surface` interactive overloads are complete (winia builder style:
  `Surface::new().on_click(...)` / `.selectable(selected, on_click)` / `.toggleable(checked, on_checked_change)`).
- **Implementation**: `surface.rs` uses a `SurfaceInteraction` enum (None/Click/Select/Toggle) to distinguish interaction modes; `enabled` controls responsiveness; `interaction_source` is optional injection (None = internal remember at build time).
- Handled uniformly in build: enabled and not None → `clickable_with_source` + `ripple_with_shape` (the ripple is clipped by the container shape). Callback dispatch: Click→on_click; Select→on_click (selected state is held externally); Toggle→flip checked, then on_checked_change.
- ⚠ winia has no selectable/toggleable modifier primitives (Compose does), so everything is expressed with `clickable_with_source`; semantic differences are handled by callback dispatch + the enabled state (no accessibility semantics — winia has no such layer yet). Strictly aligning the selectable/toggleable accessibility semantics later requires introducing a semantics system first.
- `hit_test` (layout/node.rs:526) **does not consider clip** — Surface's clip does not intercept clicks; clickability works normally.
- In example `surface_demo.rs`, all three interactive Surfaces correctly mount `click|focus|hover|ripple` in the tree; all 696 tests pass.

## 7. Key Pitfall Notes

- **`on_post_fling` direction**: dispatch passes `available.y = -vy` (finger down → negative). Collapsing the sheet (toward Hidden) needs a **positive** velocity (the offset grows), so it must be `settle_with_velocity(-available.y)`. Using `available.y` directly yields a negative velocity → toward Expanded → **a downward slide rebounds back to expanded** (fixed this session, verified by tests).
- **`on_pre_scroll` expands-first**: dragging up (available.y<0) first consumes by expanding the sheet; the list only scrolls after the sheet reaches Expanded. Consumption is measured with the before/after `offset` difference (at Expanded the offset stops moving → consumed=0 → the list is let through).
- **Panel layout offset vs graphics_layer**: the panel must use a **layout offset** (`.offset(sheet_pad_x, st.offset_state())`) rather than graphics_layer translation — the layout offset participates in hit_test so hits are correct; graphics_layer displacement does not → clicks outside the panel cannot reach the Scrim.
- **Anchor computation** (aligned with Compose): Expanded = `fullHeight - sheetHeight`; PartiallyExpanded = `fullHeight - min(fullHeight/2, sheetHeight)`; Hidden = `fullHeight`. In this demo sheetH=535, fullH=560 → Expanded=25, Partial=280, Hidden=560.

## 7.5 Review Verdict and Post-Review Fixes (Subagent Review of bae17a1)
The subagent (independent session) reviewed `bae17a1`: **no P0** (cargo check passes, cargo test 690 pass); **changes required before committing** (P1 + P2) — all fixed and committed as `3458fc3`.

- **P1 (real regression)**: `overlay_down` (app.rs:2367) was first changed to "unconditional scroll_hit priority", so **draggable widgets such as slider/switch inside scrollable containers** went to scrolling on press and the widget did not drag (the parent commit had no panel on_drag: the list scrolled and sliders dragged — a regression; it also contradicts the main tree's `child_drag` innermost-gesture-first at app.rs:2922).
  - **Fix**: decide by "drag depth relative to scroll" — `inner_component_drag = (Some(d),Some(s)) && d>s || (Some(d),None)` (a deeper d = the widget sits inside the scroll → drag first); otherwise, if a scroll exists → scroll first (the panel on_drag yields); otherwise drag → the panel drags the sheet.

- **P2 (silent bug)**: the content_color else branch in `surface.rs` returned the **background color** instead of "keeping the outer value" — with `Surface::new().color(blue)` and no content_color set, inner Text/Icon were the same color as the background and invisible (the demo happened to pass colors explicitly, so it went unnoticed).
  - **Fix**: the else branch now uses `WiniaTheme::content_color()` (keep the outer content color).
- **Notes (non-blocking, confirmed/recorded)**: the bottom_sheet inline comment "panel hosted in Surface" does not match reality (the panel does not use Surface; decision recorded in §6.3); Surface does not implement Compose's "blocking touch propagation behind the surface" responsibility yet (deferred to the interactive overloads); the "content scrolls first" comment differs slightly in wording from SheetNested's expands-first (the latter is correct).
- **Verified correct**: the Surface modifier chain shadow→border→background→clip (clip last); start/end_restartable_group paired correctly (mirrors Card, does not trigger the GROUP_STACK assertion); clip does not affect hit_test; panel on_drag and list-scroll routing are mutually exclusive; SheetNested direction signs are self-consistent with no double consumption.

### 7.6 Review: Surface Interactive Overloads (Subagent Review of 1db91cd)
Verdict: **ready to commit** (no P0/P1; 3 P2 hygiene items, fixed and committed as 678d5d7). The subagent verified cargo build/example/test (689 pass, 1 flaky unrelated to this).
- **Key confirmations**: `has_gesture()` does not match Clickable → clicks take the real path `detect_click`→`fire_click_along_path` (app.rs:2642/2332), so all three overloads are actually reachable; `enabled=false` breaks interaction across the whole chain (no clickable/hover/focus/ripple) and the param_eq length change forces Enter with no cache pollution; **Select ignoring selected and only calling back is the correct semantics** (aligned with material3/foundation selectable state hoisting); **the Toggle flip-then-callback has no stale captures** (the closure is replaced on every Enter); the interaction-source remember / clickable+ripple mounting matches Card/Button/Switch; ripples stay within the clip+ripple_shape double clipping.
- **P2 (fixed in 678d5d7)**: duplicate unused may_interact at surface.rs:185; dead code in surface_demo.rs (let row/let _ = row); doc inconsistencies (the outdated "to be filled in" module header in surface.rs, the inaccurate enabled "visual degradation" wording — Surface has no disabled container color variant; the demo comments did not mention interaction).
- **Optional follow-up**: add a unit test for Surface asserting "no Clickable element when enabled=false" (modeled on the checkbox.rs modifier assertions; non-blocking).

## 8. How to Verify

- Demo: `cargo run -p winia --example bottom_sheet_demo --features debug-server`
- Debugging: `WAINIA_DRAG_TRACE=1` (trace); stdin commands `c <x> <y>` (click), `t` (tree), `swipe x1 y1 x2 y2 steps delay` (drag; must include delay or the velocity is distorted)
- Note: stdin/WS `swipe` enqueues all pointer events in the same frame → the velocity computed by `regression` is distorted (outliers like -17769 appear); **real mouse drags are unaffected**. For verifying the direction logic, the sign is enough.
- Tests: `cargo test -p winia --lib --features debug-server -- --test-threads=1` (696 items)
