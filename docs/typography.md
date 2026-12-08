# Typography

Winia adds an independent Material 3 Typography token layer, referencing AndroidX Compose:

- [Typography.kt](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/Typography.kt)
- [TypeScaleTokens.kt](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/tokens/TypeScaleTokens.kt)
- [MaterialTheme.kt](https://cs.android.com/androidx/platform/frameworks/support/+/androidx-main:compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/MaterialTheme.kt)

## Token roles

`Typography::material3_default()` provides the standard 15 roles:

```text
display_large / display_medium / display_small
headline_large / headline_medium / headline_small
title_large / title_medium / title_small
body_large / body_medium / body_small
label_large / label_medium / label_small
```

ListItem's three most important roles align with AndroidX `ListTokens`:

| Role | Font size | Line height | Letter spacing | Weight |
|---|---:|---:|---:|---|
| body_large | 16sp | 24sp | 0.5sp | Regular |
| body_medium | 14sp | 20sp | 0.2sp | Regular |
| label_small | 11sp | 16sp | 0.5sp | Medium |

## Usage

```rust
let typography = WiniaTheme::typography();
ProvideTextStyle(typography.body_large.clone(), ctx, |ctx| {
    Text::new("Body Large").build(ctx);
});
```

A local subtree can also be overridden:

```rust
WiniaTheme::with_typography(custom_typography, ctx, |ctx| {
    // components in the subtree read custom_typography
});
```

`WiniaTheme::with_theme_and_typography` and
`WiniaTheme::with_theme_typography_and_direction` set color, Typography, and layout direction at once.
The existing `with_theme`, `light`, `dark`, and `auto` APIs stay unchanged.

## Component mapping

| Component / slot | Typography role | Notes |
|---|---|---|
| Button content | `label_large` | state colors override color, keeping 14/20/Medium/0.1sp |
| Badge label | `label_small` | keeps 11/16/Medium/0.5sp |
| ListItem headline / supporting / overline | `body_large` / `body_medium` / `label_small` | aligned with ListTokens |
| Chip label | `label_large` | 14/20/Medium/0.1sp; selected/disabled only override the color |
| TextField input / placeholder / prefix / suffix | `body_large` | default 16/24/Regular/0.5sp; the TextField `.font_size()` can override the input font size |
| TextField floating label | `body_large` → `body_small` | keeps the expanded-to-floating 16sp→12sp animation and interpolates line height and letter spacing |
| TextField supporting text | `body_small` | the separate render path also carries the weight, letter spacing, and fixed line height |
| IconButton / fixed-size FAB | none | icon-only components only provide `LocalContentColor`; the Extended FAB is designed separately |


`TextStyle` can now inherit:

- `font_size`
- `font_weight`
- `font_style`
- `letter_spacing`
- `line_height`
- `soft_wrap`
- `color`
- `overflow` — three modes: `Clip` (the default, clipped to the node's box), `Ellipsis` (clipped
  and given an ellipsis), `Visible` (**not clipped**: the paragraph is laid out at its intrinsic
  width and painted outside the box — the button group's item labels use it, matching material3
  `ButtonGroup.kt:1118-1124`, so that pressing an item narrower does not cut its text)
- `max_lines`

The priority matches Compose semantics:

```text
Text builder parameter > Text::style(...) > ProvideTextStyle > Text default value
```

`letter_spacing` and `line_height` flow into the existing Paragraph measurement/render chain; `line_height` is represented as a `TextUnit`, plain `f32` arguments are interpreted as Sp, and finally converted into a Skia line-height multiple by the font size. A `Px` value is first converted to logical pixels by the current `Density`.

## Compatibility strategy

The theme entry provides a default Typography local but **does not automatically wrap the whole theme subtree in `body_large`**. Existing bare `Text` therefore keeps its original 14sp default behavior, and introducing the M3 tokens causes no global layout or screenshot changes.

`TextStyle` is a public struct, and this change adds the `soft_wrap`, `letter_spacing`, and `line_height` fields. External code that uses a complete struct literal without `..TextStyle::default()` needs to add these three fields; prefer the builder API or struct update syntax to avoid the same source-compatibility problem with future field additions.

Current limitations:

- Typography is not yet wired into all of RichText's span styles; RichText's `height_multiple` and Plain Text's fixed line height use different units.
- The theme does not yet provide the full Compose font properties such as font family, locale, and font width.
- Components should read the tokens they need explicitly instead of relying on the theme to change all text automatically.
