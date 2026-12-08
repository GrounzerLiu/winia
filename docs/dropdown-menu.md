# DropdownMenu (aligned with Compose material3)

`DropdownMenu` / `DropdownMenuItem` from `winia/src/overlay.rs`, plus the alignment progress and deviations recorded in this document.

## 0. Running

```bash
cargo run -p winia --example dropdown_menu_demo --features debug-server
```

The demo shows, in order: ① material defaults (single panel + disabled item) ② a 30-item long menu (capped / edge-snapped / scrollable) ③ style parameters (`offset` / `shape` / `shadow_elevation` / item `colors` / `content_padding`) ④ icon slots (leading icon + trailing shortcut hint) ⑤ a trigger near the window bottom (the menu **flips upward** — the second candidate of the M3 sequence).

## 1. Current API

```rust
let expanded = ctx.remember(|| false);
Button::new().on_click(move || expanded.set(true)).build(ctx, |ctx| Text::new("打开").build(ctx));

DropdownMenu::new(expanded.clone())
    .on_dismiss_request(move || expanded.set(false))
    .modifier(Modifier::new().test_tag("dm-container"))   // M3 modifier (applies to the menu container/Surface)
    .offset(0.0, 0.0)            // M3 offset: DpOffset (default (0,0))
    .shape(Shape::RoundedRect { corner_radius: 4.0 })     // default is M3 CornerExtraSmall
    .container_color(colors.surface_container)            // default is M3 surfaceContainer
    .shadow_elevation(3.0)                                // default is M3 Level2
    .border(SurfaceBorder::new(1.0, color))               // no border by default
    .build(ctx,
        |ctx| { /* anchor: the menu is positioned below this content */ },
        |ctx| { DropdownMenuItem::new("新建文件").on_click(…).build(ctx); });

DropdownMenuItem::new("删除")
    .modifier(Modifier::new().test_tag("dm-item-delete"))  // the caller's modifier, appended outside the internal style
    .enabled(false)
    .colors(MenuItemColors::defaults())                    // M3 MenuItemColors (defaults follow the theme roles)
    .content_padding(12.0, 0.0)                            // M3 contentPadding (default horizontal 12, vertical 0)
    .leading_icon(|ctx| { Icon::svg_path(…).build(ctx); }) // M3 leadingIcon (24dp box)
    .trailing_icon(|ctx| { Text::new("Ctrl+C").build(ctx); }) // M3 trailingIcon
    .on_click(…)
    .build(ctx);
```

The text-field dropdown (`ExposedDropdownMenuBox`, the M3 component of the same name):

```rust
let expanded = ctx.remember(|| false);
let value = ctx.remember(|| TextFieldValue::new(""));
ExposedDropdownMenuBox::new(expanded.clone())
    .on_expanded_change({
        let expanded = expanded.clone();
        move |open| expanded.set(open)
    })
    .anchor_type(ExposedDropdownMenuAnchorType::PrimaryNotEditable) // read-only field: clicking toggles
    .match_anchor_width(true)                                       // menu width = the input field's width (M3 default)
    .build(ctx,
        |ctx| {  // anchor: the input field (clicking it toggles the expanded state)
            let value = value.clone();
            let arrow = expanded.clone();
            TextField::new(value).outlined().read_only(true)
                .trailing_icon(move |ctx| {
                    ExposedDropdownMenuDefaults::trailing_icon(ctx, arrow.clone(), Modifier::new())
                })
                .build(ctx);
        },
        |ctx| {  // item: use 16dp horizontal padding (M3 ExposedDropdownMenuItemHorizontalPadding)
            let field = value.clone();
            let closer = expanded.clone();
            DropdownMenuItem::new("选项 A")
                .content_padding(ExposedDropdownMenuDefaults::ITEM_HORIZONTAL_PADDING, 0.0)
                .on_click(move || {
                    // The caller's half of an exposed dropdown — material3's samples write the field's
                    // value here too, because the box does not own it: the field shows what was picked.
                    field.set(TextFieldValue::new("选项 A"));
                    closer.set(false);
                })
                .build(ctx);
        });
```

Note two **caller responsibilities** (M3 is the same): after an item is picked, write the label back into the field's value (`TextFieldValue::new` puts the cursor at the end and clears the IME composing region); `trailing_icon` takes a `State<bool>` rather than a bool (why: see §4.8).

It goes through the top-level overlay mechanism (an independent Composer): `anchor_slot` positioning, no enter/exit animation (same as Compose's default), `modal: false`, `dismiss_on_outside: true`, and each composition records `active` for sync-based removal (the same contract as Popup/Dialog, see `docs/key-system-design.md`).

## 2. Fixed: menu items collapsed into the last one (found this round)

**Symptom**: a menu with 3 items had only the last one in the tree (reproduced in both `overlay_demo` and the UI fixture).

**Root cause** (at the composition layer, not overlay-specific): winia's composition root is a **single node** — among top-level siblings only the last one becomes the root (`core/materialize.rs`: "wrap in a container, or keep emitting siblings, which is its own round"). If menu items are composed as top-level siblings, the first two are dropped. Measured with a bare Composer: 3 items → `arena_len=6`, while `layout_root_idx()` is the last item (size 9×12); three plain `Column`s as a control behave the same.

**This is exactly why Compose types `DropdownMenu`'s content as `@Composable ColumnScope.() -> Unit`**: the content is meant to live in the menu's own Column.

**Fix**: `DropdownMenu::build` wraps the content in a `Column` (`overlay.rs`: `content: Box::new(move |ctx| Column::new().build(ctx, |ctx| menu(ctx)))`).

**Evidence**: before the fix the fixture tree had `新建文件` 0 times / `重命名` 0 times / `删除` 1 time; after the fix each appears once.

## 2b. Fixed: item content was not vertically centered (and exposed a flex layout bug)

**Symptom** (the user pointed it out from the demo screenshot: "the padding above and below is asymmetric"): the container's own 8dp vertical padding is correct, but **the item's text hugs the top of the item** — the item is 48 tall and the text 20, leaving 28 empty below and 0 above, so the block looks bottom-heavy. Measured tree: the text node at `pos:[12,0]`.

**The M3 original**: `DropdownMenuItemContent`'s outermost element is `Row(..., verticalAlignment = Alignment.CenterVertically)` — item content is vertically centered.

**Direct fix**: give the item container `Arrangement::Center` (winia's equivalent).

**But that change exposed a framework-level bug** (`layout/flex.rs`): the main-axis free-space check was written as `A::main_max(constraints).is_finite()`, while winia's "unbounded" sentinel is `f32::MAX`, **for which `is_finite()` is true** → free space = `f32::MAX` → `Arrangement::Center` put the child at `170141173319264429905852091742258462720` (measured), i.e. 1.7e38.

**Fix**: resolve the container's final main-axis size first and derive the remaining space from it — that lets a container carrying a minimum (a 48 dp item with a 20 px label) really have space to distribute, and keeps the sentinel out of the arithmetic.

Later, the spreading arrangements were aligned with Compose too, so the second half of this note no longer holds: `SpaceBetween`/`SpaceAround`/`SpaceEvenly` do **not** keep using the finite maximum. A container with no explicit size takes its content size, exactly as `RowColumnMeasurePolicy.kt:252` resolves it, and a caller that wants the spreading says so with `fill_max_width` (see `layout/flex.rs`'s `measured_main`).

**Evidence**: after the fix the text sits at `pos:[12,14]` = (48−20)/2 ✓; the test asserts `top == bottom`, measured `item=(16,162,48) label=(28,176,20) top=14 bottom=14`.

## 3. Tests (`fixture_dropdown_menu` + `ui_test.rs`)

| Test | Behavior pinned |
|---|---|
| `dropdown_menu_opens_and_an_item_pick_closes_it` | after opening, the overlay entries appear with each item's text; clicking an item fires the `dm-picked` callback and closes the menu (`dm-open: no`), and the popup entries are removed (not left behind still eating clicks) |
| `dropdown_menu_a_disabled_item_neither_fires_nor_dismisses` | an `enabled(false)` item neither fires the callback nor dismisses the menu (matching Compose: the item is not clickable at all) |
| `dropdown_menu_dismisses_on_an_outside_click` | clicking outside the menu → closes via `on_dismiss_request`, with no item selected |
| `dropdown_menu_geometry_matches_the_material3_metrics` | item width ∈ [112, 280] (a 4-character label alone proves the minWidth clamp works), item height ≥ 48, container height = 3 items + 8dp top and bottom |
| `dropdown_menu_paints_its_surface` | the container **really paints**: the pixel 8dp inside the menu differs from the page background (the tree shows no color, so the frame is read) |
| `dropdown_menu_a_long_menu_fits_the_window_and_scrolls_to_its_end` | a 20-item menu: the container fits entirely inside the window (`cy+ch ≤ window_height`), the wheel pushes the offset near its cap, and the last item renders inside the container |
| `dropdown_menu_animates_in_from_its_anchor` | enter/exit animation: two probes in the same frame (pivot-side top edge vs the far corner) require a transition frame that is "neither the page nor the settled panel" |
| `dropdown_menu_item_ripples_while_pressed` | the pixels at a held menu item change (measured 242,236,244 → 221,216,223); removing the ripple turns the test red |
| `dropdown_menu_takes_the_keyboard_while_open` | while open, Tab lands on menu items (not the main-tree buttons), and page elements no longer hold focus |
| `dropdown_menu_a_focused_item_activates_on_enter` | after Tab focuses the first item, Enter: the callback fires and the menu closes |
| `dropdown_menu_esc_dismisses_it` | Esc closes via `on_dismiss_request`, with no item selected |
| `dropdown_menu_returns_focus_to_its_trigger_on_close` | after Esc closes it, focus returns to the trigger `dm-toggle` |
| `dropdown_menu_item_icon_geometry_matches_material3` | the leading icon's 24dp box is inset 12dp in the item, the label 12dp after it (measured 16→28→64); the trailing icon ends at the item's right content edge (measured x=92 with item width 112); **all items are equally wide and equal to the menu width** (measured 112/112/112), and the menu is < 280 (takes the widest item's natural width rather than the cap) |
| `dropdown_menu_highlights_the_focused_item` | after focus the item darkens by 25 units (state layer), and stops at "fully faded in" instead of on the first oscillation |
| `a_menu_item_carries_a_ripple_and_no_focus_ring` (lib unit test) | the item's node carries `Clickable`, `Ripple`, and `NoFocusRing` together — the ring is a band ~1px outside the boundary (measured physical x=23 is `(197,193,199)`, inside is `(217,211,219)`); logical-coordinate probes cannot hit it reliably, hence the structural assertion |
| `exposed_dropdown_menu_matches_its_anchor_width` | a 200dp field: item width = field width (measured `(16,367,200,48)` vs `(16,303,200,56)`), the menu hangs below the field, the label is 16dp from the item's left |
| `exposed_dropdown_dismisses_and_reports_it` | an outside click dismisses and writes back `onExpandedChange`, and the popup entries then disappear (waiting out the exit animation) |
| `exposed_dropdown_primary_editable_anchor_does_not_toggle` | clicking the `PrimaryEditable` anchor does not open the menu |
| `exposed_dropdown_trailing_icon_is_inside_the_field_and_rotates` | the trailing arrow is painted inside the field (5/25 scanned points colored) and flips when expanded (3/25 scanned points change) — before the fix these were 0/25 and 0/25 |

## 4. Differences from Compose M3 (source: local androidx sources)

Source files: `target/compose-src/commonMain/androidx/compose/material3/Menu.kt`, `androidMain/.../AndroidMenu.android.kt`, `commonMain/.../tokens/MenuTokens.kt`.

### 4.1 Already aligned before this round

| Item | M3 | winia |
|---|---|---|
| Content is a column container | content: `ColumnScope.() -> Unit` | a `Column` wrapped inside `build` (see §2) |
| Items clickable/disabled | `clickable(enabled, onClick)`, disabled items not clickable | same (no clickable attached when disabled) |
| No enter/exit animation by default | (platform popup default) | `enter_anim/exit_anim = None` |
| Dismiss on outside click | `onDismissRequest` | `dismiss_on_outside: true` + `on_dismiss_request` |

### 4.2 Phase 2 alignment (geometry and styling)

Basis: `material3/Menu.kt` (the numbers of `DropdownMenu` / `DropdownMenuItem` / `MenuDefaults`), `tokens/MenuTokens.kt`, `tokens/ListTokens.kt`.

| Item | M3 original | winia today |
|---|---|---|
| Container shape | `MenuTokens.ContainerShape` = CornerExtraSmall (4dp) | default `RoundedRect { 4.0 }`, settable via `shape(...)` |
| Container color | `surfaceContainer` | theme default `surface_container`, settable via `container_color(...)` |
| Shadow | shadow `Level2` (3dp), tonal `Level0` | default 3.0 / 0.0, settable via `shadow_elevation(...)` / `tonal_elevation(...)` |
| Border | `border: BorderStroke? = null` | none by default, settable via `border(SurfaceBorder)` |
| Container vertical padding | `DropdownMenuVerticalPadding = 8dp` | 8dp top and bottom of the Column |
| Offset | `offset: DpOffset = DpOffset(0, 0)` | default `(0, 0)`, settable via `offset(x, y)` (was hardcoded `(0, 4)`) |
| Menu modifier | `modifier` (applied to the menu container) | `modifier(...)`, appended outside the internal modifier |
| Item geometry | `sizeIn(minWidth 112dp, maxWidth 280dp, minHeight 48dp)` + `padding(horizontal 12dp, vertical 0)` | `min_width(112).max_width(280).min_height(48).padding_horizontal(12).padding_vertical(0)` |
| Item background/corner | none (painted by the container) | the original hardcoded white background + 4dp corner radius removed |
| Item text | `ProvideTextStyle(typography.labelLarge)` | `WiniaTheme::typography().label_large` (14/20/0.1/Medium, same values as M3) |
| Item content vertically centered | `Row(verticalAlignment = Alignment.CenterVertically)` | `Column::new().arrangement(Arrangement::Center)` (see §2b) |
| Item ripple | `clickable(enabled, onClick, interactionSource, indication = ripple(true))` | `clickable_with_source` + `ripple_with_shape(..., bounded = true, Shape::Rectangle)` (wired like `Button`); an `interaction_source(...)` parameter, self-held via `remember` when unset; plain rectangle because M3's item has no shape — corners are handled by the menu Surface's `clip(shape)` (`surface.rs`), and the 8dp padding keeps the first/last items off the corners anyway |
| Item colors | `MenuItemColors`: text `OnSurface`, icon `OnSurfaceVariant`, disabled = same roles @38% (`ListItemDisabled*Opacity`) | `MenuItemColors` with six same-named fields + `defaults()`; disabled uses `0.38` alpha (the same constant as the navigation components) |
| `contentPadding` | `PaddingValues(horizontal = 12dp, vertical = 0)` | `content_padding(h, v)`, default `(12, 0)` |
| Leading icon | `leadingIcon` → `Box(defaultMinSize(minWidth = ListItemLeadingIconSize /*24dp*/))`, color via `colors.leadingIconColor(enabled)` | a `leading_icon(...)` slot: a 24dp box + `WiniaTheme::with_content_color(colors.leading_icon_color(enabled))` (equivalent to M3's `CompositionLocalProvider(LocalContentColor provides …)`) |
| Trailing icon | `trailingIcon` → the same 24dp box, color via `colors.trailingIconColor(enabled)` | a `trailing_icon(...)` slot, same as above |
| Icon-text spacing | the text box gets `padding(start = 12dp if leading, end = 12dp if trailing)` | same (measured: item x=16 → icon x=28 width 24 → label x=64 = 16+12+24+12) |

Geometry is pinned by tests (tree assertions, not pixels): `dropdown_menu_geometry_matches_the_material3_metrics` — item width must land in `[112, 280]` (a 4-character label alone proves the minWidth clamp works: the content is only ~80px), item height ≥ 48, container height = 3 items + 8dp top and bottom (≥160 and <200). The old geometry (hardcoded 160×36) would fail two assertions: item height 36 and container height 108.

**Equal widths and intrinsic width (a phase-2b addition)**: M3 writes the text box as `weight(1f)` combined with the menu column's `width(IntrinsicSize.Max)` — the menu takes the **widest item's natural width**, and every item then fills it. The winia framework had **no intrinsic measurement** (`segmented_button` hand-wrote a MeasurePolicy for that), and weighted children fill the **constraints**: measured directly, weighting made the menu width jump from 112 to the 280 cap immediately ✗; worse, at the time I weighted only when a trailing icon existed, which made **items within the same menu unequal in width** (112 and 280 coexisting ✗), so **the state layer / ripple covered only part of the row** (that is exactly the user's screenshot).

Phase 2b initially patched this with a hand-written `MenuColumnPolicy` doing two measurement passes (natural width → re-measure with tight constraints). **That policy has been deleted**: the framework now has an intrinsic protocol (`IntrinsicSize` + four `MeasurePolicy` default methods + modifier-chain inversion, see `docs/intrinsic-size.md` §8), so the menu is literally M3's original — `Column(modifier.padding(vertical = 8.0).width(IntrinsicSize.Max).vertical_scroll(...))`:
1. the **natural width** comes from the column's own `width(IntrinsicSize.Max)`: each item's intrinsic width = its content clamped inside the item's own `sizeIn(112, 280)` (the item's `fillMaxWidth()` is deliberately excluded from the intrinsic width, approximating Compose's default `FillNode` behavior);
2. the column passes that width to children as a **tight constraint** (pipeline step 1.5), and the item fills it via its own `fillMaxWidth()`, so the weighted label's leftover-space distribution inside the row matches M3 exactly.

Measured (the fixture's icon menu): `lead=112 trail=112 menu=112` ✓ equal widths, menu = item width, and < 280 (the widest item's natural width) ✓; trailing icon x=92 = item right edge − 12 ✓. The demo's "Copy / Ctrl+C" style menu is now **136** wide (previously 280 ✗).

### 4.3 Phase 3 alignment: long menus (scrolling + anchor-based placement)

M3's mechanism is three things (`Menu.kt`'s `DropdownMenuContent` + `internal/MenuPosition.kt`'s `DropdownMenuPositionProvider`):

1. the content sits in a `Column`, chained as `modifier.padding(vertical = DropdownMenuVerticalPadding).width(IntrinsicSize.Max).verticalScroll(scrollState)` → **the 8dp padding lives outside the scrolling** (it does not move as content scrolls), and the scroll container is provided by the menu;
2. the content is measured under the window's constraints, so its height is capped by the window;
3. **placement** picks among candidate positions: below the anchor → above the anchor → snapped to the window edge (horizontally the same: start-aligned → end-aligned → snapped to the edge).

winia's counterpart:

| Item | M3 | winia |
|---|---|---|
| Scrolling | `verticalScroll(scrollState)` | `Modifier::new().padding_vertical(8.0).vertical_scroll(scroll_state)`, a `scroll_state(...)` parameter defaulting to `ctx.remember(ScrollState::new())` |
| Height cap | the platform popup measures against the window | winia's scroll container sizes itself = `min(content, viewport+padding)` (`layout/node.rs`) — naturally capped |
| Placement | candidate sequence | `OverlayDesc::fit_around_anchor` (**opt-in**, only DropdownMenu opens it): below → above → edge, with the same three x candidates; other overlays (Popup/Dialog/BottomSheet/Tooltip) keep their original placement |
| Wheel delivery | the platform popup receives it itself | **winia's wheel originally only looked at the main tree** — the overlay has its own arena, so the menu's scroll container never saw the wheel. Fixed: the wheel first looks at the overlay under the pointer (`hit_overlay`), and the debug-injected `s` has the same priority |

**Measured before the fix** (20-item menu, 520px window): container `(16,238,112,520)`, bottom edge 758 > window 520 — the items in the bottom 238px were unreachable. **After**: container `(16,0,112,520)` (flush with the window top, fully inside the window), the wheel moves offset 0 → 472, and the last item renders at y=448 inside the container; the test `dropdown_menu_a_long_menu_fits_the_window_and_scrolls_to_its_end` asserts on the **scroll offset** (scrolling changes the render translation while node layout coordinates stay put, so no rectangle can ever show the scroll).

**Fixed** (confirmed while re-checking this round): the off-by-padding recorded here was eliminated by the later scroll-end clamping fix — both `winia/src/layout/node.rs`'s `fling_limit` and `winia/src/app.rs`'s `apply_scroll_delta_inner` now compute the cap from the container's **own** `measured_size` (not the padding-deducted viewport), so the 16px discrepancy is gone; `dropdown_menu_a_long_menu_fits_the_window_and_scrolls_to_its_end` asserts `offset == 20*48 + 16 - container_height`, and the comment notes "used to work from the padding-DEDUCTED viewport instead, which let the content scroll 16px too far". So this is no longer a deviation; the record is kept for history.

### 4.4 Phase 4a alignment: enter/exit animation

The M3 original (`Menu.kt`'s `DropdownMenuContent`): `updateTransition(expandedState)` drives the `graphicsLayer`'s `scaleX/scaleY/alpha` with targets `ClosedScaleTarget = 0.8f` → `ExpandedScaleTarget = 1f`, `ClosedAlphaTarget = 0f` → `ExpandedAlphaTarget = 1f`, pivoting at `transformOrigin = calculateTransformOrigin(anchorBounds, menuBounds)`.

| Item | M3 | winia |
|---|---|---|
| scale | 0.8 → 1.0 | `OverlayAnimSpec::default_enter/exit` (`scale_from = 0.8`) — the same target values |
| alpha | 0 → 1 | the same spec's `fade` |
| pivot | the anchor intersection (`calculateTransformOrigin`) | `OverlayAnimSpec::anchor_pivot` + `overlay_transform_origin()` (branch-for-port of M3), only for the menu; other overlays still use the content center |
| Exit animation | the same transition played in reverse | `exit_anim` (`default_exit`, `clamp` reversed) |
| Duration/curve | `FastSpatial` (scale) / `FastEffects` (fade), values in the motion scheme | winia uses a single 200ms ease curve (same spec as Dialog) |

**Deviation (recorded, not guessed)**: M3 uses **two different** motion specs (scale on spatial, alpha on effects), while winia's `OverlayAnimSpec` has a single curve shared by scale and alpha. The practical consequence is a narrow visible window: when alpha reaches 0.9, scale is already ≈0.98, so the "visibly growing" phase is brief (the fade reads clearly, the growth subtly). `FastSpatial`/`FastEffects`' concrete numbers are not in the locally extracted sources, so none were invented.

**Verification** (all objective measurements, not eyeballing):
- animation on/off comparison: **with `enter_anim/exit_anim` disabled**, `dropdown_menu_animates_in_from_its_anchor` must turn red (every frame is a full-size panel), and green when enabled — the test reads **two points within one capture** (the same frame), asserting a transition frame that is "neither the page nor the settled panel";
- the scale component verified alone (temporarily exaggerating `scale_from` to 0.2 then reverting): 60ms after the click the panel covers only ~110 physical pixels horizontally (192 when settled), confirming it grows from the anchor side along the pivot.

### 4.5 Phase 4b alignment: keyboard and dismissal semantics

M3's original is just two facts (`Menu.kt` has **no key handling at all** — no `onKeyEvent`, no arrow-key navigation, no focusRequester):

1. `DefaultMenuProperties = PopupProperties(focusable = true)` (`androidMain/AndroidMenu.android.kt:194`) — the menu's popup **owns the keyboard** while open;
2. item activation comes from `clickable` itself (a focused item fires onClick on Enter/Space — Compose clickable's existing semantics).

| Behavior | M3 | winia |
|---|---|---|
| Who owns the keyboard while open | popup `focusable = true` | `focus_scope: true` (was false — measured: Tab walked focus onto the main-tree button `dm-many-toggle`) |
| Tab | moves within the menu | focus lands on the first focusable item `dm-item-new`, and page elements no longer hold focus |
| Item activation | `clickable`'s focused activation | reuses the framework's existing "focused node fires onClick on Enter/Space" (`app.rs` key dispatch); measured: Tab→Enter fires `dm-picked: new` and the menu closes |
| Esc dismiss | the platform popup's dismiss | already worked (a test was added this round to pin it), and it does not depend on `focus_scope` |
| Focus after close | the popup restores it | returns to the trigger that opened it (measured: after Esc, `dm-toggle` holds focus) |
| Focus marking | state layer (no outline) | the state layer comes from the **ripple element** itself (`render.rs:1601`: `hover_opacity + focus_opacity`); `no_focus_ring()` also turns off winia's default focus ring — a ring spanning the menu would read as row separators. Measured: focused item interior `(217,211,219)` (unfocused `(242,236,244)`, a difference of 25), and after the ring is off the outer pixels no longer change |

**Deliberately not done (absent in M3)**: arrow-key navigation between items, Home/End, type-ahead — these belong to the app layer in Compose, and `Menu.kt` does not implement them. Inventing behavior is not counted as alignment.

### 4.6 Other deviations left over from before this round (handled together in phase 2b)

| Item | M3 original | winia today |
|---|---|---|
| The last two placement candidates | `centerToAnchorTop` + top/bottom edge chosen by the anchor's half-window | only below → above → edge (see §4.9) |
| Equal item widths / menu takes the widest item's natural width | the menu column's `width(IntrinsicSize.Max)` | same (the framework intrinsic protocol, §4.2; the hand-written `MenuColumnPolicy` was deleted) |

### 4.7 Phase 5 alignment: ExposedDropdownMenuBox (the text-field dropdown)

M3's contract (`ExposedDropdownMenu.kt` + `androidMain/ExposedDropdownMenu.android.kt`):

| M3 | Content | winia |
|---|---|---|
| `ExposedDropdownMenuBox(expanded, onExpandedChange, modifier, content)` | the box owns the expanded state, `menuAnchor` records the field's bounds | `ExposedDropdownMenuBox::new(expanded)` + `.on_expanded_change(cb)` + `.build(ctx, anchor, menu)` (two closures for anchor/menu, like `DropdownMenu`) |
| `Modifier.menuAnchor(type, enabled)` | click policy, focus, keyboard | `.anchor_type(...)` / `.enabled(...)`: `PrimaryNotEditable` and `SecondaryEditable` toggle on click; `PrimaryEditable` **does not toggle** (the click belongs to the cursor) |
| `ExposedDropdownMenu(matchAnchorWidth = true, …)` | the menu width is **forced** to the field width (`exposedDropdownSize`: `minWidth = maxWidth = menuWidth`) | `.match_anchor_width(true)` (default true) + the framework-side `OverlayDesc::match_anchor_width`: the anchor rect is resolved during measurement and applied as a `min=max=anchor_width` constraint; the content side adds `fill_max_width` (winia's flex zeroes the cross-axis min, so a forced width would not reach the child — see `layout/flex.rs`) |
| `ExposedDropdownMenuItemHorizontalPadding = 16dp` | the exposed dropdown's item horizontal padding is **16dp** (plain menus: 12dp) | `ExposedDropdownMenuDefaults::item_content_padding()` (= `(16, 0)`) |
| `TrailingIcon(expanded)` = `Icons.Filled.ArrowDropDown` + `rotate(if (expanded) 180f else 0f)` | a static rotation (no animation in this version) | `ExposedDropdownMenuDefaults::trailing_icon(ctx, expanded)` |

**Measured** (fixture: a 200dp-wide field): anchor `(16,303,200,56)`, item `(16,367,200,48)` — the menu is exactly as wide as the field ✓, hangs below it ✓, and the label is 16dp from the item's left ✓. Note this only holds after `fill_max_width`: without it the policy received `min_w=0, max_w=200` (flex wiped the min) and computed a 112-wide menu ✗.

Also fixed a piece of framework semantics: `DropdownMenu` originally took its anchor via `composer_slot_key()`, which is the **last node composed inside the anchor closure** ✗ — harmless for single-node closures, but the field's last child is the 24×24 trailing icon ✗ (measured: the anchor resolved to `(180,391.5,24,24)`). It now uses the group's own key (= the wrapping container ✓), matching M3's "the popup anchors to the parent layout node" semantics.

### 4.8 Fixed: `TextField`'s trailing slot landed outside the field (leftover from phase 5)

**Symptom**: the exposed dropdown's trailing arrow painted **32px below the field** ✗ (measured slot `(260, 391, 13, 19)` vs field `(16, 303, 280, 56)`). Independent of `read_only`, the value, caller-set widths, and the presence of a label; the slot was composed (swapping in a text `▼` shows it in the tree ✓), but scanning the field's own row found only background ✗ — so the problem is in `TextField`, not the box.

**Root cause** (from reading the code + matching numbers): when the parent gives a finite height, `text_field_content_height` **returns that height directly** ✗:

```rust
if constraints.max_height < 1.0e9 { constraints.max_height }   // use whatever height the parent gives
```

the slot's y = `container_center - slot_h/2`, so it centers inside "the height the parent provided" ✗ instead of inside **the field's own box** ✓. The numbers are self-consistent: `content_h = 195 → container_center = 97.5 → y = 88` ✓ (= the measured slot offset ✓). This also explains why the demo hid it: those fields sit in a **scrolling column** where the parent gives unbounded height ✓, taking the correct branch ✓.

**Fix**: return the field's own box height, `constraints.constrain_height(input_height + supporting_h)` ✓ — `constrain_height` itself respects tight constraints, so a fixed-height field (a 40dp pill) still centers within its own 40 ✓.

**Verification**: `exposed_dropdown_trailing_icon_is_inside_the_field_and_rotates` moved from `#[ignore]` to passing ✓, with numbers: colored scan points inside the slot **5/25** (0/25 before the fix ✗) and **3/25** changing after expansion (the arrow flips ✓).

**An API semantics fix along the way**: `ExposedDropdownMenuDefaults::trailing_icon` takes a **`State<bool>`** rather than a `bool` (M3 takes a bool). Reason: Compose compares parameters and re-runs when they change, but winia's groups do not compare parameters ✗ — with a bool the icon composes once and is then skipped ✗, leaving the arrow stuck in one direction (measured: all 16 probe points unchanged across expansion ✗). Reading the state inside the icon's **own composition** registers the dependency ✓ — that is winia's way of saying "redraw when this changes". The signature keeps M3's `modifier` parameter (`TrailingIcon(expanded, modifier)`) ✓ so callers can attach tags or resize.

### 4.9 Fixed: a read-only field should not draw a caret

The M3 original (`foundation/text/CoreTextField.kt:449`):

```kotlin
val showCursor = enabled && !readOnly && windowInfo.isWindowFocused && !state.hasHighlight()
```

**A read-only field draws no caret** ✓. winia's render condition was only `focused && !has_selection` (`render.rs`) ✗ — it painted whenever the field could focus ✗, so the exposed dropdown's non-editable read-only field flashed a caret ✗ (the `选项 A|` bar in the previous demo screenshot was exactly that ✓).

**Fix**: hang `read_only` on the container element `TextFieldVisual` (M3 also reads it from the field state ✓); the renderer reads it up the parent chain (the same chain as `text_field_visual_color` for the caret color ✓), making the condition `enabled && !read_only` ✓; bare fields (no variant ✓) lack the element and keep drawing the caret by default ✓ (consistent with existing behavior ✓).

**Verification**: the unit test `a_read_only_field_draws_no_caret` (removing the `read_only` line turns it red ✓, and a second case requires that an editable field still draws a caret ✓, guarding against a "always return false" style false pass ✓); in the demo screenshot the focused read-only field no longer shows a caret ✓.

### 4.10 Completing the placement candidates (this round)

Originally only the first two of M3's candidates (below → above) plus a `clamp` fallback were implemented ✗. They are now ported one by one from `MenuPosition.kt`'s factories, extracted into the pure function `overlay::overlay::dropdown_menu_position` (so each candidate can get a deterministic unit test ✓):

| Axis | Candidates (first one that "fits inside the window margins", in order) | M3 source |
|---|---|---|
| Vertical | below the anchor → above the anchor → **centered on the anchor's top edge** (`ay - menuH/2`) → **snapped to the window top/bottom by which half-window the anchor's center is in** (`topToWindowTop`/`bottomToWindowBottom`, margin 48) | `MenuPosition.centerToAnchorTop` / `WindowAlignmentMarginPosition.Vertical` |
| Horizontal | start-aligned → end-aligned → **snapped to the window left/right by the anchor center's half-window** (margin 0) | `WindowAlignmentMarginPosition.Horizontal` (M3's `leftToWindowLeft(margin = 0)`) |
| When it exceeds the window | the menu is taller/wider than the margin band → **centered on that axis** instead of being pushed out of the window | `WindowAlignmentMarginPosition`: "If this is not possible, i.e. the menu is too tall, then it is centered" |

**Verification**: the unit test `dropdown_menu_position_follows_the_material3_candidates` covers all 5 vertical candidates (including "too tall → centered") + 3 horizontal candidates (including both edge snaps) ✓; the existing UI tests' values are unchanged ✓ (the long menu is still 424 tall, and `(520-424)/2 = 48` exactly equals the 48dp margin ✓).

### 4.11 Formerly pending items (now implemented)

| Item | M3 original | winia today |
|---|---|---|
| Framework-level intrinsic measurement | `IntrinsicSize.Max/Min` | **implemented** (public `IntrinsicSize` + four `MeasurePolicy` default methods + pipeline step 1.5, see `docs/intrinsic-size.md` §8; the menu now uses M3's original chain, `MenuColumnPolicy` deleted) |
| `PrimaryEditable`'s editable-anchor semantics | all three pointer anchor types **toggle**; `PrimaryEditable`'s popup opens **without focus** (preserving the cursor and IME), and Tab/ArrowUp/ArrowDown hand the keyboard over; Space does not expand; Enter counts as a click | **implemented**, see §4.13. The only retained approximation is `SecondaryEditable` (winia has no per-element `menuAnchor`, see §4.13 and §4.12) |

### 4.12 Deliberately retained deviations

- **The anchor is given explicitly by the caller** (`build(ctx, anchor, menu)`). M3's `DropdownMenu` has no anchor parameter because its popup anchors to the "parent layout node"'s bounds (the idiom puts the menu and the trigger in the same `Box`). winia has no equivalent implicit parent anchor, so the anchor content is a parameter; the semantics are equivalent (the anchor is that `Box`), but the shape differs — recorded, not hidden.
- **`SecondaryEditable`'s per-element anchor is implemented, but one attached condition remains a deviation** (§4.14): in M3 the popup's focusability depends on "whether an accessibility service is enabled"; winia has no such signal, so the implemented branch is the **non-accessible one** (opens without focus, keeping the field's cursor and IME).
  Both anchor roles are now covered: secondary is a `Button` + expanded (already asserted), and **primary is a `Role.DropdownList`**
  (the wrapper branch in `dropdown_menu.rs`, from `ExposedDropdownMenu.kt:1472-1474`; `SemanticsRole` gained the variant,
  and the unit test `a_primary_anchor_is_a_dropdown_list_and_a_secondary_one_is_a_button` pins all three: primary / editable primary / secondary).
- **The menu width is not clamped**: the menu width comes from `width(IntrinsicSize.Max)`, and items themselves are capped at 112–280, so normally it cannot exceed the window;
  but M3 also has a fallback — `internal/MenuPosition.kt:246-259` clamps x into `[margin, windowWidth - margin - menuWidth]`,
  with a dedicated branch for "the menu is wider than the window". winia's horizontal candidates (see §4.15) fall back to the first candidate when **no candidate fits**,
  neither clamping the width nor centering, so with a narrow window + very wide items (custom `content_padding` or long labels approaching 280) it can theoretically overflow the window.
  This one is **unmeasured** — a boundary derived from reading both M3's and winia's code; if it ever bites, add a clamp per the formulas above.

### 4.13 Editable anchors (`PrimaryEditable`): what was implemented

material3's anchor type decides whether the POPUP takes focus, not whether a click counts:
`Modifier.expandable` observes the pointer in the Initial pass and calls `onExpandedChange` on the up
event for every type (`ExposedDropdownMenu.kt:1430-1433`), while the type selects the popup's focus
behaviour through `popupPropertiesForAnchorType(anchorType, alwaysFocusable)` (`:354`). winia previously
read `PrimaryEditable` as "the click belongs to the text cursor", so its menu could not be opened with a
pointer at all, and the keyboard path did not exist.

| rule | material3 | winia |
|---|---|---|
| the pointer toggles, for every type | `:1430-1433` | `ExposedDropdownMenuBox` puts `.clickable(toggler)` on the wrapper for every type |
| the popup's focus follows the type | `:354`, plus `DefaultMenuProperties = PopupProperties(focusable = true)` (`androidMain/AndroidMenu.android.kt:194`) | `DropdownMenu::focus_scope(bool)` (new; default `true`); the box passes `false` for an editable anchor |
| Enter is a click | `isEnterMinusSpacebar` (`:1479-1489`) | the box's `.on_pre_key_event` toggles on Enter and consumes it |
| the spacebar must not expand an editable anchor | `:1444` "Primary editable shouldn't expand menu via spacebar" | the handler returns `false` for it, so the space belongs to the field |
| Tab / ArrowUp / ArrowDown hand the keyboard over while expanded | `alwaysFocusable = true` (`:1449-1457`) | the handler sets the remembered `keyboard` state, the popup becomes a focus scope again, and the framework claims the keyboard (`app.rs::claim_keyboard_for_overlay`) |
| Escape closes it | `BackHandler(enabled = expanded)` (`:247`), which exists because a NON-focusable popup sees no back events | already covered: `PerWindow::escape_key` closes the topmost overlay regardless of who owns the keyboard |

Mechanism notes worth keeping:

- The hand-over lives in a `State` created with `ctx.remember`, not a fresh `State::new`. A state built in
  the composable body is recreated on every recomposition, so the hand-over never outlived the frame that
  made it — measured: `exposed_dropdown_editable_anchor_hands_the_keyboard_over_on_a_reach_key` stayed red
  until this was fixed.
- The handler runs in the PREVIEW pass (`on_pre_key_event`) so it sees the key before the focused field
  does. winia's focused-node activation path (`app.rs`, "聚焦组件的键盘激活（对标 Compose clickable）")
  only fires the FOCUSED node's own `clickable`, which a text field has none of — a wrapper-level
  clickable alone could not have implemented the material3 rule.
- material3's `isClick` is the key UP event while winia activates on key DOWN, so the toggle is written
  against `KeyDown` + `!repeat`. A debug `k` command only produces key downs anyway.
- The spacebar arrives as `Key::Character(" ")` (winit 0.31 has no `NamedKey::Space`), the spelling
  winia's own activation path checks (`app.rs:4552`). `parse_debug_key` learned the name `Space` so the
  rule is testable.

Deviations kept, and why:

- `SecondaryEditable` behaves like `PrimaryNotEditable` (material3's accessible branch). In material3 that
  anchor lives on a separate element INSIDE the field (`Modifier.menuAnchor(...)` per element, which is
  also what consumes the pointer down so a click does not move the caret, `:1427-1429`). winia's
  `build(ctx, anchor, menu)` takes the anchor as one closure and has no per-element anchor modifier, so
  neither the down-consume nor the accessibility branch has a place to live.
- The anchor semantics (`role = DropdownList`, or `Button` + `stateDescription`/`contentDescription` for
  `SecondaryEditable`, `:1462-1477`) is not published by the box. The state is visible in the tree; the
  role mapping belongs to the semantics work.

API surface published with this round (all reachable as `winia::components::…` now, previously only by full path):
`MenuDefaults`, `MenuItemColors`, `ExposedDropdownMenuBox`, `ExposedDropdownMenuAnchorType`,
`ExposedDropdownMenuDefaults`. `MenuDefaults` mirrors `Menu.kt:181-260` — TonalElevation, ShadowElevation,
shape, containerColor, itemColors, DropdownMenuItemContentPadding — and both components resolve their
unset fields THROUGH it, so the published value and the drawn one cannot drift.

Tests: `exposed_dropdown_editable_anchor_opens_without_taking_the_caret` (click opens, the caret stays,
the field keeps receiving characters, the spacebar does not toggle, Enter closes),
`exposed_dropdown_non_editable_anchor_opens_with_focus` (Tab lands on the first item immediately, no
hand-over step), `exposed_dropdown_editable_anchor_hands_the_keyboard_over_on_a_reach_key` (ArrowDown
hands the keyboard over, then Tab reaches the first item) in `winia/tests/ui_test.rs`;
`menu_defaults_are_material3s_tokens` and `menu_defaults_are_what_the_components_resolve_to` in
`winia/src/overlay.rs`.

"Turn it off" proofs, each measured by reverting one term and re-running
`exposed_dropdown_editable_anchor_opens_without_taking_the_caret`:

- clickable excluded for an editable anchor → the menu never opened ("popup entries never showed
  `可编辑项`");
- `focus_scope(true)` for every anchor type → "an editable anchor's menu opens WITHOUT taking focus, so
  the field must still hold the caret";
- the spacebar guard removed → "the spacebar belongs to the text: material3's editable anchor must not
  toggle on it" (`left == right` failed).

### 4.14 Secondary anchors: the element inside the field

material3 hangs `menuAnchor(SecondaryEditable)` on an element INSIDE the field — a trailing icon — and that
element, not the field, owns the toggle (`ExposedDropdownMenu.kt:449-482`). Three things come with it: the
element consumes the pointer DOWN so the click does not move the caret (`:1427-1429`), the popup's
focusability is conditional on accessibility services being enabled (`:475-482`), and the semantics is a
`Button` that reports whether the menu is expanded (`:1462-1477`).

winia's shape for it is `ExposedDropdownMenuBox::build_with_anchor_modifier(ctx, |ctx, modifier| …, menu)`:
the closure receives the modifier to put on the inner element, and the box's own wrapper stays inert — no
`clickable` and, importantly, no press — so the click cannot be counted twice.

- **The press registration IS winia's `downEvent.consume()`.** winia has no consume flag in the pointer
  path; the equivalent is "be the innermost node on the hit path that declares a gesture", because a press
  is dispatched to exactly one node (`winia/src/app.rs::press_gesture_target`). A `Clickable` alone does
  NOT qualify — `Modifier::has_gesture` lists the tap and drag callbacks only — so an anchor element that
  carried `clickable` and nothing else would still let the field's own `on_press` (the caret placement,
  `text_field.rs`) fire. Measured three ways: the unit tests in `app::press_target_tests`, and the UI test
  `exposed_dropdown_secondary_anchor_toggles_from_its_icon_without_taking_focus`, which goes red with
  "the element owns the press, so the field must not take focus from a click on the icon" the moment the
  press registration is removed.
- **Focus policy per anchor type** now reads directly off `popupPropertiesForAnchorType`: a non-editable
  primary anchor opens WITH focus; an editable one opens without it and the reach keys hand it over; a
  secondary one is focusable only when accessibility services are on. winia has no accessibility-services
  signal (the model exists, the OS bridge does not — `docs/semantics-gap.md`), so the NON-ACCESSIBLE branch
  is the one implemented: the menu opens without focus and the field that shares its IME keeps the caret
  and keeps receiving characters. Recorded rather than faked — the conditional branch becomes reachable
  the day a bridge exists.
- **Semantics published**: `role = Button` plus the expanded state on the anchor element. Asserted through
  the published semantics snapshot (`secondary_anchor_semantics` in `ui_test.rs`), not just declared.

Test-harness lesson, worth keeping because it cost a round: `UiTest::click` sends the synthetic debug `c`
command, which focuses the deepest focusable node on the hit path BY DESIGN (so a following `k <char>` has
a target). A test about "this click must not steal focus" therefore has to drive the REAL pointer path —
`UiTest::tap` (a `d` + `u` pair) — or it measures the harness instead of the framework. Measured: the
focus assertion failed under `click` and passed under `tap` with no change to the component.

Tests: `exposed_dropdown_secondary_anchor_toggles_from_its_icon_without_taking_focus` (one toggle per
click, in both directions; the field does not take focus; the element reports button + expanded, then
button + collapsed) and `exposed_dropdown_secondary_anchor_keeps_the_caret_in_a_focused_field` (with the
field focused and holding text, clicking the icon opens the menu, keeps the keyboard in the field and the
caret usable). Library tests: `app::press_target_tests` pins the three press-target rules.

### 4.15 Done: `PopupPosition` has Start/End, resolved at placement

`PopupPosition` used to name **absolute corners** only — `TopLeft`, `TopCenter`, `TopRight`, `Center`,
`BottomLeft`, `BottomCenter`, `BottomRight`. Neither the enum nor the anchored
placement branch consulted the layout direction — it resolved `BottomLeft` to `(ax, ay + ah)`, pure geometry,
and the unanchored branch to `(0.0, h - size.1)`. So an anchored popup aligned to the anchor's geometric left
edge under RTL exactly as it did under LTR.

That was wrong for anything that should follow the anchor's *start* edge. material3's `Popup` and
`DropdownMenu` take `Alignment`, which is direction-resolved (`Alignment.TopStart` is the left edge in LTR
and the right edge in RTL), so "below my anchor, aligned to its start" is expressible there and not here.
Measured on the docked date picker: the demo passed `BottomLeft` and looked right only because its
`TextField` does not mirror either — see `docs/date-picker.md` §RTL.

The fix was to add Start/End variants and migrate to them, not to make the existing corners mirror —
mirroring a name that says "Left" would be a lie, and would silently change every current caller.

**Implemented.** What landed:

- `PopupPosition` gained four direction-resolved variants — `TopStart`, `TopEnd`, `BottomStart`, `BottomEnd`
  (`overlay.rs`) — and the arithmetic moved into one pure function, `overlay::resolve_popup_position(position,
  direction, anchor, size, window)`, which the overlay host calls for both the anchored and the window-aligned
  cases. The direction comes from the ANCHOR node's resolved `layout_direction` (falling back to the root's, then
  to the ambient local): placement runs after composition, so the composition local is not a placement-time
  concept, while the node field is exactly what `Row` resolved.
- The menu migrated: `DropdownMenu` now asks for `BottomStart`, so the panel hangs below the anchor flush with
  its start edge (right edge in RTL).
- `fit_around_anchor`'s horizontal candidates took the same treatment: `dropdown_menu_position` now takes the
  direction and tries "align to the anchor's start" then "align to its end" (material3's
  `MenuPosition.Horizontal`), instead of the anchor's geometric left and right.
- Callers that mean an absolute corner stayed: `Tooltip`'s `TopCenter`, `AlertDialog`/`BottomSheet`'s `Center`
  and `SearchBar`'s overlays. NOTE: the docked date picker no longer has a popup of its own (it moved to the
  in-page year panel), so the list of callers to migrate was shorter than this note originally assumed.
- Tests: `overlay::tests::start_and_end_positions_resolve_against_the_layout_direction` (anchored and
  window-aligned, LTR against RTL, with the absolute corners as the control) and
  `dropdown_menu_position_follows_the_material3_candidates`'s RTL half (the same geometry picks the mirrored
  candidate). Both were falsified by ignoring the direction.

Nothing is implemented yet. This is the parking note so the gap is not rediscovered as a bug.
