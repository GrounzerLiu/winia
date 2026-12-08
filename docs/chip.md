# Chip Component

A single `Chip` type covers the seven composables of material3: `winia/src/components/chip.rs` (tests in
`winia/src/components/chip/tests.rs`).

## 1. Sources

Compose paths are relative to
`reference/compose/material3-1.5.0-beta01/commonMain/androidx/compose/material3/`.

| Compose | What it pins down |
| --- | --- |
| `Chip.kt:135`, `:215`, `:298` | The three `AssistChip` overloads — no content colours, partial content colours, full content colours. winia carries them with a single `ChipColors` type |
| `Chip.kt:377`, `:456`, `:538` | `ElevatedAssistChip`, the same three tiers |
| `Chip.kt:635`, `:730`, `:826` | The three `FilterChip` tiers; `selected` is the second parameter |
| `Chip.kt:910`, `:1005`, `:1093` | The three `ElevatedFilterChip` tiers |
| `Chip.kt:1184`, `:1298`, `:1420` | The three `InputChip` tiers; `avatar` exists only on the lowest tier |
| `Chip.kt:1528`, `:1604`, `:1683` | The three `SuggestionChip` tiers |
| `Chip.kt:1761`, `:1836`, `:1914` | The three `ElevatedSuggestionChip` tiers |
| `Chip.kt:1945` (`AssistChipDefaults`), `:2224` (`FilterChipDefaults`), `:2625` (`InputChipDefaults`), `:2904` (`SuggestionChipDefaults`) | The four defaults objects; `ContentPadding = PaddingValues(horizontal = 8.dp)` and `HorizontalSpacing = 8.dp` are the origin of winia's padding and gap rules |
| `Chip.kt:2054`, `:2201`, `:2390`, `:2565`, `:2806`, `:2985`, `:3125` | The seven elevation factories (assist / elevated assist / filter / elevated filter / input / suggestion / elevated suggestion) |
| `Chip.kt:3586` (`ChipElevation`), `:3725` (`SelectableChipElevation`) | The shape of the two elevation classes — the non-selectable one has only `default`; the selectable one adds the `selected` column |
| `Chip.kt:3869` (`ChipColors`), `:4012` (`SelectableChipColors`) | The two colours classes and their slots |
| `Chip.kt:4169` (`ChipBorder`) | The fields of `ChipBorder` (width + color) |
| `Chip.kt:3209`, `:3258`, `:3317` | `Role.Button` (non-selectable) and `Role.Checkbox` (selectable); `Surface(selected = …)` publishes the selected state alongside |
| `Surface.kt:225` | The `Box` in all three `onClick` overloads attaches `Modifier.minimumInteractiveComponentSize()` — the origin of the chip's 48 dp touch target, regardless of `enabled` |
| `InteractiveComponentSize.kt:71`, `:98`-`:140` | The definition of `minimumInteractiveComponentSize()` and `MinimumInteractiveModifierNode.measure`: the box takes `max(content, 48)` with the content centred |
| `Chip.kt:3528` | `avatar != null -> avatar // An avatar takes precedence` — the one line that decides the avatar wins over the leading icon |
| `Chip.kt:1205`-`:1215` | When disabled, the avatar is wrapped in `graphicsLayer { alpha = … }` |
| `internal/Elevation.kt:54`-`:59` | `val spec = when { to != null -> incoming; from != null -> outgoing; else -> null }` — shadow animation picks the spec by **pairing** the interactions; only when neither end has one does it snap. The chip used to write every drop as a snap, which contradicts this |
| `tokens/ChipsTokens.kt` | `Height` (32 dp), `LeadingIconSize` / `TrailingIconSize` (18 dp), `AvatarSize` (24 dp), `ContainerElevation` (Level0), `DraggedContainerElevation` (Level4), `DisabledLabelTextColor` / `DisabledLeadingIconColor` / `DisabledTrailingIconColor` |
| `tokens/AssistChipTokens.kt:27` | `ContainerShape = ShapeKeyTokens.CornerSmall` — the 8 dp corner radius |
| `tokens/FilterChipTokens.kt` | Selectable slots such as `FlatSelectedContainerColor`, `FlatUnselectedOutlineColor`, `FlatUnselectedOutlineWidth`, `SelectedLeadingIconColor` |
| `tokens/InputChipTokens.kt` | `SelectedLeadingIconColor` (the leading icon stays Primary when selected), `AvatarSize`, `AvatarShape`, `DisabledAvatarOpacity = 0.38f` |
| `tokens/ElevationTokens.kt` | `Level0` 0 / `Level1` 1 / `Level2` 3 / `Level4` 8 dp |

Numerically, winia's `ChipDefaults` (`chip.rs:201`-`240`) maps one-to-one: `HEIGHT = 32.0`,
`CORNER_RADIUS = 8.0`, `PADDING_NO_ICON = 16.0`, `PADDING_WITH_ICON = 8.0`,
`INPUT_AVATAR_LEFT_PADDING = 4.0`, `ELEMENT_GAP = 8.0`, `BORDER_WIDTH = 1.0`,
`AVATAR_SIZE = 24.0`, `AVATAR_CORNER_RADIUS = 12.0`, `DISABLED_OUTLINE_OPACITY = 0.12`,
`DISABLED_SELECTED_CONTAINER_OPACITY = 0.12`, `DISABLED_AVATAR_OPACITY = 0.38`,
`CONTAINER_FADE_MILLIS = 180`, plus the private `SHADOW_OPAQUE_ALPHA = 250` (winia's own criterion,
with no Compose counterpart; see §5).

## 2. Variants

| Constructor | Height | When to use |
| --- | --- | --- |
| `Chip::assist(label, on_click)` | 32 dp | Triggers an auxiliary action tied to the content; transparent container + 1 dp outline |
| `Chip::elevated_assist(label, on_click)` | 32 dp | Same, but lifted off the background — container `SurfaceContainerLow`, no outline |
| `Chip::filter(selected, label, on_click)` | 32 dp | Multi-select filtering; `selected` toggles the container fill and removes the outline |
| `Chip::elevated_filter(selected, label, on_click)` | 32 dp | Same, the elevated version |
| `Chip::input(selected, label, on_click)` | 32 dp | One user input (an entity, an attribute); can carry an `avatar` and a dismiss `trailing_icon` |
| `Chip::suggestion(label, on_click)` | 32 dp | A dynamic suggestion for the user; the text is `OnSurfaceVariant`, not `OnSurface` |
| `Chip::elevated_suggestion(label, on_click)` | 32 dp | Same, the elevated version |

The seven share one set of setters:

```rust
Chip::filter(selected, label, on_click)
    .modifier(Modifier)                              // appended last
    .enabled(bool)
    .shape(Shape)                                    // default 8dp corner radius, same value as Compose
    .elevation(ChipElevation)                        // overrides the variant's default shadow height
    .border(ChipBorder)                              // ChipBorder::none() = Compose's border = null
    .horizontal_arrangement(f32)                     // child spacing, default ChipDefaults::ELEMENT_GAP
    .interaction_source(MutableInteractionSource)    // caller supplies the interaction source, else the component remembers one itself
    .colors(ChipColors)                              // non-selectable (assist / suggestion)
    .selectable_colors(SelectableChipColors)         // selectable (filter / input)
    .leading_icon(|ctx| { ... })                     // leading icon, 18dp
    .trailing_icon(|ctx| { ... })                    // trailing icon
    .avatar(|ctx| { ... })                           // avatar, 24dp / 12dp corner radius, wins over the leading icon
    .icon(|ctx| { ... })                             // the suggestion icon, an alias for leading_icon
    .build(ctx);
```

**Controlled semantics**: the caller owns `selected`; `on_click` only notifies, and the toggle is done by the caller's
`State.update` — the same as Compose's `onClick`. The chip holds no state of its own.

**No content closure**: label is the first parameter. The four closures `label` / `leading_icon` / `trailing_icon` /
`avatar` are supplied by the caller and passed verbatim to the theme scope; that is exactly why the chip is not
marked `#[composable]` (§4's "no macro", and the exclusion list in `docs/key-system-design.md` §7).

**Both colours classes have `copy(..)`**; `None` means keep the original value (§5 explains why the carrier differs from Compose).

## 3. Layout

| Item | Value |
| --- | --- |
| Container height | 32 dp (`ChipsTokens.Height`) |
| Shape | 8 dp corner radius (`ChipDefaults::shape()`, `AssistChipTokens.ContainerShape` = CornerSmall) |
| Icon size | 18 dp (`LeadingIconSize` / `TrailingIconSize`); the size is decided by the caller's closure child nodes |
| Avatar | 24 dp with 12 dp corner radius (`AvatarSize` / `AvatarShape` — the specs say a rounded square, not a circle) |
| Left/right padding | 16 dp without an icon; 8 dp with an icon; **4 dp** on the left when an InputChip carries an avatar |
| Element gap | 8 dp (`ELEMENT_GAP`, overridable via `.horizontal_arrangement(..)`) |
| Border | 1 dp outline when unfilled; with a fill, selected has **0 border — no border modifier attached**; the disabled state paints `OnSurface @12%` instead; elevated variants have no border by default |

Padding is computed **per side**, not as a pair: on the left `InputChip` checks avatar (4) → leading icon (8) →
neither (16), and on the right only the trailing icon (8 / 16); the other variants check either side for an icon —
8 on both when present, 16 otherwise. Each side attaches its own `padding_start` / `padding_end`, so RTL mirrors automatically with no direction branch.

The internal structure is a `Row` (`spacing(gap)` + `Alignment::Center`): avatar **or** leading icon → label →
trailing. The cross axis must be an explicit `Center` — the `Row` default `Alignment::Start` top-aligns, so an 18 dp icon leaves the text off-centre.

**48 dp touch target**: the chip's node is an **independent wrapper layer**; the 32 dp container is the visual box
inside it — the same shape as Button / Card. All seven Compose variants build on `Surface(onClick = …)`, whose
overload's `Box` unconditionally attaches `Modifier.minimumInteractiveComponentSize()` (`Surface.kt:225`), so both
clickable and disabled chips get a 48 dp clickable area; winia previously had only 32 dp. A wrapper rather than an
element appended to the chip's own chain, because the renderer shrinks the enlarged node's drawing back to `minimum_interactive_content`,
and that field is published only when the chain carries a **paired fixed size** (`measure/engine.rs:1380-1385`) — the chip's
width follows the label, `fixed_size()` is `None`, nothing gets published, `paint_rect` then takes the whole node, and the container
would be painted as a 48 dp colour block. The wrapper also takes the parent-data half of the caller's modifier (`split_parent_data`); otherwise `Row::weight` sinks one level deeper and a weighted chip collapses back to the touch target's size.

## 4. Behaviour

### Colours (`ChipDefaults`)

Colour roles follow the per-variant "color roles" lists on the M3 specs page (<https://m3.material.io/components/chips/specs>).

**AssistChip** (`assist_chip_colors()`) — border styles:

| State | Container | Text | Leading icon | Trailing icon |
|---|---|---|---|---|
| enabled | transparent | **onSurface** | primary | onSurfaceVariant |
| disabled | transparent | onSurface@38% | onSurface@38% | onSurface@38% |

**SuggestionChip** (`suggestion_chip_colors()`): same as assist, but the text is **onSurfaceVariant** (the role the
specs give to suggestion).

**FilterChip** (`selectable_chip_colors()`):

| State | Container | Text | Leading icon | Trailing icon | Border |
|---|---|---|---|---|---|
| unselected | transparent | onSurfaceVariant | primary | onSurfaceVariant | 1dp **outlineVariant** |
| selected | secondaryContainer | onSecondaryContainer | onSecondaryContainer | onSecondaryContainer | none |
| disabled unselected | transparent | onSurface@38% | onSurface@38% | onSurface@38% | 1dp `OnSurface@12%` |
| disabled selected | **onSurface@12%** | onSurface@38% | onSurface@38% | onSurface@38% | none |

**InputChip** (`input_chip_colors()`): identical to FilterChip; the **only difference** is that the leading icon keeps
**primary** when selected (the specs set the input chip's leading icon to the Primary role; so does `InputChipTokens.SelectedLeadingIconColor`).

**Leading and trailing use their own colour slots**, not a single `icon_color`: assist is primary / onSurfaceVariant.
The three `trailing_icon` slots used to be written by `ChipDefaults` and never read; only after the fix does the column above exist.

**The four disabled icon slots are independent**: each colours class has `disabled_leading_icon` /
`disabled_trailing_icon`, still defaulting to `OnSurface` @ 38% (M3's `DisabledLeadingIconColor` /
`DisabledTrailingIconColor`), so the pixels do not move; what changes is that the caller can override each one
separately — previously the two disabled icons just followed the label, not one of them overridable.

### Container colour animation

`animate_color_as_state` (180 ms `EaseOutCubic`) blends the container colour across selected / unselected / disabled.
This is a winia addition (§5). Note that `background` takes a dynamic closure: pass `move || bg.get()`, not the
value of `bg.get()` — otherwise it freezes at build time and the animation never shows.

### Border disappearance

The border modifier is attached only when `border_width > 0` — `border(0.0)` still draws a zero-width line (a visible
artifact), so selected skips it entirely, and elevated variants skip it by default too.

### Shadow

The `graphics_layer` dynamic closure reads the animated value at render time (no recomposition); the shape follows the chip shape. Values (dp):

| Variant | default / pressed / focused / hover / dragged / disabled |
|---|---|
| assist / suggestion / input (flat) | 0 / 0 / 0 / 0 / **8** / 0 |
| filter (flat) | 0 / 0 / 0 / **1** / **8** / 0 |
| the three Elevated variants | **1** / 1 / 1 / **3** / **8** / **0** |

The values come from the token levels (`ElevatedContainerElevation` = Level1, `ElevatedHoverContainerElevation` =
Level2, `DraggedContainerElevation` = Level4 = 8 dp); `Level2 = 3dp`.

**Painted only when the container is opaque** (`ChipElevation::shadow_for(state, container_alpha, elevation)`) — a
shadow behind a transparent background reads as a dirty smudge, not a lift. The criterion is
`container_alpha < SHADOW_OPAQUE_ALPHA` (250), so the flat assist / suggestion and unselected filter in the table above actually never show a shadow; this is intentional (§5).

The check reads the alpha of the container's **animated** colour, so transitions are naturally correct: turning opaque waits for the colour to land before the shadow appears; turning transparent drops it immediately.

**The two kinds of drop are separate.** `ChipElevation::shadow_is_gated(container_alpha)` holds the same thresholds,
and `shadow_for` builds on it, so the thresholds are written in one place:

- A shadow dropped because the container turns transparent **must zero out the same frame** — the fill it carries is
  already fading, and a floating lift is a dirty smudge;
- A shadow dropped because an interaction ends (hover / focus / press leaving) follows Compose's `elevation_spec_for_pair`, the same pairing rules as Button / Card (in over 120 ms `fast_out_slow_in`, out over 120 / 150 ms outgoing).

Previously `wanted <= shown` collapsed every drop into `Snap`, so the chip's hover exit hard-cut while the Button
next to it faded out. Regressions: `a_hover_lift_ramps_in_and_fades_out` and
`a_container_going_transparent_drops_the_shadow_at_once` each cover one half.

### Variants and content

- **Variant differences** (`ChipVariant` dispatch): Assist / Suggestion use `ChipColors` (non-selectable);
  Filter / Input use `SelectableChipColors` (two-state selected) + no border when selected;
  the three Elevated* variants fill `SurfaceContainerLow` and have no border by default.
- **Internal structure**: container (background / border / shadow / clickable / ripple) → `Row` (avatar
  **or** leading icon → label → trailing, gap 8) → content colours flow down through
  `WiniaTheme::with_content_color` (the `Icon` tint Auto follows).
- **Avatar wins over the leading icon**: when both are given only the avatar paints, matching `Chip.kt:3528`
  `avatar != null -> avatar // An avatar takes precedence` (both used to paint; the measured icon count was 2).
- The label inherits Material 3 LabelLarge (14sp / 20sp / Medium / 0.1sp) by default through
  `ProvideTextStyle(WiniaTheme::typography().label_large)`; state colours only override its color.

### Parameter declaration of the content colours

In `build_chip` the three content colours (label / leading / trailing) are declared before the group with `ctx.changed`,
**and the three declarations go before `next_key()`** (same order as `split_button.rs:281`); the two icon colours must also be
declared once more inside the content closure, **before** the `Row` starts — `Row` is its own restartable group comparing
only spacing / alignment, so unchanged parameters make it Skip, its content never runs, and `with_content_color` is never
called. Measured (recolouring only `leading_icon`, with a three-frame counting closure): before the fix the closure ran once in 3 frames and the colour stayed `101,85,143`; after completing the declarations `seen=["101,143","200,20"]`.

This is the caller-side trap from `docs/component-authoring.md` §3.2, only this time inside the component itself.

### Class styling (`ChipStyling` / `SelectableChipStyling`)

Requests like "make all chips green while the palette stays blue" go through `ComponentStyles`, not a palette change (`docs/component-styling.md`).
The chip has **two** colour sets, so there are two classes and two scopes — the scope type is the registry key:

| Class | Scope / alias | Variants covered |
|---|---|---|
| Non-selectable | `ChipStylingScope` / `ChipStyling` | assist, suggestion, elevated assist, elevated suggestion |
| Selectable | `SelectableChipStylingScope` / `SelectableChipStyling` | filter, elevated filter, input |

The two never bleed into each other: registering `ChipStyling` does not touch a filter chip, and vice versa (regression
in §6, `the_selectable_chip_is_a_class_of_its_own`).

Besides the colour set the scope also carries `border` / `disabled_border` — **the border colour is theme-derived too**
(non-selectable enabled is `Outline`, selectable is `Outline variant`, disabled is `OnSurface @12%` for both), so it
follows the styling; the border **width** stays a variant rule (flat 1 dp, elevated none, selected none), outside the styling.

"Explicit parameter > class styling > theme" is decided in exactly two helpers:
`chip_visual_with_styles` / `selectable_chip_visual_with_styles` (returning `ChipVisual` /
`SelectableChipVisual = { colors, border, disabled_border }`). `build` must take its colours through them — calling
`ChipDefaults::assist_chip_colors` directly silently ignores all styling; that is exactly what §6.1's MUST says.

`build` declares `container` and `border_color` before the wrapper group (alongside the three content colours, gap,
enabled): class styling is global, not a builder field; without the declarations the wrapper group sees no change,
Skips, and a styling that changes the container colour becomes completely invisible.

### No macro

The chip is not marked `#[composable]` because it is a **container that passes caller closures through** (`label` /
`leading` / `trailing` / `avatar` go verbatim to the theme scope; a top-level `State.get()` in a closure refreshes only
if registered with the parent container) — recorded in the exclusion list of `docs/key-system-design.md` §7. **Not**
"to match Button" — Button is `#[composable]`; dependency registration here relies on the explicit `ctx.changed` declarations above.

### Semantics (accessibility)

Each chip is **one** accessibility element (label and icons are inside it, `merge_descendants(true)`); roles follow material3:

| Variant | role | state |
|---|---|---|
| Assist / ElevatedAssist / Suggestion / ElevatedSuggestion | `Role.Button` (`Chip.kt:3209`) | `enabled` |
| Filter / ElevatedFilter / Input | `Role.Checkbox` (`Chip.kt:3258`, `:3317`) | `enabled` + **`selected`** (true / false both announce, not "silence") |

The debug channel `sem` and the semantic tree expose it directly: `role: "checkbox"` + `state.selected`.

## 5. Differences from Compose

Not bugs — winia's judgement, or something not built yet. Silence here would amount to claiming parity.

- **The container colour animates; M3 assigns it directly.** `animateColorAsState` does not exist in M3's `Chip.kt`; the
  container colour applies in-frame. winia transitions between selected / unselected / disabled over 180 ms
  `EaseOutCubic`. The cost: every "no shadow on a transparent container" check must read the animated colour, not the target — which is exactly the right behaviour during transitions (§4).
- **"No shadow on a transparent container" is winia's rule; M3 has none.** Compose chips do carry elevation tokens on
  flat variants — just invisible because every default is Level0; winia turned it into an explicit criterion
  (`SHADOW_OPAQUE_ALPHA = 250`): a shadow behind a transparent background reads as a smudge, not a lift. Side effect: on a selected flip the shadow enters and exits with the container colour.
- **Shadow drops have two cases; M3 only pairs by interaction.** The `when` in `internal/Elevation.kt:54-59` looks only
  at whether `from` / `to` carry interactions; winia adds an alpha gate on top: a drop caused by the container turning
  transparent zeroes out the same frame (§4). M3's chip container is transparent to begin with and has no such problem, so this is the price winia pays for "the container can fade to transparent".
- **`copy(..)` carries "keep" with `Option<Color>`; M3 uses the `Color.Unspecified` sentinel.** winia's `Color` has no
  unspecified variant, so every slot is an `Option` and `None` means "keep the original value" — same contract,
  different carrier; the benefit is that an all-`None` copy is the identity.
- **No hover / focus / press state colours.** Compose's `ChipColors` / `SelectableChipColors` have hover / focus / drag
  state slots; winia has only enabled / disabled / selected (the ripple already covers the press visuals; `Chip.kt`'s
  default factories likewise use only these two states, so the default look matches — the difference is whether the caller can override each separately).
- **`contentPadding` is not exposed as a parameter.** 16 / 8 / 4 are hard-coded, computed per the specs rule (§3);
  `horizontalArrangement` is exposed as `.horizontal_arrangement(f32)`.
- **No custom elevation overloads beyond the `Elevation*` factories.** Compose's seven `*Elevation(...)` factories take
  per-state dp values and animation specs; winia uses `ChipElevation` (six numbers) + `.elevation(..)` to override,
  running the same `elevation_spec_for_pair` — the spec cannot be swapped.

## 6. Tests

```bash
# Every unit test of this component (33, all in chip/tests.rs)
cargo test -p winia --lib components::chip
```

| Test | What it pins |
| --- | --- |
| `a_trailing_icon_takes_the_trailing_role` | the trailing glyph takes `On surface variant`, not the leading `Primary` — the two used to share one colour slot |
| `moving_only_an_icon_colour_recolours_the_glyph` | a colour that moves reaches the glyph: declared on the chip's group AND before the inner `Row` starts |
| `two_modifier_calls_append_to_the_chain` | the second `.modifier(..)` appends instead of replacing the first |
| `an_avatar_wins_over_a_leading_icon` | avatar + leading icon together paint ONE leading slot (the avatar) |
| `the_disabled_icon_slots_are_separate_from_the_label` | the two disabled icon colours are independent slots, not the label's colour |
| `the_disabled_icons_default_to_the_on_surface_role` | the defaults stay at M3's disabled `OnSurface` role, so the pixels do not move |
| `copy_replaces_exactly_the_slots_it_is_given` | `ChipColors::copy(..)` replaces what it is given and keeps every `None` |
| `selectable_copy_replaces_exactly_the_slots_it_is_given` | the same contract on `SelectableChipColors` |
| `a_callers_border_overrides_the_variants_own` | `.border(..)` wins over the variant, and `ChipBorder::none()` detaches it |
| `a_border_can_be_added_to_a_variant_that_has_none` | an elevated chip can be given one |
| `horizontal_arrangement_changes_the_laid_out_gap` | the spacing moves the laid-out width by exactly the difference |
| `a_disabled_input_chips_avatar_is_dimmed` | a disabled input chip's avatar is drawn at `DISABLED_AVATAR_OPACITY` |
| `the_padding_is_the_specs_rule` | 16 / 8 / 4 per side: the avatar-or-icon rule on the left, the trailing icon on the right |
| `the_outline_role_follows_the_variant` | a flat chip is outlined and an elevated one is not; `selected` detaches it |
| `elevated_chips_fill_and_drop_the_outline` | the elevated variants paint `SurfaceContainerLow` (or `SecondaryContainer` when selected) |
| `assist_and_suggestion_labels_are_different_roles` | `OnSurface` vs `OnSurfaceVariant` — the one thing that separates the two transparent variants |
| `an_input_chips_selected_leading_icon_stays_primary` | the input chip keeps `Primary` on its leading icon when selected, unlike the filter chip |
| `label_uses_typography_label_large` | the label inherits M3 LabelLarge through `ProvideTextStyle` |
| `the_variants_declare_the_roles_material3_gives_them` | `Role.Button` for the four non-selectable variants, `Role.Checkbox` + `selected` for the three selectable ones |
| `a_disabled_chip_outlines_with_on_surface_at_twelve_percent` | the disabled outline is `OnSurface @12%`, not the enabled role's colour |
| `a_disabled_selected_chip_fills_with_on_surface_at_twelve_percent` | a disabled SELECTED chip keeps a 12% fill |
| `the_elevation_sets_are_the_tokens_in_dp` | `flat` / `hover_lifting` / `elevated` are the token LEVELS in dp (`Level2 = 3`, not 2) |
| `a_transparent_container_never_shadows` | the alpha gate: transparent shows nothing, opaque shows the token's value |
| `a_hover_lift_ramps_in_and_fades_out` | hover fades out over the outgoing spec instead of cutting, like `Button` and `Card` |
| `a_container_going_transparent_drops_the_shadow_at_once` | the gate outranks the outgoing spec: a container fade steps straight to zero |
| `a_chip_reserves_a_48_dp_touch_target` | the node a parent measures is 48 dp on both axes while the box that paints the container is still 32 — and a disabled chip reserves it too |
| `a_chip_styling_reaches_the_resolution_every_chip_uses` | a `ChipStyling` reaches the helper `build` resolves through — a call site that bypasses it would make every styling inert |
| `a_chip_styling_leaves_the_slots_it_does_not_set_alone` | a styling starts from the theme's answer and moves only the slots it is given (section 6.1's MUST NOT) |
| `a_chip_styling_can_move_the_outline_colour` | the outline is theme-derived, so a styling can move it — enabled and disabled are two separate slots |
| `an_explicit_colour_beats_the_chip_styling` | explicit parameter > class styling > theme, in that order |
| `the_selectable_chip_is_a_class_of_its_own` | `ChipStyling` never reaches a filter chip and `SelectableChipStyling` never reaches an assist chip — the two colour sets are two registry keys |
| `a_chip_styling_ends_with_its_block` | outside its `with_component_styles` block the theme derivation is back |
| `no_chip_styling_means_the_old_derivation` | with nothing registered the resolution is field-for-field the old derivation, for all seven variants |

Fixtures: **no** `fixture_all` scenario, so the UI test suite never reaches this component. Its own
page is `examples/chip_demo.rs`; `examples/animated_visibility_demo.rs` and
`examples/animated_content_demo.rs` also build chips, as the content they animate.

`chip_demo.rs` walks the seven variants, the `selected` state, the three slots (leading icon,
trailing icon, avatar — including the avatar-over-leading rule), the border / gap / colour overrides,
the shadow rule, and a hoisted interaction source with a disabled row.
