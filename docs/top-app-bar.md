# TopAppBar

Winia's `TopAppBar` references AndroidX Material 3:

- [`AppBar.kt`](https://raw.githubusercontent.com/androidx/androidx/androidx-main/compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/AppBar.kt)
- [`AppBarSmallTokens.kt`](https://raw.githubusercontent.com/androidx/androidx/androidx-main/compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/tokens/AppBarSmallTokens.kt)
- [`AppBarMediumTokens.kt`](https://raw.githubusercontent.com/androidx/androidx/androidx-main/compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/tokens/AppBarMediumTokens.kt)
- [`AppBarLargeTokens.kt`](https://raw.githubusercontent.com/androidx/androidx/androidx-main/compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/tokens/AppBarLargeTokens.kt)
- [`arrow_back` SVG](https://github.com/google/material-design-icons/blob/master/src/navigation/arrow_back/materialicons/24px.svg)
- [`more_vert` SVG](https://github.com/google/material-design-icons/blob/master/src/navigation/more_vert/materialicons/24px.svg)

## Variants

```rust
TopAppBar::new(title)            // Standard, 64dp
TopAppBar::center_aligned(title) // CenterAligned, 64dp
TopAppBar::medium(title)         // expanded 112dp, collapsed 64dp
TopAppBar::large(title)          // expanded 152dp, collapsed 64dp
```

All variants support:

```rust
TopAppBar::large(|ctx| Text::new("Settings").build(ctx))
    .navigation_icon(|ctx| Icon::svg_path("M20 12H4").build(ctx))
    .subtitle(|ctx| Text::new("Account preferences").build(ctx))
    .actions(|ctx| Icon::svg_path("M12 5v14M5 12h14").build(ctx))
    .build(ctx);
```

Title typography:

- Standard / CenterAligned: `title_large`
- Medium expanded: `headline_small`
- Large expanded: `headline_medium`
- Medium/Large collapsed: `title_large`
- subtitle: `body_medium`
- MediumFlexible expanded: `headline_medium`, subtitle `label_large`
- LargeFlexible expanded: `display_small`, subtitle `title_medium`

### The two flexible variants

`MediumFlexibleTopAppBar` / `LargeFlexibleTopAppBar` (`material3/AppBar.kt:614`, `:808`) round out
the set — winia had only the four un-suffixed ones. They are two-row bars like Medium/Large, and
they take `TopAppBar::medium_flexible(title)` / `TopAppBar::large_flexible(title)`.

Their expanded height is NOT a single constant: each carries two and picks on the subtitle.

| variant | without subtitle | with subtitle |
|---|---|---|
| `MediumFlexible` | 112 (`AppBarMediumFlexibleTokens.ContainerHeight`) | 136 (its `LargeContainerHeight`) |
| `LargeFlexible` | 120 (`AppBarLargeFlexibleTokens.ContainerHeight`) | 152 (its `LargeContainerHeight`) |

`pub fn top_app_bar_expanded_height(variant, subtitle_present)` is that rule, and it is public
because a caller building a `TopAppBarScrollBehavior` has to hand it the same number the layout
will use — `TopAppBarScrollBehavior::new(scroll, top_app_bar_expanded_height(variant, true))`.
Passing `TOP_APP_BAR_LARGE_HEIGHT` for a flexible bar with a subtitle trips the behavior's own
debug assert rather than producing a wrong height.

The title and subtitle styles are their own too, and they are NOT the ones the same-size
un-suffixed variant uses: a `MediumFlexible` bar titles at `HeadlineMedium` where `Medium` uses
`HeadlineSmall`, and `LargeFlexible` uses `DisplaySmall` where `Large` uses `HeadlineMedium`.
The bottom inset follows the size tier: 24 for the medium pair, 28 for the large pair.

The layout aligns with AndroidX's two base structures:

- Standard / CenterAligned use a dedicated single-row three-slot policy: navigation, title, actions.
- Medium / Large use a fixed 64dp collapsed row plus a separate expanded row; the collapsed row handles navigation, the collapsed title, and actions, while the expanded row only handles the expanded title and subtitle.

Navigation uses a 48dp touch slot and the actions group also has a 48dp minimum height; both ends keep a 4dp horizontal inset. The measured title width subtracts the 12dp title inset plus the navigation and actions widths, and defaults to single-line ellipsis so a long title neither grows taller nor covers an action.

The CenterAligned title is first positioned at the geometric center of the full app bar, then constrained to the safe area of the two side slots; unequal navigation/actions therefore do not turn the title into "centered in the remaining space". Under RTL, the start/end slots and the title placement are both mirrored by the dedicated layout policy.

Medium/Large use a single title slot: it moves continuously from the expanded row's bottom anchor to the vertical center of the collapsed 64dp row. When expanded, the subtitle sits below the title; it is a separate expanded-only layer, fading out by the collapse fraction and clipped by the root bounds, so once fully collapsed it neither participates in the title's layout nor pushes the title off the navigation/actions centerline. Medium uses a 24dp bottom inset and Large a 28dp bottom inset.

## Collapse behavior

A TopAppBar can bind a caller-owned `ScrollState`:

```rust
let scroll = ctx.remember(|| ScrollState::new()).get();
let behavior = TopAppBarScrollBehavior::new(scroll.clone(), TOP_APP_BAR_LARGE_HEIGHT);

TopAppBar::large(|ctx| Text::new("Title").build(ctx))
    .scroll_behavior(behavior)
    .build(ctx);

Column::new()
    .modifier(Modifier::new().vertical_scroll(scroll))
    .build(ctx, content);
```

The collapse fraction is:

```text
(scroll.offset / (expanded_height - 64dp)).clamp(0, 1)
```

The Standard / CenterAligned scrolled container color is driven by the nested-scroll `content_offset`/legacy offset; Medium/Large still interpolate by `collapsed_fraction`. The new state-based path consumes the collapse range through the connection, copies no scroll state, and does not change LazyColumn's measurement strategy.

## Scrolled container color

`TopAppBarColors` also distinguishes the normal and scrolled container colors:

```text
container           = surface
scrolled_container  = surface_container
```

When the original five-argument `TopAppBarColors::new(...)` is kept, `scrolled_container` defaults to `container` to stay visually compatible with existing custom-color call sites; to override it use:

```rust
let colors = TopAppBarColors::new(container, title, subtitle, navigation, actions)
    .scrolled_container(scrolled_container);
```

- Standard / CenterAligned: when the nested-scroll `content_offset != 0` (`ScrollState.offset != 0` on the legacy path), the target color transitions over time from `container` to `scrolled_container`; the height stays 64dp.
- Medium / Large: the container color interpolates continuously with an approximation of the collapse fraction's FastOutLinearIn, so it changes in sync with the collapse position.
- Returning to `offset == 0` restores the normal container color.

`TopAppBarState.overlapped_fraction()` provides the content-overlap fraction to the state layer; Standard/CenterAligned switch the scrolled container color on the non-zero state of the content offset, and Medium/Large interpolate by the collapse fraction. `ExitUntilCollapsed` can take over the remaining velocity through a post-fling to expand the app bar when a child fling hits the boundary.

## Nested scroll behavior

For pages that need the full pre/post consumption, use `TopAppBarState` and the behavior factory, attaching the connection to the content scroll node. The legacy `TopAppBarScrollBehavior::new(scroll, height)` is retained as the shared-offset compatibility path.

```rust
let state = TopAppBarState::new(TOP_APP_BAR_LARGE_HEIGHT);
let behavior = TopAppBarScrollBehavior::exit_until_collapsed(state, TOP_APP_BAR_LARGE_HEIGHT);
let connection = behavior.nested_scroll_connection().unwrap();

Column::new()
    .modifier(Modifier::new().vertical_scroll(scroll).nested_scroll(connection))
    .build(ctx, content);
```

## BottomAppBar (not implemented)

Material 3's `BottomAppBar` — the other half of the `AppBar.kt` family — can embed a Floating
Action Button in the bar and colours it with `BottomAppBarDefaults.bottomAppBarFabColor`
(`AppBar.kt:2155-2156`, the `FabSecondaryContainerTokens.ContainerColor` = SecondaryContainer
token). winia does not have the component yet; `FloatingActionButtonDefaults::bottom_app_bar_elevation()`
(the all-zero shadow set) is already in place for that use. Deferred.

## Testing

```bash
cargo test -p winia --lib top_app_bar
cargo test -p winia --test visual_matrix
cargo test -p winia --features debug-server --test ui_test top_app_bar_
```
