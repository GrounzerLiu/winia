# Switch component

> Branch: `switch` (split off from v2)
> Design: a two-layer ripple model + the "28×28 handle container" structure (user-defined)

## 1. API

```rust
Switch::new(checked: bool)                        // counterpart to Switch(checked, ...)
    .on_checked_change(|checked: bool| {})        // counterpart to onCheckedChange (click callback receives !checked)
    .enabled(bool)
    .colors(SwitchColors)
    .interaction_source(source)
    .modifier(Modifier)
    .build(ctx, |ctx| { /* thumbContent: the icon inside the thumb (empty closure = none) */ });
```

- Controlled semantics are the same as Checkbox: the caller owns the state, and the click callback receives the negated value.
- The `build` content closure corresponds to M3 `thumbContent`; the inner Icon's Auto tint
  automatically follows `SwitchColors.icon_color(...)`.

## 2. Structure and defaults

| Item | Value |
|---|---|
| Track | 52×32, CornerFull, 2dp border (drawn inset, not exceeding the component bounds) |
| Handle container | fixed 28×28 (with unbounded ripple); off at (2,2), on at (22,2) |
| Center circle | 16×16 off, 24×24 on, 28×28 pressed/dragged (centered in the container, color transitions) |
| Thumb content icon | 16×16 (`SwitchDefaults.IconSize`) |
| Ripple | unbounded on the handle container: the background circle diameter = the container diagonal, the foreground radius = the diagonal, clipped to the background circle |
| Focus ring | Secondary (`SwitchTokens.FocusIndicatorColor`, different from other components' Primary) |

### Colors (`SwitchColors::from_theme`)

| State | Thumb | Track | Border |
|---|---|---|---|
| On | OnPrimary | Primary | transparent |
| Off | Outline | SurfaceContainerHighest | Outline |
| Disabled on | Surface | OnSurface@12% over Surface | transparent |
| Disabled off | OnSurface@38% over Surface | SurfaceContainerHighest@12% over Surface | OnSurface@12% over Surface |

Icon color: checked=OnPrimaryContainer, unchecked=SurfaceContainerHighest,
disabled uses the token alpha (38%/38%) over Surface.

## 3. Implementation details

- Composition structure: track (52×32, dynamic background color + dynamic border color + clickable + drag)
  → handle container (28×28, dynamic x offset + unbounded ripple)
  → center circle (dynamic size + dynamic background color, centered in the container).
- Transitions: track, border and thumb colours (an 180 ms EaseOutCubic fade — a winia addition, since
  M3's `Switch.kt` applies those colours directly), the handle's x (2↔22) and the thumb's size (16↔28)
  both on M3's `FastSpatial` token, spring(0.9, 1400) (`Switch.kt:162`;
  `SpringSpec::spatial_fast()`).
- Press: the center circle grows to 28 (animated) and holds while pressed; on release it returns to 16 (off)
  or 24 (on) depending on the state.
- Drag toggle: the track carries `on_drag_start/on_drag/on_drag_end/on_drag_cancel` —
  during the drag the container follows the finger (offset clamped to 2..22, center circle held at 28), and release decides the target state by the midpoint 12
  (past it toggles, not past it springs back); the release position becomes the animation start
  (written via `set_silent` to avoid first springing back to the old target). Clicks (within slop) still toggle via clickable.
- Press coordinates: when the Ripple and clickable are on different nodes, the framework converts the press point into the Ripple
  node's local space (`press_interaction_down`), and the ripple anchors at the press point.
- Disabled: clickable/ripple/focusable are not registered, and the disabled color set is used.

## 4. Unimplemented / follow-ups

- The Secondary focus ring shape follows the track pill (already available).
