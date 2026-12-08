# Floating Action Button

The Winia `FloatingActionButton` / `ExtendedFloatingActionButton` align with the Material 3 FAB family (icon + extended variants), using the Builder + content-closure API.

## Usage

```rust
FloatingActionButton::new()
    .on_click(|| println!("add"))
    .build(ctx, |ctx| {
        Icon::svg_path("M12 5v14M5 12h14").build(ctx);
    });
```

Size variants:

```rust
FloatingActionButton::small();   // 40dp, compatibility variant, no longer the preferred M3 size
FloatingActionButton::new();     // Regular, 56dp
FloatingActionButton::medium();  // 80dp, M3 Expressive
FloatingActionButton::large();   // 96dp
```

`FloatingActionButtonSize::icon_size()` gives the recommended icon size: 24 dp for Small/Regular,
28 dp for Medium, and 36 dp for Large — material3's corrected `LargeIconSize`
(`FloatingActionButton.kt:509-510`), which overrides the 32 dp token it calls incorrect.

## Colors

The default colors are `primaryContainer` / `onPrimaryContainer`. Theme color mappings are also available:

```rust
FloatingActionButton::new()
    .colors(FloatingActionButtonDefaults::secondary_colors(&WiniaTheme::colors()))
    .build(ctx, |ctx| { /* icon */ });
```

Available mappings include:

- `colors`: Primary Container / On Primary Container (default)
- `primary_colors`: Primary / On Primary
- `secondary_colors`: Secondary / On Secondary
- `tertiary_colors`: Tertiary / On Tertiary
- `from_pair`: custom container and content colors
- `from_container`: derives the content colour from the container alone (`contentColorFor`), for a
  caller-supplied container that names no pair

The disabled state registers no click, focus, or ripple, and approximates the Material 3 disabled token with a 12% `onSurface` container color and a 38% content color.

## Interaction and shadow

Once `on_click` is set, the component registers `clickable_with_source`, Focusable, Hoverable, and a bounded ripple. The focus ring, ripple, background, and shadow share the same `Shape`.

The default elevation is 6dp, 12dp when pressed, and 8dp when focused/hovered; shadows are drawn by Skia native ambient/spot lights, using ambient 12.5% black (`0x20`) and spot 31% black (`0x50`) by default. This is a revertible tweak for improved clarity; the old values were ambient 10% (`0x19`) / spot 25% (`0x40`). Colors can be overridden via `Modifier::ambient_shadow_color` / `spot_shadow_color`; also provided:

- `FloatingActionButtonDefaults::lowered_elevation()`: for use when attached to other surfaces
- `FloatingActionButtonDefaults::bottom_app_bar_elevation()`: bottom app bar scenario, all shadows 0dp

## Design sources

- [Material 3 FAB specs](https://m3.material.io/components/floating-action-button/specs)
- [Jetpack Compose FloatingActionButton.kt](https://github.com/androidx/androidx/blob/androidx-main/compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/FloatingActionButton.kt)

## Current differences

- The project has no semantics tree yet, so `contentDescription`/accessibility semantics are still supplied by higher-level capabilities.
- The FAB default visual shape, ripple, and focus ring are the M3 rounded-corner rectangle; the current framework hit-test still uses layout rectangle bounds.
- The default shape approximates the M3 tokens: Small=CornerMedium (12dp), Regular=CornerLarge (16dp), Medium=LargeIncreased (20dp), Large=CornerExtraLarge (28dp).
- The circle shape is used only when the caller explicitly passes `.shape(Shape::Circle)`.

## Examples and tests

```bash
cargo run -p winia --example floating_action_button_demo
cargo test -p winia floating_action_button
cargo test -p winia --test render_snapshot
```

## ExtendedFloatingActionButton (M3 extended FAB, implemented)

```rust
// expanded binds State<bool> — collapsed 56×56 (icon-only, centered, same as FAB); expanded shows [icon|text]
let expanded = ctx.remember(|| true);
ExtendedFloatingActionButton::new(
    |ctx| Text::new("Create").build(ctx),      // text slot (LabelLarge)
    |ctx| Icon::svg_path(PLUS).size(24.0).build(ctx),
    expanded.clone(),
)
.on_click(|| {})
.colors(...)            // default PrimaryContainer / OnPrimaryContainer
.elevation(FloatingActionButtonDefaults::elevation())  // L3 / hover L4
.build(ctx);
```

### Tokens (androidx-main ExtendedFabPrimaryTokens / FabBaselineTokens)

| Item | Value | winia constant |
|---|---|---|
| Height | 56 | `EXTENDED_FAB_HEIGHT` |
| Collapsed width | 56 (= FabBaseline.ContainerWidth) | `EXTENDED_FAB_COLLAPSED_WIDTH` |
| Expanded min width | 80 | `EXTENDED_FAB_MIN_EXPANDED_WIDTH` |
| Shape | CornerLarge (16 dp) | `FloatingActionButtonDefaults::extended_fab_shape()` |
| Expanded padding | start 16 / icon-text 12 / end 20 | private constants |
| Container/content color | PrimaryContainer / OnPrimaryContainer | taken directly from theme |
| Text style | LabelLarge | theme.typography().label_large |

### Size variants: `ExtendedFabSize`

These correspond to three independent upstream composables: `SmallExtendedFloatingActionButton`, `MediumExtendedFloatingActionButton`,
`LargeExtendedFloatingActionButton` (`FloatingActionButton.kt:396/461/526`; the icon+text overloads are at `:659/726/793`).
These are not scaled variants — **the entire metric set swaps together**, so winia also has a single entry point:

```rust
ExtendedFloatingActionButton::new(text, icon, expanded)
    .size(ExtendedFabSize::Medium)
    .build(ctx);
```

| Item | Small | Medium | Large | Source |
|---|---|---|---|---|
| ContainerHeight (= collapsed width) | 56 | 80 | 96 | `*ExtendedFabTokens.ContainerHeight` |
| Leading/TrailingSpace | 16 | 26 | 28 | `*ExtendedFabTokens` |
| IconLabelSpace | 8 | **12** | **16** | the tokens say 8/16/20; upstream overrides the latter two (the source's own TODO admits the tokens are wrong) |
| Shape | CornerLarge 16 | LargeIncreased 20 | CornerExtraLarge 28 | `FloatingActionButtonDefaults.*ExtendedFabShape`; Medium's token line is commented out upstream |
| IconSize | 24 | 28 | 32 | `*ExtendedFabTokens.IconSize` (not enforced by the component; sizing is up to the caller via `Icon::size`) |
| Text style | TitleMedium | TitleLarge | HeadlineSmall | `*ExtendedFabTextStyle` |

The collapsed width equals the `ContainerHeight` of that size: the upstream `*ExtendedFabMinimumWidth` is exactly it, so the sized collapsed state is a square.

**Naming no size takes a different set**: the un-suffixed upstream `ExtendedFloatingActionButton` is an independent composable,
using `ExtendedFabPrimaryTokens` (height 56, CornerLarge 16) + four private constants (start 16 / icon-text 12 /
end 20 / min width 80). It shares the `Small` height but differs in padding and text style, so `size()` sets no default.

**No deviation here — checked against the source, because an earlier note claimed one.** This
doc used to say the un-suffixed form collapses to `ExtendedFabMinimumWidth` (80) upstream while
winia collapses to 56, calling it deliberate. Upstream does the opposite: the overload's own
modifier is

```kotlin
Modifier.sizeIn(minWidth = if (expanded) ExtendedFabMinimumWidth else FabBaselineTokens.ContainerWidth)
```

(`FloatingActionButton.kt:889-896`), and `FabBaselineTokens.ContainerWidth` is 56.0.dp — so 56
collapsed IS upstream's number, and 80 is where it starts once expanded. winia matches; there is
nothing to restore.

### Animation semantics (aligned with androidx)

- progress p = animate_float_as_state(expanded, M3's `FastSpatial` token = spring(0.9, 1400))
- width = lerp(collapsed width, max(min width, start+icon+gap+text+end), p) — the collapsed width and the per-item paddings come from the current metric set
- icon x: slides from centered to the start padding; text opacity = p (FastEffects fade in/out),
  and position slides from centered to the right of the icon
- the progress read during measure registers layout_deps — animation frames re-measure only, without recomposition
- the content-only Row form (`content(...)`) also varies with size: the un-suffixed variant has 20 on each side and min width 80;
  sized variants take the Leading/TrailingSpace of their size on each side and ContainerHeight as the min width

### Typical usage: wide-rail header

The M3 pattern — when a WideNavigationRail is expanded, the header uses an Extended FAB; when collapsed, a regular FAB
(see examples/navigation_rail_demo.rs).
