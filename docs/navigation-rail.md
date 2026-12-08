# NavigationRail / WideNavigationRail components (material3-aligned)

> Benchmarked against: androidx-main `NavigationRail.kt` (785 lines, Collapsed baseline) +
> `WideNavigationRail.kt` (1422 lines, M3 Expressive wide rail) + `NavigationItem.kt`
> for its Start layout math
> M3 spec: https://m3.material.io/components/navigation-rail/specs
> Source: `winia/src/components/navigation_rail.rs`; examples: `examples/navigation_rail_demo.rs`

## 1. Variant overview

| Component | Corresponding M3 | Width | item icon position | label |
|---|---|---|---|---|
| `NavigationRail` | Collapsed baseline | 80dp | top (Top) | optional, controlled by alwaysShowLabel |
| `WideNavigationRail` | Expressive wide rail | **96 ↔ 220..360dp animated** (see §5) | top when collapsed / start when expanded (morphing) | **required, always shown** |
| `ModalWideNavigationRail` | Expressive modal wide rail | same as the wide rail when collapsed; raises a scrim layer when expanded | same as above | same as above |

## 2. NavigationRail API

```rust
// Container: Surface base color, full height, vertical padding 4, item spacedBy(4), horizontally centered
NavigationRail::new(|ctx| { /* NavigationRailItem ×3~7 */ })
    .container_color(c)          // defaults to theme.surface (note: NOT surfaceContainer)
    .header(|ctx| { /* FAB / logo */ })   // an 8dp Spacer is inserted automatically after it
    .window_insets(WindowInsets::new(l, t, r, b))  // all zeros by default on desktop (see §8)
    .modifier(m)
    .build(ctx);

// item: icon on top, label below; the 56×32 pill is derived from the icon
NavigationRailItem::new(selected, |ctx| { Icon... })
    .label(|ctx| Text::new("Home").build(ctx))
    .on_click(|| {})
    .enabled(true)
    .always_show_label(true)     // when false, unselected items hide the label and the icon interpolates toward center
    .colors(rail_item_colors(&theme))
    .interaction_source(source)
    .modifier(m)
    .build(ctx);
```

- item **hugs content, minimum width 80dp** (androidx `widthIn(min=80)` semantics — does not fill the width horizontally,
  previously the navigation bar's equal-division semantics were used by mistake, which squeezed sibling nodes out of the window; see the regression test
  `bounded_item_hugs_content_instead_of_filling_width`).
- item height baseline **56dp** (= ActiveIndicatorWidth), not the navigation bar's 80.
- Color tokens are identical to the navigation bar → `NavigationRailItemColors` is
  a type alias of `NavigationBarItemColors` (built by `rail_item_colors(&theme)`).

## 3. Indicator geometry (with/without label branches)

| Item | With label | Without label |
|---|---|---|
| Vertical inner padding | (32−24)/2 = **4** | (56−24)/2 = **16** |
| Pill size | 56×32 | **56×56 circle** (CornerFull) |
| Content arrangement | icon above / label below, spacing 4+4 | all centered (placeIcon) |

- Pill width = iconW + 2×16; the selected expansion animation is driven by sizeProgress (stiffness 400).
- When unselected with alwaysShowLabel=false, the icon interpolates toward center (offset = iconDistance × (1−p)).

## 4. Hover state layer / ripple (aligned with androidx's separated IndicatorRipple design)

- Child node order `[indicator, icon, label?, ripple]` — the ripple is **placed last (topmost in z)**,
  the state layer draws over the colored pill and the content (hovered items have a state layer whether selected or not).
- The ripple node is **constantly full-size**: when unselected the colored pill collapses to 0 width, but the hover hit area is still the full
  pill rectangle, and it follows the indicator's animated position (aligned with the visible icon).
- hover enter/exit drives hover_opacity through the interaction source (500ms tween); clipped to the Pill at render time.
- Accessibility/interaction chain: `clickable_with_source` already includes Hoverable — no extra wiring needed.

## 5. WideNavigationRail (Expressive wide rail)

```rust
let state = WideNavigationRailState::new(ctx);   // collapsed by default
state.expand(); state.collapse(); state.toggle(); // target toggling (synchronous simplified version)

WideNavigationRail::new(state.clone(), |ctx| { /* items */ })
    .header(|ctx| { /* menu/FAB */ })
    .container_color(c)
    .build(ctx);

// item: label is required and always shown; progress binds to the container's expansion progress (0=Top layout, 1=Start layout)
WideNavigationRailItem::new(selected, |ctx| { Icon... }, |ctx| { Text... })
    .progress(progress_state)
    .on_click(|| {})
    .build(ctx);
```

### 5.1 ModalWideNavigationRail (modal wide rail)

When collapsed it is just a plain collapsed wide rail left inside the layout flow; when expanded it goes through `open_overlay(modal: true)`
to raise a scrim-backed overlay. Upstream uses `ModalWideNavigationRailDialog` to do the same thing.

```rust
let state = WideNavigationRailState::new(ctx);
ModalWideNavigationRail::new(state.clone(), |ctx| { /* items */ })
    .header(|ctx| { /* menu/FAB */ })
    .hide_on_collapse(false)        // true = the dismissible variant, draws nothing at all while collapsed
    .collapsed_shape(Shape::Rectangle)
    .expanded_shape(modal_rail_expanded_shape())   // CornerLarge 16dp
    .container_color(c)             // collapsed state, defaults to surface
    .modal_container_color(c)       // expanded state, defaults to surfaceContainer
    .expanded_header_top_padding(64.0)   // see the "alignment" notes below
    .build(ctx);
```

- The content closure is `Fn`, not `FnOnce` — the overlay re-composes its content every frame.
- **The collapsed rail stays in the layout when expanded**. Upstream states the rule plainly: inside `if (!hideOnCollapse)`, the
  rail is "Keep this rail even when expanded so that **screen layout doesn't change**"
  (`WideNavigationRail.kt:570-571`); only its content becomes "composed only when collapsed" (`:585-590`).
  winia previously pulled the whole node out when expanded, effectively removing a 96dp column from the caller's row, **shifting every later column left**.
  It now matches upstream: the container is always present (`progress` pinned at the collapsed end) and only the modal layer moves.
  `hide_on_collapse` is the opposite rule — neither state draws the in-flow rail, and its slot is the caller's responsibility.

**Item alignment between the collapsed and expanded states** (`expandedHeaderTopPadding`, `WideNavigationRail.kt:527` and
`:666`): upstream describes this parameter as "usually used to **align the expanded animation's content with the collapsed state**"
  (`:508-510`). The vertical rhythm of the two states differs to begin with:

| | Collapsed | Expanded |
|---|---|---|
| item height | 64 | 56 |
| item spacing | 4 | 0 |
| **pitch** | **68** | **56** |

So **a one-to-one item correspondence is mathematically impossible**; each item differs by 12dp between the ends (measured: first item delta 0,
items 2/3/4 by 12/24/36). What can be aligned is the **first item**, and `expanded_header_top_padding` exists for exactly that —
it is added on top of the expanded panel's header slot (so via `headerOffset = header_height + HeaderSpaceMinimum(40)`
the first item gets pushed down). Both upstream usages pass `64.dp` (`NavigationRailSamples.kt:206` and
`NavigationSuiteScaffoldDemo.kt:164`); the value is "the height of the top bar the panel has to cross", which is why the docs say it depends on the layout.

Two prerequisites make the alignment work:

1. **The rail must sit at the window's leading edge** — the panel always opens at the window's leading edge (`TopStart`); with the rail anywhere else it can never
   be covered by it. The upstream sample places the modal rail as the `Row`'s first child.
2. **The expanded panel's header slot exists even when the caller passes no header** — the upstream call site is
   `header = { Box(Modifier.padding(top = ...)) { header?.invoke() } }`; the lambda is always non-null,
   so layout always measures one header placeable and the padding can carry the items along. winia mirrors this.

Measured (900dp window, Scaffold top bar 64dp): the first item's window y is 204 on both sides, delta = 0.
- The expanded container's width follows the same measuring strategy as the wide rail (starting at 220, content-driven, capped at 360),
  but the animation token switches to `FastSpatial`.
- The scrim is rendered by `modal: true`, not drawn by the rail itself; both clicking the mask and Escape go through the overlay's
  dismiss channel into `on_dismiss`, collapsing the same state.
- The position is `PopupPosition::TopStart` (not `TopLeft`, and not `Center`):
  `TopStart` mirrors by direction and `Center` centers on its own size — the modal rail must hug the leading edge.

- The container width interpolates by progress between **96 ↔ the expanded width**; measure reads the progress and registers
  layout_deps — animation frames only re-measure, no recomposition.
- **The expanded width is neither a fixed value nor "as wide as the window"**. androidx treats
  `ExpandedRailMinWidth`(220) and `ExpandedRailMaxWidth`(360) as two animated values,
  then settled by measurement (`WideNavigationRail.kt:270-305`, `:387-405`):

  ```
  width = actualMinWidth                       // 220
  if (expanded && widestElement > max(220, actual_expanded_width))
      width = widthFullRange narrowing toward 360
  ```

  That is: **the default expanded width is 220**; only when the content (item content +
  `WNRItemHorizontalPadding`×**2** — the item itself keeps 20 on both sides, which in code is
  `size.width + WIDE_RAIL_ITEM_H_PADDING * 2.0` — or the header's own width) is wider than 220
  does it grow, with 360 as the ceiling and never wider than the window.
  Upstream's own tests pin both ends: `rail_expanded_size` (three items) asserts
  `ContainerWidthMinimum`, and `rail_expanded_maxSize` (a 400dp header spacer) asserts
  `ContainerWidthMaximum`. winia's counterparts are
  `wide_rail_width_endpoints_match_tokens` +
  `wide_rail_expands_past_the_minimum_for_a_wide_header`.
- The item geometry is linearly interpolated by progress between the Top and Start endpoints:
  the indicator goes from 56×32 (behind the icon) to the large horizontal pill wrapping
  [icon+gap(8)+label] (height = max(iconH,labelH)+2×16 = 56); the pill x=20, the icon x=36, the
  label x=68, sliding with progress. This used to say gap4 / height +16 / inset 16, which are the
  pre-6d1b560 numbers.
- **Simplification noted**: androidx uses dynamic PaddingValues + a segmented label formula (switching the x
  formula and fading the label out at p>0.5); this implementation is a continuous lerp with matching endpoint visuals.
- The container's top padding is 44dp (TopSpace); expanded, an item fills the rail width (a
  full-width hit target), and its content starts aligned: the pill leads at 20
  (`WNRItemHorizontalPadding`), the icon a further 16 (`FullWidthLeadingSpace`) = 36, and the
  label at 68.
- Items likewise hug content with a minimum width of 96 (CollapsedTokens.ContainerWidth).
- **The wide rail item's vertical rhythm changes with expansion**; each end has its own token set:

  | | Collapsed (Top) | Expanded (Start) |
  |---|---|---|
  | item min height | `TopIconItemMinHeight` = BaselineItem.ContainerHeight = **64** | `minimumA11ySize` = **48** |
  | spacing between items | ItemVerticalSpace = **4** | **0** |
  | pill height | VerticalItem.ActiveIndicatorHeight = **32** | HorizontalItem.ActiveIndicatorHeight = **56** |
  | icon-label spacing | VerticalItem.IconLabelSpace = **4** | HorizontalItem.IconLabelSpace = **8** |
  | content leading inset | centered | WNRItemHorizontalPadding **20** + FullWidthLeadingSpace **16** |

  The first two are `animateDpAsState` animated values upstream (`WideNavigationRail.kt:279-289`),
  which winia interpolates linearly by expansion progress. Note the wide rail item's 64 and the plain rail's 56 are **different tokens**,
  not two spellings of the same value.
- The gap after the wide rail header = **40dp** (`HeaderSpaceMinimum`), which is not the same token as the plain rail's 16dp:
  the plain rail's 8dp Spacer lands inside a `spacedBy(4)` Column
  (4+8+4=16), while the wide rail uses `headerPlaceable.height + WNRHeaderPadding`.
- The wide rail header **mirrors to the right edge under RTL** (`WIDE_INDICATOR_H_PADDING` is a leading
  value, not a left value); items sit at `(width - w)/2`, which is symmetric and keeps its position after mirroring.
  The direction is captured at compose time and passed into the policy — placement runs after composition,
  when `direction::current()` is no longer the truth.

## 6. Token mapping table

| Token | Value | winia constant |
|---|---|---|
| NarrowContainerWidth | 80 | `NAVIGATION_RAIL_WIDTH` |
| VerticalItem.ActiveIndicatorWidth / Height | 56 / 32 | `NAVIGATION_RAIL_INDICATOR_WIDTH` / `_HEIGHT` |
| BaselineItem.IconSize | 24 | `NAVIGATION_RAIL_ICON_SIZE` |
| ItemHeight (=ActiveIndicatorWidth) | 56 | `NAVIGATION_RAIL_ITEM_HEIGHT` |
| CollapsedTokens.ContainerWidth | 96 | `WIDE_RAIL_COLLAPSED_WIDTH` |
| ExpandedTokens.ContainerWidthMinimum | 220 | `WIDE_RAIL_EXPANDED_MIN_WIDTH` |
| ExpandedTokens.ContainerWidthMaximum | 360 | `WIDE_RAIL_EXPANDED_MAX_WIDTH` |
| ExpandedTokens.ModalContainerShape (CornerLarge) | 16 | `modal_rail_expanded_shape()` |
| CollapsedTokens.TopSpace | 44 | `WIDE_RAIL_TOP_PADDING` |
| WNRItemHorizontalPadding | 20 | `WIDE_RAIL_ITEM_H_PADDING` |
| BaselineItem.HeaderSpaceMinimum (wide rail header gap) | 40 | `WIDE_RAIL_HEADER_PADDING` |
| ItemVerticalPadding / RailVerticalPadding | 4 / 4 | private constants |
| BaselineItem.ContainerHeight (wide rail item min height when collapsed) | 64 | `WIDE_RAIL_ITEM_MIN_HEIGHT` |
| minimumA11ySize (wide rail item min height when expanded) | 48 | `WIDE_RAIL_ITEM_MIN_HEIGHT_EXPANDED` |
| HorizontalItem.ActiveIndicatorHeight (Start pill height) | 56 | derived from `WIDE_START_INDICATOR_V_PADDING` |
| HorizontalItem.IconLabelSpace (Start icon-label gap) | 8 | `WIDE_START_ICON_LABEL_GAP` |
| ItemVerticalSpace (item spacing when expanded) | 0 | `WIDE_RAIL_ITEM_GAP_EXPANDED` |
| NavigationRailHeaderPadding (plain rail header gap, including the spacing on both sides) | 4+8+4=16 | private constant `HEADER_SPACER` |
| ItemActiveIndicatorIconLabelSpace | 4 | private constant `ITEM_ICON_LABEL_GAP` |
| 7 color tokens | same as the navigation bar | `rail_item_colors(&theme)` |

### Motion tokens (`MotionScheme`, switching with the theme's standard/expressive)

| Purpose | Token | standard value | winia |
|---|---|---|---|
| plain rail item fade-in | `DefaultEffects` | 1.0 / 1600 | `rail_alpha_spec()` |
| plain rail pill size | `FastSpatial` | 0.9 / 1400 | `rail_item_size_spec()` |
| wide rail container expansion | `DefaultSpatial` | 0.9 / 700 | `rail_container_spec()` |
| **modal** wide rail expansion | `FastSpatial` | 0.9 / 1400 | `modal_rail_container_spec()` |
| wide rail item morph | `DefaultSpatial` | 0.9 / 700 | `wide_rail_item_morph_spec()` |

Note that the last two rows are counter-intuitive: the wide rail item's morph uses the **slower** `DefaultSpatial`
(`NavigationItem.kt:486-491`, `:1232-1237`), while the modal rail container uses `FastSpatial`
(`WideNavigationRail.kt:269`). `the_rail_springs_are_the_tokens_its_sources_name`
asserts them one by one.

## 7. Platform differences and intentional simplifications

- **windowInsets**: all zeros by default on desktop. The API is reserved (the `WindowInsets` struct +
  `.window_insets()`); future Android support or custom window decorations (a title bar emulating the status bar)
  will fill in the real sizes at the platform layer.
- **PredictiveBack scaling**: depends on the Android back-gesture progress input, which has no source on desktop.
- **Wide rail morph intermediate states**: a continuous lerp replaces androidx's segmented formula (see §5).
- **Wide rail state machine**: a synchronous simplified version (androidx uses suspend + Animatable + Saver).

## 9. Tests

| Test | Coverage |
|---|---|
| `navigation_rail_tokens_match_androidx_main` | token value assertions |
| `selected_item_geometry_matches_androidx_place_label_and_icon` | selected layout math |
| `unselected_item_without_always_label_centers_icon` | centered interpolation + ripple following |
| `no_label_item_gets_circular_full_size_pill` | 56×56 circular pill |
| `bounded_item_hugs_content_instead_of_filling_width` | hug-width regression |
| `disabled_item_has_no_interaction_elements` | no interaction elements when disabled |
| `unselected_item_hover_shows_state_layer_on_full_pill_rect` | hover state layer pixels |
| `wide_rail_width_endpoints_match_tokens` | width endpoints 96/220/window constraint |
| `wide_rail_expands_past_the_minimum_for_a_wide_header` | content-driven growth and the 360 cap |
| `wide_rail_header_mirrors_under_rtl_and_items_do_not` | RTL header mirrors, items do not |
| `modal_rail_is_a_plain_rail_until_it_expands` | modal rail overlay + TopStart |
| `hide_on_collapse_draws_nothing_until_expanded` | dismissible variant |
| `wide_rail_item_morphs_between_top_and_start_layouts` | morph between the two layout endpoints (64/56 height, 20+16 leading) |
| `wide_rail_item_gap_and_floor_follow_the_expansion` | item spacing 4→0 and min height 64→48 |
| `wide_rail_state_toggles_expansion` | state machine |
| `wide_rail_item_target_width_expands_when_expanded` | expanded target area full width (M3) |
| `the_rail_springs_are_the_tokens_its_sources_name` | the five motion tokens |
