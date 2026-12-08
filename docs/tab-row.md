# TabRow / Tab / ScrollableTabRow components (material3 aligned)

> Branch: `tab-row` (based on v2; not yet merged back into v2)
> Reference: androidx-main `TabRow.kt` + `Tab.kt` (Primary/Secondary/Scrollable variants)
> M3 spec: https://m3.material.io/components/tabs/specs
> Source: `winia/src/components/tab_row.rs`; example: `examples/tab_row_demo.rs`
> (includes RTL/LTR toggling, Primary/Secondary switching, and a LeadingIconTab demo)

## 1. Variant overview

| Variant | Counterpart | Layout | Indicator |
|---|---|---|---|
| `TabRow` (default) | M3 PrimaryTabRow | fixed equal split (fillMaxWidth/tabCount) | Primary: follows the content width, 3dp corner radius |
| `TabRow::secondary()` | M3 SecondaryTabRow | fixed equal split | Secondary: full-tab-width square indicator |
| `ScrollableTabRow` | M3 Primary/SecondaryScrollableTabRow | natural content width (≥90dp) + 2×52dp edges | same as above (selected scrolls to center) |

M3 guidance: use the fixed equal split with few tabs; use the scrollable variant with many or overly wide tabs.

## 2. API

```rust
// Fixed TabRow (Primary by default, equal split, 48dp tall)
TabRow::new(selected_index, |ctx| { /* Tab ×N */ })
    .secondary()                          // Secondary style (full-tab-width square indicator)
    .container_color(c)                   // defaults to Surface
    .content_color(c)                     // defaults to Primary / OnSurface
    .divider_color(c)                     // defaults to OutlineVariant, 1dp bottom divider
    .indicator_color(c)                   // defaults to Primary
    .indicator_shape(shape)               // Primary defaults to RoundedRect(3)
    .modifier(m)
    .build(ctx);

// Custom indicator (Compose's indicator slot): the closure runs at measure time, and scope carries this frame's measured tab positions.
// Once it is supplied, the row's own animated indicator bar is no longer drawn.
TabRow::new(selected_index, |ctx| { /* Tab ×N */ })
    .indicator(|ctx, scope| {
        let pos = scope.selected_position().unwrap();
        // Draw in the row's coordinate system: pos.left / pos.width / pos.content_width are measured values
        MyIndicator::new(pos.content_width).offset(pos.left + (pos.width - pos.content_width) / 2.0, 0.0)
            .build(ctx);
    })
    .build(ctx);

// Scrollable TabRow (scrolls horizontally beyond the viewport, selected tab auto-centers)
ScrollableTabRow::new(selected_index, |ctx| { /* Tab ×N */ })
    .scroll_state(scroll_state)           // created internally with remember when omitted
    .edge_padding(52.0)                   // start edge (default 52dp)
    .min_tab_width(90.0)                  // minimum tab width (default 90dp)
    .secondary()
    .build(ctx);

// Tab (vertical by default: icon on top / text below)
Tab::new(selected, || on_click())
    .text(|ctx| Text::new("Tab A").build(ctx))
    .icon(|ctx| Icon::new(...).size(24.0).build(ctx))
    .content(|ctx| { /* custom content — replaces the text/icon slots */ })
    .leading_icon()                       // LeadingIconTab: icon left + 8dp + text right
    .enabled(true)
    .selected_content_color(c)
    .unselected_content_color(c)
    .interaction_source(src)              // inject an external interaction source (must be created with remember)
    .modifier(m)
    .build(ctx);
```

- **Fixed TabRow child order convention**: `[tab0, ..., tabN-1, divider, indicator]` — the last two
  slots are appended by the component itself (the layout policy identifies them by `children[n-2]/[n-1]`).
- **The same for ScrollableTabRow**: tabs are laid out at their natural content width, `layout_width = 2×edgePadding + ΣtabW`.
- Tab clicks go through `clickable_with_source` + a whole-node ripple (bounded; the ripple color = the selected content color).
- The indicator is **centered in its slot** (offset = tab_left + (tabWidth − indicatorWidth)/2),
  not flush to the edge (aligned with the M3 spec).

## 3. Indicator animation (two-stage dependency — the core mechanism)

- At build time, two `State<f32>`s are created (offset/width, `remember(|| 0.0)`) plus an `initialized` flag
  (Arc\<AtomicBool\>).
- **At measure time** (`TabRowLayoutPolicy::measure` / `ScrollableTabRowLayoutPolicy::measure`):
  1. **First of all** `offset_state.get()` / `width_state.get()` register the layout_dep (must be first —
     after recursively measuring the children, ACTIVE_SLOT_KEY gets overwritten and the dependency would land on the divider/indicator leaf).
  2. Compute the target (the selected slot's physical left + the centering offset, and the width).
  3. If `initialized` is not set → `set_silent` jumps straight into place (no animation on the first frame);
     if set → `push_animatable(state, target, spec)` (globally pub, callable during layout).
  4. `peek()` reads the current animated value for placement (zero registration overhead).
- Animation frame → only the TabRow node is re-measured (no recomposition) → the indicator position updates. The spec =
  `spring(damping_ratio=0.9, stiffness=700)` — M3's `DefaultSpatial` token, which `TabRow.kt:406`
  passes to the indicator (`SpringSpec::spatial_default()`).

### Tab color transition (aligned with TabTransition)

- `animate_color_as_state(selected ? sel : unsel, <per-direction spring>)` → `State<Color>`, following
  Compose's `TabTransition` (`material3/Tab.kt:270-291`): `DefaultEffects` when the tab is ARRIVING at
  the selected colour, `FastEffects` when it is leaving — `SpringSpec::effects_default()` /
  `effects_fast()`, i.e. spring(1.0, 1600) and spring(1.0, 3800).
  The text/icon slots carry `graphics_layer(color_filter: ColorFilter::Tint { SrcIn })`, so the
  renderer peeks the animated colour with no recomposition and one layer does the tinting (no second
  text copy to cross-fade). The layout dependency is registered by the `color_anim.get()` at the top of
  `TabLayoutPolicy::measure`, so an animation frame re-measures the Tab and repaints it.

## 4. RTL — four layers of mirroring (all required)

| Layer | Location | Mechanism |
|---|---|---|
| Layout mirroring | `ScrollableTabRowLayoutPolicy::measure` | tabs are laid out right-to-left (tab0 rightmost, against the content end); measure all widths first, then place (RTL needs the total width) |
| Render offset mirroring | `ModifierElement::HorizontalScroll.reverse` + render.rs | offset 0 = the content end; `off = content_w − viewport_w − offset` |
| Gesture/animation delta mirroring | app.rs `apply_scroll_delta` + fling | `new = current + dx` (when reversed), `fling_vx = −child_velocity.x` |
| hit_test coordinate mirroring | `scroll_offset_for_node` | when reversed, returns `content_w − viewport_w − offset` (otherwise clicks hit the wrong place) |

- Centered-scroll target mirroring: `offset_rtl = available − centered` (flipped around available),
  clamped to [0, available].
- **LeadingIconTab also needs internal mirroring** (`TabLayoutPolicy.direction`): in RTL the icon moves right
  and the text moves left (the physical equivalent of Compose Row automatically mirroring the child order).
- Fixed TabRow RTL: `x = row_width − (i+1)×tab_width` (TabRowLayoutPolicy).

### Root cause of the first frame not centering (a framework-level lesson)

- `measure_node` writes `fling_limit` back only **after** `policy.measure` (node.rs:1535-1551);
  on the first frame the policy reads fling_limit as 0 → the target is always 0, no scrolling happens, and `last_selected` is already consumed.
- Fix: the policy adds `layout_seen: State<bool>` — on the first frame it only does `set(true)` (notify → re-measure next frame)
  without consuming `last_selected`; on the second frame, once fling_limit is ready, it triggers the centered scroll (`animate_scroll_to`).
- **Re-centering on direction switch**: build records `last_dir` (0/1); when the direction changes it resets
  `last_selected=-1` → the next frame re-centers.

## 5. Tab internal layout (TabLayoutPolicy)

| Mode | Layout | spec height |
|---|---|---|
| text-only / icon-only | horizontally + vertically centered | 48 (SmallTabHeight) |
| text + icon (vertical) | icon on top + 20dp + text below, centered | 72 (LargeTabHeight) |
| leading (`.leading_icon()`) | icon on the left + 8dp + text on the right, the whole group centered | 48 |

- Content is measured with **loose constraints** (tight from TabRow would blow up: 72+72+20=164); then clamped back to incoming.
- The leading natural width = icon + 8 + text summed; the text slot **gets no** 16dp horizontal padding
  (otherwise the icon-text gap would be stretched to 8+16).
- The ripple leaf is placed last and always full-size (fill_max_size covering the whole tab slot).

## 6. Token table

| Token | Value | winia constant |
|---|---|---|
| ContainerHeight / SmallTabHeight | 48 | `SMALL_TAB_HEIGHT` (`TAB_ROW_HEIGHT`) |
| LargeTabHeight | 72 | `LARGE_TAB_HEIGHT` |
| ActiveIndicatorHeight | 3 | `ACTIVE_INDICATOR_HEIGHT` |
| HorizontalTextPadding | 16 | `HORIZONTAL_TEXT_PADDING` |
| Minimum indicator width | 24 | `MIN_INDICATOR_WIDTH` |
| IconDistanceFromBaseline approximation | 20 | `ICON_TEXT_SPACING` |
| TextDistanceFromLeadingIcon | 8 | `LEADING_ICON_TEXT_SPACING` |
| ScrollableTabRowMinTabWidth | 90 | `SCROLLABLE_TAB_ROW_MIN_TAB_WIDTH` |
| ScrollableTabRowEdgeStartPadding | 52 | `SCROLLABLE_TAB_ROW_EDGE_START_PADDING` |
| ActiveIndicatorColor / LabelTextColor | Primary / TitleSmall | `TabRowDefaults::*` |
| InactiveLabelTextColor | OnSurfaceVariant | `TabRowDefaults::unselected_content_color` |
| DividerColor | OutlineVariant, 1dp | `TabRowDefaults::divider_color` |
| Indicator animation | spring(0.6, 700) | `indicator_spring()` |

## 7. Known gaps (compared with Compose)

- **The content width now comes from the framework's intrinsic protocol (the old measurement
  approximation is gone).** The fixed row's `tabRowHeight` is the tallest tab's `maxIntrinsicHeight` at
  `tabWidth`, and the indicator's content width is `min(maxIntrinsicWidth(tabRowHeight), tabWidth) - 32dp`
  floored at 24dp; the scrollable row asks `maxIntrinsicHeight(Constraints.Infinity)` and
  `maxIntrinsicWidth(Constraints.Infinity)` and does **not** clamp by `tabWidth` (material3's own comment:
  size based on incoming content, not on the forced minimum width). Sources: `TabRow.kt:450-459` and
  `:582-603`. The old pass measured each tab at a loose constraint and subtracted 32dp, which reports the
  SLOT width whenever a tab prices itself (a `weight(1f)` label, a `required_width` slot); two tests pin
  the difference (the old path measured 88 / 168 against 24 / 88 now). The protocol itself is documented in
  `docs/intrinsic-size.md` §8. The scrollable row already queried unbounded axes, so that half is a
  behaviour-preserving rewrite — the difference lives in the fixed row's bounded main axis.

- **The TabIndicatorScope custom indicator API is implemented** (branch `exp/tab-indicator`, both variants):
  the closures of `TabRow::indicator(|ctx, scope| ...)` and `ScrollableTabRow::indicator(...)` run at **measure time**,
  and `scope` provides `tab_positions()` / `selected_index()` / `selected_position()`, the same semantics as Compose's indicator
  slot (Compose uses SubcomposeLayout, winia uses `layout::subcompose`); when a custom indicator is supplied, the row's own
  indicator bar is no longer drawn, matching Compose's `indicator` parameter.
  The scrollable version's positions are in the **scrolled-content coordinate system**, so an indicator drawn by the caller scrolls with the tabs (same as Compose).
  Four framework-level problems that only surfaced once this landed, all fixed (see `docs/lookahead-probe-handover.md`):
  (1) adoption overwrites the parent node's size with the "content size", so overlay-type slots must use `subcompose_overlay()`;
  (2) adoption happens after measuring, so nobody applies the root node's own `Modifier.offset` — it is now applied at the adoption site, and must be applied before recording geometry
  (otherwise it lives for one frame only; the next frame's geometry replay puts it back at the origin);
  (3) the adopted subtree mixes into the `children` the policy sees, making `tab_count` one too many (a three-tab row splits four ways);
  (4) on the custom-slot path, the row's own indicator animation is re-pushed every frame and never converges, spinning the window at 60fps — the early return must be placed before that bookkeeping.
  Also: `DrawScope` primitives use **canvas coordinates** (`rect()` is the node's rectangle in that space), so drawing at `(0,0)` draws at the window origin.
- No TabBaselineLayout precise baseline math (vertical text+icon is centered, with no first/lastBaseline correction).
- **The `ScrollableTabRow` startup burst — and a correction to what this section first claimed
  (measured 2026-09-28).** Any mode that builds a `ScrollableTabRow` (`scroll`, `both`, and `plain`,
  which keeps both rows' own indicators) renders a burst of frames at startup and then goes idle;
  `fixed` (the fixed row with a caller-supplied indicator) renders **ONE** frame. The burst's frame COUNT
  is a property of the panel, not of the row: frames are paced at the display's refresh rate, so this
  machine's 300 Hz panel gives ~150 frames over ~0.5 s, while a 60 Hz panel would give ~1/5 of that for
  the same 0.6 s animation. This was first written up here as "never goes idle", and that was a
  MEASUREMENT ERROR: the counts came from fixed-length runs without timestamps, and stamping the `[fps]`
  line with wall time shows the whole burst inside ~0.6 s — the last line of a **22-second** run reads
  `render#140 compose#140 pending=1 t=0.54s`, and the count is the same in an 8 s and a 22 s run
  (`render#154 …` and the same shape on the tree before this round's invalidation fixes).
  Nothing renders forever. What the row actually costs is a ~0.6 s start-up animation: the spring that
  centres the selected tab (`tab_row.rs:1412 scroll_selected_into_view` →
  `modifier.rs:2821 ScrollState::animate_scroll_to` → `animation::push_animatable_with_done`, one f32
  state, pushed once), and 0.6 s is what its own physics gives — damping 0.6 / stiffness 700 from 123 px
  takes `ln(123 / 0.01) / (0.6 · sqrt(700)) ≈ 0.59 s` to come within the 0.01 px threshold. Two things
  did come out of the burst:
  - It is paced by the DISPLAY, not by a fixed 60 Hz: ~154 frames in 0.51 s is this machine's 300 Hz
    panel (and that is where the "~260 fps" in an earlier version of this note came from — a number that
    was WRONG to call un-throttled). `app.rs` reads `refresh_rate_millihertz` at window creation and
    derives the frame interval every pacing decision uses; on this monitor it prints
    `[refresh] create: monitor=300000mHz interval=3.333333ms` (the line was added because the value was
    never observable, and every "how many frames did this animation cost" number depends on it). On a
    60 Hz panel the same 0.6 s burst is ~36 frames, not ~154.
  - The spring's **rest test compares incomparable units, and it stays that way on purpose.** The
    displacement is in the threshold's unit, the velocity in that unit per SECOND, and both
    `animation::spring_at_rest`'s halves test against the same 0.01. It looks like a bug — and the
    probe sample that made this look like a permanent state is exactly the shape that suggests one
    (`disp=-0.0057`, under the threshold, with `vel=-0.2115`, 20x over it) — but the second half is what
    makes the animation end at a TURNING POINT of the oscillation, the first moment the amplitude has
    decayed under the threshold. That is what lets a bouncy spring overshoot before it settles, and it
    was verified the hard way: scaling the velocity into frames (`velocity * FRAME < threshold`) cut the
    bounce, and `components::shared_transition`'s `tier0_bouncy_spring_overshoot_renders_then_settles`
    (damping 0.6, threshold 0.1 on a 0..1 progress) went from overshooting past 1.0 to settling at
    0.886 — a flight ending 11 % short of its target. Reverted, and now pinned by
    `animation::tests::a_spring_crossing_its_target_is_not_at_rest` plus that same transition test, so
    the next person to read the unit mismatch finds out why it is there. Compose behaves the same way by
    a different route: a spring there runs for `estimateAnimationDurationMillis` — the time to come
    within one `visibilityThreshold` of the target — and then reports the exact target
    (`FloatSpringSpec::getDurationNanos`, androidx `animation-core`). The one thing added for it is
    `animation::tests::a_spring_finishes_without_waiting_for_the_extreme_parameter_protection`, which
    pins that a spring ends on its own criterion (≈0.59 s for this one) rather than at the 5 s
    extreme-parameter protection.
- No separate icon-only API (icon-only just uses `.icon()`, the same 48dp as text-only).
- No animated transition between the fixed/scrollable variants (Compose has none either — it is an explicit user choice).
- windowInsets does not apply (no system bar overlay on desktop).

## 8. Tests (`components::tab_row::tests`, 26 of them; plus 1 UI fixture test)

| Test | Coverage |
|---|---|
| `a_custom_indicator_is_composed_with_the_measured_positions` | custom indicator slot: runs at measure time, gets all positions, aligns the selected item to the measured values |
| `a_custom_indicator_replaces_the_default_bar` / `a_scrollable_row_composes_a_custom_indicator_with_its_positions` | the slot replaces the default bar (the default bar zeroes out); the scrollable version's positions match the tabs |
| `ui_test::a_caller_supplied_tab_indicator_is_composed_at_measure_time` (UI fixture, real window) | the slot composes real components in a real `#[composable]` frame, the geometry is real, and switching selection moves it by ≈ two tab widths — only this path can catch the first three framework-level defects |
| `tab_row_tabs_equal_width` / `tab_row_primary_indicator_position` / `tab_row_secondary_indicator_width` | fixed equal split + indicator geometry |
| `a_tab_row_prices_a_weighted_label_through_the_intrinsics` | a weighted label is priced by its own width (the old measurement pass reported the 88-wide slot; now 24) |
| `a_tab_row_clamps_a_wide_tabs_content_width_into_its_slot` | `min(maxIntrinsicWidth, tabWidth)` clamp (an oversized tab yields 88, not 168) |
| `tab_row_rtl_mirror` / `tab_row_rtl_indicator_mirrors` | fixed RTL mirroring |
| `tab_row_0_tabs_does_not_panic` / `tab_row_selected_out_of_range_falls_back_to_origin` | boundary cases |
| `tab_row_indicator_animates_on_selected_change` | indicator animation advancing + converging |
| `tab_content_version_ripple_covers_full_tab` | full-size ripple on custom content |
| `tab_leading_icon_lays_out_horizontally` / `tab_leading_icon_rtl_mirrors_icon_to_right` | LeadingIconTab layout + RTL mirroring |
| `tab_accepts_injected_interaction_source` | interaction source injection |
| `scrollable_tab_row_lays_out_natural_widths_with_padding` | natural widths + edge padding |
| `scrollable_tab_row_indicator_centered_on_selected` | indicator centered |
| `scrollable_tab_row_scrolls_selected_into_view` / `scrollable_tab_row_centers_initial_selection` | selected-centered scrolling + the first-frame delay regression |
| `scrollable_tab_row_rtl_mirrors_tab_positions` / `scrollable_tab_row_rtl_indicator_centered_on_selected` / `scrollable_tab_row_rtl_scrolls_selected_into_view` | RTL layout/indicator/centered scrolling |

Also: `layout::node::tests::test_scroll_offset_rtl_reverse_mirrors` — the hit_test coordinate
conversion mirroring regression.
