# RadioButton Component (material3 parity)

> Branch: `radio-button` (branched off v2)
> Parity: material3 1.4.0 `RadioButton` (Compose androidx-main RadioButton.kt)

## 1. API

```rust
RadioButton::new(selected: bool)              // parity with RadioButton(selected, ...)
    .on_click(|| {})                          // parity with onClick (None → not interactive)
    .enabled(bool)                            // parity with enabled
    .colors(RadioButtonColors)                // parity with colors
    .interaction_source(source)               // parity with interactionSource (hoisted)
    .modifier(Modifier)                       // external modifiers
    .build(ctx);

// Partial color override (parity with RadioButtonDefaults.colors(...): unset parameters keep their defaults):
RadioButtonDefaults::radio_button_colors(&theme)
    .copy(Some(selected_color), None, None, None)   // change only the selected color; the other three keep their tokens
// Group semantics (parity with Modifier.selectableGroup()):
Row::new().modifier(Modifier::new().selectable_group()).build(ctx, |ctx| { /* radios */ })
```

- `RadioButtonColors::copy(selected, unselected, disabled_selected, disabled_unselected)` corresponds to Compose's
  `RadioButtonColors.copy(...)`, whose KDoc states that `Color.Unspecified` means "keep the source value". winia's `Color` is 8-bit
  sRGB and has no "unspecified color space" state (`TRANSPARENT` is a real colour, not a placeholder), so `Option<Color>` is used here,
  where `None` is Compose's `Unspecified`.

- The component itself holds no state: `selected` is passed in by the caller, and the click callback lets the caller decide the newly selected item
  (controlled semantics, consistent with `Checkbox`/`IconToggleButton`).
- When `on_click` is `None`, **no clickable is attached** — non-interactive but rendered normally
  (aligning with Compose's `onClick = null` semantics; the screen-reader case is managed by the outer selectable).
- Radio group: mutual exclusion among multiple `RadioButton`s is maintained by caller state (the demo shows the
  Compose RadioGroupSample-equivalent pattern: one `State<String>` plus, per item,
  `selected == label` plus update on click).

## 2. Default values (parity with `RadioButtonDefaults` / `RadioButtonTokens` v0_117)

| Item | Value |
|---|---|
| Visual size | 20×20 (`IconSize`) |
| Touch target / state layer | 40×40 (`StateLayerSize`, shape Circle) |
| Ring stroke | 2 (`RadioStrokeWidth` — outer ring mid-stroke radius (20-2)/2 = 9) |
| Selected dot | diameter 10 (`RadioButtonDotSize = 12`, drawn radius = 12/2 - 2/2 = 5) |
| Ripple | `ripple(bounded = false, radius = 20)` — unbounded circle |

### Colours (`RadioButtonColors::from_theme`)

| State | Icon colour |
|---|---|
| selected | Primary |
| unselected | OnSurfaceVariant |
| disabled selected | OnSurface @ 38% |
| disabled unselected | OnSurface @ 38% |

Colours only distinguish enabled×selected (`RadioButtonColors` has four fields, no hover/focus/press
  variants — interaction feedback is carried by ripple/state layer; in `RadioButtonTokens` the
  Selected/Unselected Hover/Focus/Pressed IconColor values equal the static colours, and Compose
  `RadioButtonImpl` likewise does not read interaction state for colours).

## 3. Implementation details

- Composition: outer 40×40 node (clip Circle so the focus ring can infer the shape) →
  `clickable_with_source` + unbounded ripple → inner 20×20 visual node
  (`border` with a 2dp Circle stroke = the ring).
- Selected dot: 10×10 leaf node (solid `background` Circle),
  with a `graphics_layer` scale 0↔1 animation. Visually equivalent to Compose's
  `animateDpAsState(dotRadius) + drawCircle(Fill)` (linear radius animation 0→5dp) —
  the concentric circle grows from 0 up to its final radius.
- Colour animation: `animate_color_as_state` with M3's `DefaultEffects` spring
  (`material3/RadioButton.kt:237`: `animateColorAsState(…, MotionSchemeKeyTokens.DefaultEffects.value())`;
  winia's `SpringSpec::effects_default()` is spring(1.0, 1600)). The renderer `peek()`s the animated
  value and never recomposes.
- The dot's spec is M3's `FastSpatial` token, spring(0.9, 1400) (`material3/RadioButton.kt:86`,
  winia's `SpringSpec::spatial_fast()`). It used to approximate it with a no-bouncy 400, while its
  comment quoted "spring(600/30)" — neither is the token.
- Pixel-level verification: selected/unselected/disabled three states + deselect transition frames preserving colour (an instant colour switch would swallow
  the exit animation) + animation run to completion back to unselected — 5 tests in total (raster surface assertions; note
  that `raster_n32_premul` little-endian pixels are BGRA layout; reads transpose to (R,G,B) semantics).

## 4. Differences from Checkbox (comparison)

| Dimension | Checkbox | RadioButton |
|---|---|---|
| Visual | 20×20 rounded box + checkmark/horizontal bar | 20×20 ring + inner dot |
| Selection animation | checkmark/horizontal bar scale 0↔1 | inner dot scale 0↔1 (radius animation equivalent) |
| Colour model | 12 fields (box/border/checkmark×state) | 4 fields (selected/unselected×enabled) |
| State | ToggleableState (including Indeterminate) | bool |
| Shape | RoundedRect(2) | Circle |

## 5. Semantics (accessibility)

- **Group**: `Modifier::selectable_group()` (parity with Compose's `Modifier.selectableGroup()`,
  `foundation/selection/SelectableGroup.kt:30`) marks a group of radios as one node of a "selectable collection"; in the semantics tree and the debug channel
  `sem` it appears as `selectableGroup: true`, with items as its children (each carrying `role: "radioButton"`).
  Note winia currently does **not** have Compose's `CollectionInfo` derivation (`ui/platform/accessibility/CollectionInfo.android.kt`
  folds a group + its items into "item N of M"); winia only exposes the flag, leaving cross-platform bridging to the integrator.
- **Single item**: `RadioButton` declares `Role.RadioButton` + the `selected` state (already in place).
- Keyboard arrow-key navigation within a group is still not done (framework-level focus is supported, but up/down switching within a group is unimplemented).

## 6. Unimplemented items (gaps vs Compose)

- A generic modifier like `selectable(role = Role.RadioButton)` that "adds selectable semantics to any node" (in winia this is currently declared by
  the `RadioButton` component itself);
- `minimumInteractiveComponentSize()` (Compose's 48dp minimum interactive size) — winia uses
  StateLayerSize 40×40 as the touch target (same as checkbox);
- Arrow-key navigation within a group (see above).
