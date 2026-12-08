# Slider component (material3 aligned)

> Branch: `slider` (split off from v2)
> Reference: material3 `Slider` (new M3 token v2_3_5 — Compose androidx-main Slider.kt)
> M3 spec: https://m3.material.io/components/sliders/specs

## 1. API

```rust
Slider::new(value: f32)                       // Counterpart of Slider(value, ...)
    .on_value_change(|v: f32| {})             // Counterpart of onValueChange (fires on every drag/click/keyboard step)
    .on_value_change_finished(|| {})          // Counterpart of onValueChangeFinished
    .value_range(min: f32, max: f32)          // Counterpart of valueRange (default 0..1)
    .steps(i32)                               // Counterpart of steps (>0 discrete; 0 continuous)
    .enabled(bool)
    .colors(SliderColors)
    .interaction_source(source)               // hoist
    .modifier(Modifier)
    .build(ctx);
```

- **Controlled component**: the caller owns `value` and `on_value_change` updates it (the same
  pattern as `Checkbox`).
- **`steps` semantics** (matching Compose): `steps` counts the values BETWEEN the ends, so
  `steps = 4` over 0..10 allows 0, 2, 4, 6, 8, 10. With `steps` set, the component only ever SHOWS
  an on-tick value — a dragged one, a tapped one or one the caller supplied is snapped to the
  nearest tick (Compose snaps in `SliderState`'s setter). Build never calls `on_value_change`, so
  the caller's own copy stays as passed until the first gesture; see `docs/range-slider.md` §5.
- **Interaction**: a tap jumps to the pressed value, a drag follows the pointer in absolute
  position, and the keyboard steps once focused (←/→ one step — 1% of the range without `steps` or
  one tick with them — PageUp/PageDown `(actualSteps / 10).clamp(1, 10)` steps, so one tick when
  `steps` is small; Home/End the ends).

## 2. Defaults (aligned with `SliderTokens` v2_3_5 / M3 specs)

| Item | Value |
|---|---|
| Track height | 16 (`ActiveTrackHeight/InactiveTrackHeight`) |
| Track shape | **two independent capsules** (active/inactive do not touch the thumb) |
| Thumb-track gap | 6 (`ThumbTrackGapSize = ActiveHandleLeadingSpace`) |
| Track corner radius | full 8 at the outer ends / 2 at the inner ends (`TrackInsideCornerSize`) |
| Thumb size | 4×44 (`HandleWidth×HandleHeight`, CornerFull capsule) |
| Thumb width during interaction | 2 (halved on press/drag/focus — Compose ThumbContent) |
| Tick dot | 4 (`StopIndicatorSize`) |
| Touch target | 48 tall (`minimumInteractiveComponentSize` semantics) |
| Keyboard default step | 1% of the range (with steps=0; Compose `actualSteps = 100`) |

### Colors (`SliderColors::from_theme` — aligned with Compose `defaultSliderColors`)

| Part | enabled | disabled |
|---|---|---|
| thumb | Primary | OnSurface @ 38% |
| active track | Primary | OnSurface @ 38% |
| inactive track | SecondaryContainer | OnSurface @ 12% |
| Active-range tick | SecondaryContainer (cross contrast) | OnSurface @ 12% |
| Inactive-range tick | Primary (cross contrast) | OnSurface @ 38% |

Note: tick colors cross with the track colors (active-range ticks use the inactive track color) so they
stay visible on both light and dark tracks, matching Compose `defaultSliderColors`.

## 3. Implementation details

- **Architecture** (the first real exp/modifier-node migration): track drawing is attached via `SliderTrackNode`
  (a named DrawNode) — the old `Modifier::draw` anonymous closure was replaced (the original `draw_slider`
  function is kept for reuse). Benefits of naming: the debug tree shows `node(draw:slidertrack:…)`,
  `node_key` can Skip precisely (the old closure `CustomDraw` had no branch in `param_eq` → it always Entered
  and re-ran redundantly; after the migration, unchanged parameters Skip), and the draw parameters are structured for unit testing.
- **Track width channel**: interaction callbacks (tap/drag) need pixel↔value conversion — inside the node's `draw`,
  `rect.width()` is written into a width State via `set_silent` (no recomposition side effects), which the interaction callbacks read.
  The writeback State is excluded from `node_key` (value changes do not trigger Enter; it goes through the dependency channel).
- **Tap/drag**: **jump immediately on press** (`on_press` converts the position and updates the value — per the user spec,
  without waiting for tap/drag) + `on_tap` (finished) + `on_drag_start` (drag origin) +
  `on_drag` (absolute-position follow, no accumulated error) + `on_drag_end` (finished);
  aligned with Compose's tap + draggable combination semantics (the winia gesture system already distinguishes tap/drag).
- **Interaction emission**: gesture callbacks emit interactions explicitly — `on_press` emit_press (thumb
  halved while pressed), `on_drag_start` emit_drag_start, `on_drag_end/cancel`
  emit_drag_end + emit_release (aligned with Compose ThumbContent collecting press/drag —
  the gesture system does not emit automatically; added after real testing in 2026-08).
- **Drawing (M3 two independent track segments + endpoint-aligned stops)**:
  **The track visually spans the full component width** `[0, w]`; **stop indicators sit at the rounded centers of the track ends**
  (`corner = 8dp`, not flush to the edge); **the thumb end-point center = the stop center** — the slide range
  `[corner, w - corner]` does not span fully (the handle stops exactly on the stop);
  the active track `[0, value_pos - end_gap]` (Primary, full 8dp radius on the left end,
  small 2dp radius on the right end), the inactive track `[value_pos + end_gap, w]`
  (SecondaryContainer, 2dp on the left end, full 8dp on the right end);
  `end_gap = thumb_width/2 + 6dp` — **the thumb keeps a 6dp gap from the track**
  (`ThumbTrackGapSize`), so the two track segments do not touch; asymmetric corner radii use
  `RRect::new_rect_radii` (independent radius per corner — same approach as the old v1 physical_rrect_radii implementation);
  **Stop indicators**: 4dp dots at the centers of the outer ends of the two track segments — at the **start end** (left end of the active segment)
  the color matches the ticks of the same range when stepped (secondary_container, consistent with the other stop), and matches
  the active track when continuous (primary); at the **end end** (right end of the inactive segment) the color matches the active track
  (primary — when stepped this happens to equal the inactive tick color, consistent with the ticks);
  **Stops overlapping the thumb are not drawn** (both ticks and end stops check: if the center distance < (thumb width +
  stop diameter)/2 = 4dp, skip — when the value lands on a tick or an end point, the thumb does not cover the stop);
  **The focus ring wraps the thumb capsule** (not the whole component) — the framework gained `Modifier::no_focus_ring()`
  (disabling the whole-component automatic ring) + a parameterized `draw_focus` gap; the slider reads
  the focus state/ring opacity (`focus_indicator_alpha` animation) at render time inside the draw closure and reuses `render::draw_focus` to draw the ring;
  **The ring band centerline = the track ends** (`end_gap` = 8dp from the thumb center) — the ring band spacing matches the
  distance between the two track ends (16dp); the reference uses the at-rest thumb size (interaction narrowing does not shift the ring);
  **The thumb center is uniformly inset by the corner**: `corner + (w - 2×corner) × f` (the same for continuous/stepped,
  with end points landing on the stops); ticks are inset by the same formula; ticks are 4dp dots,
  colored differently inside and outside the active track range; the thumb is a rounded capsule (2dp wide during interaction);
  **Tap/drag conversion stays in sync**: `value_at_x` uses `(x - corner) / (w - 2×corner)`
- **Keyboard**: `on_key_event` + `focusable` — KeyDown steps, KeyUp triggers finished
  (aligned with `slideOnKeyEvents`); keys consumed by the focus node do not trigger framework focus navigation.
- **Pure conversion functions** (public, testable): `tick_fractions` / `snap_value` / `value_at_x` /
  `fraction_from_value`.

## 4. Tests

9 tests: tick fractions (Compose steps+2 semantics), snapping (nearest tick), position↔value conversion,
color resolution (including tick cross contrast and disabled opacity), keyboard stepping (1%/tick/Page/Home/End),
pixel-level (value=0.5 left primary right secondary, **white pixels in the track-thumb gap**,
thumb position, dual colors after steps tick insetting),
tap conversion (x=100/200 → value=5, verified with real callbacks).

## 5. Unimplemented items (gaps vs Compose)

- **RangeSlider** (two-thumb range slider) — neither the data structure (RangeSliderState) nor the gestures
  (two-thumb drag detection) are implemented;
- **M3 Expressive**: value indicator (floating value label), vertical slider,
  centered track, custom thumb/track slots (Compose advanced overloads);
- **RTL mirroring**: winia layout direction is already supported, but the slider does not do RTL inversion (the fraction is always from the left);
- **Semantics/accessibility**: `progressSemantics` (winia has no semantics system yet);
- Drag slop detection is handled uniformly by the framework gestures (differing in detail from Compose's pointerSlop);
- The new Compose corner shrinking / inset focus ring (Expressive track corner handling) is not implemented.
