# Image Component: API, Implementation Details, and Unimplemented Items

> Goal: match Compose foundation `Image`, providing an equivalent declarative API on winia
> with matching layout/draw semantics.
> This document evolves with the implementation; update it whenever the API or behavior changes.

## 1. API Overview

### 1.1 Constructors

| Constructor | Compose equivalent | Description |
|---|---|---|
| `Image::new(source: IconSource)` | `Image(bitmap/painter)` | Reuses `IconSource` (unified decode cache) |
| `Image::file(path)` | `Image(ImageBitmap)` | Image file (png/jpg/jpeg/webp/bmp/svg, decoded by extension) |
| `Image::asset(path)` | `Image(ImageBitmap)` | Loaded via the app AssetBundle logical path |
| `Image::svg(data)` | `Image(ImageVector)` | SVG document string |

### 1.1.1 Density variants

Asset images may be supplied at multiple densities:

```text
assets/icons/logo.png       1x
assets/icons/logo@2x.png    2x
assets/icons/logo@3x.png    3x
assets/icons/2x/logo.png    2x
```

`Image::asset("assets/icons/logo.png")` selects the closest variant for the window density:
an exact match first, then the smallest density at or above the target, then the largest
available density. SVG assets are not density-selected. The decoded cache key includes the
selected density.

### 1.2 Chained Parameters

| Method | Compose counterpart | Description |
|---|---|---|
| `modifier(Modifier)` | `modifier` | Size overrides (size/fillMaxWidth etc.); unspecified dimensions fall back to intrinsic size |
| `content_scale(ContentScale)` | `contentScale` | Scale mode (default Fit) |
| `alignment(ImageAlignment)` | `alignment` | Content alignment within bounds (default Center; Start/End mirror with RTL) |
| `alpha(f32)` | `alpha` | Overall opacity (default 1.0; out-of-range values are clamped to 0..1) |
| `content_description(String)` | `contentDescription` | a11y description (winia has no semantics tree — reserved parameter; does not affect rendering) |

### 1.3 Value Types

- `ContentScale` (mirrors Compose `ContentScale`):
  - `None`: stretch to fill (aspect ratio not preserved);
  - `Fit`: fit entirely inside (default);
  - `Crop`: cover the bounds (overflow cropped);
  - `Inside`: preserve aspect ratio without exceeding the bounds (scales down, never up);
  - `FillWidth`: width fills, height scales proportionally (may overflow, cropped);
  - `FillHeight`: height fills, width scales proportionally (may overflow, cropped).
- `ImageAlignment` (mirrors the 9 Compose `Alignment` values):
  TopStart / TopCenter / TopEnd / CenterStart / Center / CenterEnd /
  BottomStart / BottomCenter / BottomEnd; Start/End mirror with the layout direction.

## 2. Implementation Details

### 2.1 Layout Semantics

- **Intrinsic-size layout**: leaf node measurement = intrinsic bitmap pixel size / SVG viewBox size,
  clamped by incoming constraints (same shape as Text measurement); modifier size/fillMax overrides.
- Layout size excludes padding insets (consistent with other leaves; added back in measurement).

### 2.2 Rendering

- Bitmap/SVG both go through `content_scale_rect` (scale + align, single source of truth) →
  sampling quality (`filterQuality`) → alpha → colorFilter.
- **clipToBounds**: when content exceeds the bounds (Crop/FillWidth/FillHeight proportional
  upscaling), clipping is decided geometrically (zero cost for Fit/Inside, which do not overflow) —
  aligned with Compose `clipToBounds()`; identical for bitmap and SVG.
- **colorFilter**: Tint (`color_filters::blend`, all 29 BlendMode values) / Matrix
  (`matrix_row_major`, clamping off — aligned with the Compose colorMatrix) / Lighting
  (`color_filters::lighting`). Bitmaps attach it directly to the paint; SVG goes through a saveLayer
  color filter (the layer merged with alpha).
- **filterQuality**: None (nearest neighbor) / Low (bilinear, default) / Medium (+nearest
  mipmap) / High (trilinear) → `SamplingOptions`.
- Drawn in the content area (padding insets — consistent with other leaf content).

### 2.3 Incremental Recomposition

- `ctx.changed(&self.source)`: a source change → re-measure; content_scale/alignment/
  alpha/color_filter/filter_quality only affect drawing (rendering runs in full every frame)
  and are not declared as changed.
- `ImageContent` participates in `param_eq` (full six-field comparison) and Debug.

## 3. Gaps vs. Compose foundation Image

- **`contentDescription`**: winia has no semantics tree (a framework-wide gap); the parameter is reserved.
- **Painter abstraction**: none (Compose's Painter interface); winia expresses it with `IconSource`.
- **Icon reuse**: `draw_icon`'s SVG tint is now expressed via `ColorFilter::Tint` (SrcIn)
  (behavior unchanged).

## 4. Maintenance Conventions

- New parameters: defaults go in the builder; draw-related parameters (scale/alignment/alpha/color_filter/
  filter_quality) declare no `changed`; add getter, unit tests, and this document in sync.
- When changing scale/crop semantics, keep "align with Compose `ContentScale`/`clipToBounds` first" as the priority.
- When adding `BlendMode`/`ColorFilter`/`FilterQuality` enum variants, update the `render.rs`
  mappings (`to_skia_blend_mode`/`to_skia_color_filter`/`sampling_options_for`) in sync.
