# NavigationBar / NavigationBarItem components (aligned with material3)

> Benchmark: androidx-main `NavigationBar.kt` (v0_11_0 tokens) +
> `ShortNavigationBar.kt` (the M3 Expressive horizontal item) + `NavigationItem.kt`
> layout math
> M3 spec: https://m3.material.io/components/navigation-bar/specs
> Source: `winia/src/components/navigation_bar.rs`; examples: `examples/scaffold_demo.rs`
> (Scaffold integration), `examples/navigation_rail_demo.rs` (for comparison)

## 1. Variant overview

| Variant | Corresponds to | item layout | Use case |
|---|---|---|---|
| Default (vertical item) | M3 baseline | icon above / label below | compact windows |
| Horizontal item (`.icon_position(Start)`) | M3 Expressive ShortNavigationBar | icon left / label right, the pill wraps the whole group | medium windows |

M3 guidance: compact windows use the vertical item; medium windows use the horizontal item.

## 2. API

```rust
// Container: surfaceContainer base color, fixed height 80, items split the width equally (weight semantics) +
// 8dp spacing, RTL mirroring
NavigationBar::new(|ctx| { /* NavigationBarItem ×3~5 */ })
    .colors(NavigationBarColors { container })   // defaults to surfaceContainer
    .modifier(m)
    .build(ctx);        // in Scaffold scenes use .bottom_bar(|ctx| rail.build(ctx))

// item (vertical, default)
NavigationBarItem::new(selected, |ctx| { Icon... })
    .label(|ctx| Text::new("Home").build(ctx))
    .on_click(|| {})
    .enabled(true)
    .always_show_label(true)   // false: the label is hidden when unselected and the icon interpolates to center
    .colors(NavigationBarItemColors::from_theme(&theme))
    .interaction_source(source)
    .modifier(m)
    .build(ctx);

// item (horizontal, Expressive) — icon on the left, the pill wraps [icon+gap4+label] horizontally
NavigationBarItem::new(selected, |ctx| { Icon... })
    .label(...)
    .icon_position(NavigationItemIconPosition::Start)
    .build(ctx);
```

- **Items split and fill their slots** (the opposite of the rail's hugging semantics — bottom-bar tap targets occupy the full column width).
- The container height is fixed at 80dp (`NAVIGATION_BAR_HEIGHT` = TallContainerHeight).
- Badge usage: wrap a `BadgedBox` inside the icon slot (see examples/badge_demo.rs);
  the BadgedBox size = the anchor size and does not affect pill derivation. **The State read for a count badge must live
  inside the content closure** (read state in the nearest scope), otherwise the number does not update.

## 3. Indicator geometry (vertical item)

| Item | Value | Source |
|---|---|---|
| Pill size | 56×32 | ActiveIndicatorWidth/Height |
| Horizontal padding | (56−24)/2 = 16 | width derived from the icon |
| Vertical padding | (32−24)/2 = 4 | |
| Icon-label spacing | 4+4 (IndicatorVerticalPadding + IndicatorToLabelPadding) | |
| contentHeight | iconH + 4 + 4 + labelH | placeLabelAndIcon |
| Unselected !alwaysShowLabel | icon centers via interpolation, offset = iconDistance × (1−p) | |

- Dual progress animations: alphaProgress (stiffness 200 — the color/label fade) and
  sizeProgress (M3's `FastSpatial` token, spring 0.9/1400 — the pill's size and position), matching androidx
  the alphaAnimationProgress/sizeAnimationProgress split.

### Horizontal item geometry (Expressive)

- The pill wraps the whole [icon + gap(4) + label] group horizontally: width = iconW+4+labelW+2×16,
  height = max(iconH,labelH)+2×8; the content group is centered as a whole and everything is vertically centered.
- The label is always shown (alwaysShowLabel fade/position interpolation applies to vertical mode only); without a label it degrades to
  the vertical mode's 56×32 pill (TopIconOrIconOnlyMeasurePolicy).

## 4. Hover state layer / ripple (the IndicatorRipple split design)

- Child order `[indicator, icon, label?, ripple]` — the ripple is placed last (topmost z),
  the state layer covers both the colored pill and the content (for selected/unselected hover alike).
- The ripple node is always full-size (the unselected pill collapses to 0 width yet keeps a full hit area) and follows the indicator's
  animated position.
- Hover goes through the interaction source's hover_opacity (500ms tween); rendering clips to the Pill.
- Pixel regression: `unselected_item_hover_shows_state_layer_on_full_pill_rect`.

## 5. Scaffold integration and scroll-content clipping

- `Scaffold.bottom_bar(|ctx| NavigationRail... )` — the bottom slot is 80dp tall,
  and the content area yields automatically (content height = window − top − bottom).
- **Scroll-content overflow clipping**: a scroll container's measured_size is the full content height (needed by max_offset),
  and rendering clips by `scroll_viewport_height/width` with hit testing on the same terms — otherwise list items
  would draw on top of the bottom bar (fixed; see render.rs render_pass1 and
  hit_test_recursive).

## 6. Token mapping table

| Token | Value | winia constant |
|---|---|---|
| TallContainerHeight | 80 | `NAVIGATION_BAR_HEIGHT` |
| ItemHorizontalPadding (spacing) | 8 | `NAVIGATION_BAR_ITEM_SPACING` |
| ActiveIndicatorWidth / Height | 56 / 32 | same values as `NAVIGATION_RAIL_INDICATOR_*` |
| IconSize | 24 | `NAVIGATION_BAR_ICON_SIZE` |
| ItemActiveIcon / Indicator / LabelText | OnSecondaryContainer / SecondaryContainer / Secondary | `NavigationBarItemColors::from_theme` |
| InactiveIcon / InactiveLabelText | OnSurfaceVariant | same as above |
| DisabledAlpha | 38% | private constant |
| Horizontal: LeadingSpace×2 | 16×2 | `H_INDICATOR_HORIZONTAL_PADDING` (private) |
| Horizontal: IconLabelSpace | 4 | `START_ICON_TO_LABEL_PADDING` (private) |

## 7. Platform differences and deliberate simplifications

- No dedicated badge parameter (inside the androidx item it is also a BadgedBox composition — usage in §2).
- The horizontal/vertical morph transition (ShortNavigationBar's iconPosition animation) is not done — the two layouts
  are chosen explicitly via `.icon_position()` (the wide rail WideNavigationRail has a continuous-morph version).
- windowInsets does not apply (no system-bar overlap on desktop).

## 8. Tests

| Test | Coverage |
|---|---|
| `navigation_bar_tokens_match_androidx_main` | token assertions (including horizontal item tokens) |
| `item_colors_follow_v0_11_0_tokens` | the 7-color token mapping |
| `bar_splits_width_equally_with_spacing_and_rtl_mirrors` | equal split + RTL mirroring |
| `selected_item_geometry_matches_androidx_place_label_and_icon` | selected layout math |
| `unselected_item_without_always_label_centers_icon` | centering interpolation |
| `always_show_label_keeps_positions_stable_when_unselected` | position stability |
| `enabled_item_indicator_carries_pill_ripple_and_dynamic_background` | node responsibility separation |
| `disabled_item_has_no_interaction_elements` | the disabled state |
| `horizontal_item_geometry_matches_androidx_place_label_and_start_icon` | horizontal math |
| `horizontal_item_without_label_falls_back_to_circular_indicator` | the horizontal fallback |
| `scaffold_bottom_bar_integrates_navigation_bar` | Scaffold integration |
| `unselected_item_hover_shows_state_layer_on_full_pill_rect` | hover state-layer pixels |
| visual_matrix `navigation_bar_*` ×2 | pixel regressions (pill/RTL/horizontal wrapping) |