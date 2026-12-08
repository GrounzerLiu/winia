# Icon component: API, implementation details, and unimplemented items

> Design goal: an icon component with multiple sources, animation, and controllable mirroring. Modelled on Compose `Icon`,
> but not copied — no icons are built in by default; supports SVG path / full SVG / image file /
> and variable font — four sources.

## 1. Design principles

- **No icons by default**: without a feature flag there is no built-in icon set (no font in the binary).
- **No in-house SVG parsing**: all SVG rendering goes through Skia's built-in `svg::Dom`.
  Bare path data (copied from fonts.google.com/icons) is wrapped into
  `<svg viewBox="0 0 24 24"><path d="..."/></svg>` before being handed to Dom.
- **tint by source**: `Tint::Auto` (default) = monochrome sources (SvgPath/Svg/Symbol)
  are tinted with the theme `on_surface`; File keeps its original colours. `.tint(color)` forces tinting, `.tint(None)` forces no tint.
- **autoMirror is an explicit property**: after `.auto_mirror(true)`, the icon is mirrored horizontally about its centre under an RTL layout direction;
  default false.
- **Variable axes are animatable**: `fill/grad/opsz/wght` accept a static value or `&State<f32>`/a closure,
  evaluated at render time — animation only redraws, it does not recompose.

## 2. API

```rust
// 1) Bare SVG path (copied from Google Fonts)
Icon::svg_path("M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z")
    .tint(theme.primary)          // Default Auto: monochrome sources tinted with on_surface
    .size(32.0)                   // Defaults to 24×24 (SvgPath/Symbol) or the source intrinsic size
    .build(ctx);

// 2) Full SVG string
Icon::svg("<svg viewBox='0 0 24 24'><path d='...'/></svg>").build(ctx);

// 3) Image file (png/jpg/webp/bmp/svg)
Icon::file("assets/logo.svg").size(48.0).build(ctx);

// 4) Variable font (--features material-symbols-outlined)
Icon::symbol(winia::icon::Outlined::FAVORITE)
    .fill(&fill_state)            // FILL 0..1 animation
    .wght(500.0)                  // 100..700
    .grad(25.0)                   // -50..200
    .opsz(32.0)                   // 20..48
    .build(ctx);

// RTL mirroring
Icon::svg_path(ARROW_BACK).auto_mirror(true).build(ctx);
```

Common chain methods: `tint` / `auto_mirror` / `size` / `content_description`
(resolved against the content colour; an undescribed icon publishes no semantics node) / `modifier` / the four axis methods (with the symbol features on).

## 3. Implementation details

### 3.1 Render pipeline

| Source | Decode | Draw |
|---|---|---|
| `SvgPath` | wrapped into a minimal SVG document → `svg::Dom` | offscreen raster → tint (SrcIn) → Fit centred |
| `Svg` | `svg::Dom` (viewBox is the intrinsic size) | same as above |
| `File` | by extension: svg → Dom; png/jpg/webp/bmp → `Image` | Dom same as above; bitmap `draw_image_rect` + tint |
| `Symbol` | `TextBlob` + `FontArguments` four axes | `draw_text_blob`, coloured by the Paint |

- `ModifierElement::DrawIcon` carries `IconSpec{source, tint, auto_mirror, axes}` and
  goes through the existing Skip/param_eq (dynamic axes compare equal, so animation does not trigger recomposition).
- Global caches: path decoding / file decoding are cached keyed by source; Symbol glyph blobs are cached by
  a bit-level `(symbol, size, fill, grad, opsz, wght)` key.
- Size: explicit `.size()` > source intrinsic size (SVG viewBox / bitmap pixels / Symbol 24)
  > fallback 24×24. An SVG without a viewBox is scaled to 24×24 (possibly stretched or distorted),
  so SVG documents/files are advised to carry a viewBox.

### 3.2 Variable font axes (official ranges)

| Axis | Range | Notes |
|---|---|---|
| FILL | 0..1 | 0 outlined / 1 filled |
| GRAD | -50..200 | low emphasis -25, high emphasis 200 |
| opsz | 20..48 | optical size, recommended to follow the icon size |
| wght | 100..700 | stroke weight |

Clamped to the ranges above before rendering (constants `FILL_RANGE` etc.).

### 3.3 Features

```toml
material-symbols-outlined = []   # Embedded Outlined font (~10MB) + 4207 codepoints
material-symbols-rounded  = []   # Rounded (~14MB)
material-symbols-sharp    = []   # Sharp (~8.6MB)
```

All off by default. Codepoint constants look like `winia::icon::Outlined::ADD` /
`Rounded::ARROW_BACK` / `Sharp::SEARCH` (4207 per theme).
The fonts and codepoint tables come from google/material-design-icons (Apache-2.0, see
`winia/src/icon/NOTICE`).

## 4. Differences from Compose / unimplemented

- No built-in default icons; Compose ships `Icons.Filled/Outlined/...` by default.
- Different sources: Compose uses `ImageVector`; this implementation uses SVG documents/files + font symbols.
- `autoMirror` is a global property rather than an AutoMirrored variant (opt-in).
- `contentDescription` publishes an `Image` semantics node; an icon without one stays out of the tree entirely, which is Compose's decorative case rather than "announced as empty".
- Variable-axis animation generates a new TextBlob every frame (cached, but a continuous animation keeps missing);
  offscreen rasterization / bitmap caching is possible later.
- The file cache does not watch mtime changes (the same path reuses the first decode result within the process).

## 6. IconButton (implemented)

Tracks the material3 `IconButton` family, see `winia/src/components/icon_button.rs`:

- Variants: `IconButton::new()` (standard) / `filled()` / `filled_tonal()` /
  `outlined()` (1px outline border by default).
- Defaults: a 40×40 round container inside a 48 dp minimum touch target (as in M3), a press
  ripple, a focus ring (theme `primary`, following the container's shape), and no response while
  disabled.
- Colours: `IconButtonColors` (container/content/disabled variants);
  `IconButtonDefaults` provides four default sets (standard: transparent container, on_surface;
  Filled: primary/on_primary; Tonal: secondary_container; Outlined: transparent container,
  on_surface_variant).
- **Content colour propagation**: new `WiniaTheme::content_color()` (counterpart of
  `LocalContentColor`) — IconButton wraps its content with `with_content_color`,
  and `Icon`'s `Tint::Auto` picks up the content colour provided by the container (e.g. in Filled the icon automatically
  gets on_primary).
- **Size variants**: `IconButtonSize` (XSmall 32 / Small 40 / Medium 56 /
  Large 96 / XLarge 136, set with `.size(...)`; `icon_size()` gives the suggested icon
  sizes 20/24/24/32/40, `outline_width()` gives the Outlined border width 1/1/1/2/3).
  Each step's container is the token's `ContainerHeight` (Small is **40**, equal to
  `SmallIconButtonTokens.ContainerHeight`); the 48dp touch target is **another layer**
  (`minimum_interactive_component_size`), the two are now separate — this used to say Small 48,
  which was the old behaviour that merged the two.
- Differences: the content colour defaults to the theme on_surface (Compose defaults to LocalContentColor);
  disabled container = OnSurface 10%, disabled content = OnSurface 38% (M3 token);
  hover/press visual feedback is provided by the ripple indication (M3's state layer also belongs to indication and
  is not part of the IconButtonColors four-colour model).
- The Outlined border = `OutlineVariant` (not outline), 38% alpha when disabled.
- Known boundary: `with_content_color` is a CompositionLocal and its change registers no dependency —
  if the outer content colour changes but IconButton's own parameters did not (Skip), the inner Icon will not
  re-resolve the tint; change the colour through IconButton's `colors()` parameter instead,
  (`colors` is registered into `ctx.changed`, so a parameter change recomposes).

### IconToggleButton (implemented)

Tracks material3's `IconToggleButton` family (`winia/src/components/icon_toggle_button.rs`):

- Constructors: `IconToggleButton::new(checked)` / `filled` / `filled_tonal` /
  `outlined`; `on_checked_change(|checked| ...)` fires with the INVERTED value.
- Six-colour model `IconToggleButtonColors` (container / content / disabled /
  checked_container / checked_content). Defaults, per the M3 14_1_0 tokens:
  Standard checked content = primary; Filled unchecked = SurfaceContainer /
  OnSurfaceVariant and checked = Primary / OnPrimary; FilledTonal unchecked =
  SecondaryContainer and checked = **Secondary / OnSecondary**; Outlined unchecked
  = transparent + OnSurfaceVariant and checked = **InverseSurface /
  InverseOnSurface**, with **no border** (`outlinedIconToggleButtonBorder` returns
  null when checked; the border colour is OutlineVariant).
- The content colour propagates exactly as IconButton's does, checked state included.
- Differences: the disabled container is OnSurface at 10%, the disabled content
  OnSurface at 38%.
- **A toggle morphs between THREE shapes, and the third one INVERTS the family.**
  Upstream's `IconToggleButtonShapes` is `(shape, pressedShape, checkedShape)` and
  `shapeByInteraction` picks pressed > checked > resting
  (`material3/IconButton.kt:1622-1638`). The default trio is

  | | token | value |
  | --- | --- | --- |
  | resting | `ContainerShapeRound` | `CornerFull` (circle) |
  | pressed | `PressedContainerShape` | `CornerSmall` 8 (XS/S) / `CornerMedium` 12 (M) / `CornerLarge` 16 (L/XL) |
  | checked | `SelectedContainerShapeRound` | `CornerMedium` 12 (XS/S) / `CornerLarge` 16 (M) / `CornerExtraLarge` 28 (L/XL) |

  So a default toggle rests as a circle, flattens while pressed, and becomes a rounded
  rectangle while CHECKED — and for the square family (`ContainerShapeSquare`) the
  checked token is `CornerFull` instead, i.e. it becomes a circle. The family is
  inverted on selection, which is the M3 Expressive behaviour.
  `IconButtonSize::selected_container_radius` is those tokens. Pinning an explicit `.shape()`
  skips the morph entirely (upstream's
  `isStatic` early-out).
- The morph runs on **`MotionSchemeKeyTokens.DefaultEffects`**, not a spatial spring:
  upstream comments the choice as intentional "to prevent any bounce in this component"
  (`IconButton.kt:1558-1568` for `IconButton`, the same note at `:1576-1586` for the
  toggle). `icon_button::shape_morph_spec()` is that spring, shared by both components.
- The **container and content colours fade** when `checked` changes
  (`SpringSpec::effects_default`, M3's `DefaultEffects`); enabled/disabled snaps
  instead, per Compose's rule that there is no animation between those two states.
- The **icon** does NOT fade on its own: `content` is a `FnOnce`, so the component
  never sees which glyph is being drawn, and material3 leaves this to the caller
  too. When the two states use different glyphs, wrap the icon in `Crossfade` —
  handing it the STATE (not an already-resolved value) is what gives each
  generation its own icon:

  ```rust
  IconToggleButton::new(checked)
      .on_checked_change({ clone!(checked); move |v| checked.update(|c| *c = v) })
      .build(ctx, |ctx| {
          Crossfade::new(checked.clone()).build(ctx, |ctx, on| {
              Icon::svg_path(if on { CHECK } else { STAR }).build(ctx);
          });
      });
  ```

## 5. Demo

```powershell
cargo run -p winia --example icon_demo
cargo run -p winia --example icon_demo --features material-symbols-outlined
```
