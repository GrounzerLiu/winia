# Divider component (material3-aligned)

> Branch: `divider` (split from v2)
> Reference: material3 `HorizontalDivider` / `VerticalDivider` (Compose androidx-main Divider.kt + M3 token v0_117)
> M3 spec: https://m3.material.io/components/divider/specs

## 1. API

```rust
// Horizontal divider (counterpart of HorizontalDivider: fillMaxWidth × thickness)
Divider::horizontal()
    .thickness(f32)                  // Thickness in dp, default 1 (DividerTokens.Thickness)
    .color(Color)                    // Defaults to OutlineVariant
    .modifier(Modifier)              // Add padding for the inset/middle-inset variants
    .build(ctx);

// Vertical divider (counterpart of VerticalDivider: thickness × fillMaxHeight)
Divider::vertical()...

// Constants
DIVIDER_THICKNESS: f32 = 1.0;   // Default thickness
DIVIDER_HAIRLINE: f32 = NAN;    // sentinel: one DEVICE pixel (Compose's Dp.Hairline)
```

## 2. Design notes (alignment items)

### 2.1 Token（DividerTokens）

- **Color** = `OutlineVariant` (light ≈ #CAC4D0 / dark ≈ #49454F)
- **Thickness** = 1dp

### 2.2 Dimensions (M3 Measurements)

| Variant | Value | Implementation |
| --- | --- | --- |
| Full-width | 100% | Default (fillMaxWidth) |
| Inset | 16dp left / 0dp right | `.modifier(padding_start(16.0))` |
| Middle-inset | 16dp on both sides | `.modifier(padding_horizontal(16.0))` |
| Spacing to supporting-text | 4dp | User layout |

The component itself has no built-in inset parameter (same as Compose — only the modifier supports it).

### 2.4 Known framework limitations

- **CustomDraw uses the node rect**: winia's `Modifier::draw()` closure receives the node rect (including
  the padding area) and is not padding-aware. The Divider component internally reads `get_padding_sides()` and insets
  the drawing rect (aligned with DrawIcon semantics) — the user modifier's padding (inset/middle-inset)
  therefore takes effect correctly;
- **VerticalDivider collapses in a Row without height**: when the Row height is content-driven (no fixed height),
  `fill_max_height` is skipped because the parent constraint is unbounded and the height becomes 0. Give an explicit height
  (`.modifier(Modifier::new().height(20.0))`) to align with sibling text — Compose likewise relies on
  the parent container having a definite height.
- **The hairline's device-row snapping assumes an axis-aligned transform**: `draw_divider_line` snaps using
  the `scale_x/scale_y` and `translate_x/y` of `canvas.local_to_device_as_3x3()`
  (`divider.rs:247-252`), correct under scale+translate; winia also has `rotation_z/x/y`
  (`modifier.rs:1666`, `:1684`); after rotation the "device row" is no longer parallel to the local y axis and the snap lands on the wrong
  axis (up to half a pixel off). The fractional-translation case is already covered by three tests (`:527`, `:555`, `:587`),
  rotation is not.

### 2.3 Drawing

- The line is stroked on the canvas, centred on the thickness (`y = thickness / 2`), which
  keeps a real thickness's stroke inside its own box at any density;
- `DIVIDER_HAIRLINE` (the NaN sentinel, or an explicit 0) strokes with width 0 — Skia's DEVICE
  hairline, one pixel whatever the canvas transform. That is Compose's mechanism too: the
  current `HorizontalDivider` strokes with `thickness.toPx()`, and `Dp.Hairline` is `Dp(0f)`.
  It is centred on a device ROW rather than on the node's edge, so it is fully covered instead
  of split across two rows at half alpha, and that centring is snapped to the row its ideal
  position falls in — in DEVICE space, so a fractional canvas translation (an overlay at a
  fractional position, a layer mid-slide) is accounted for. This makes winia's hairline
  CRISPER than Compose's, which draws on the box's edge and does not snap; it is not parity and
  is not claimed as such.
- DEVIATION: a hairline occupies ONE LOGICAL px of layout. Compose asks for
  `height(Dp.Hairline)` — zero height — and paints anyway, because its `Canvas` is not gated on
  the element having size; winia's `render_pass1` returns early for `w <= 0.0 || h <= 0.0`, so a
  zero-height divider paints NOTHING (measured). One logical px is the smallest extent that
  still draws.
- `DividerNode` named draw node (exp/divider-node migration; formerly two anonymous `.draw` closures,
  `pub(crate)`): `{vertical/thickness/color/pad_s/pad_t/pad_e/pad_b}` —
  the padding inset is decoupled into four static f32s (a `get_padding_sides()` snapshot at build time;
  inset variants are static values, dynamic padding is snapshotted once; storing the Modifier in the node would drag in Debug/key issues);
  `node_key` runs `to_bits` on every parameter (equal payload gives equal keys, NaN included).
  **The Skip decision reads `Modifier::param_eq`** (`modifier.rs:3397-3412`: node tracks compare by
  the `node_key_of` string, elements by value), and `build` lets the sentinel feed only the **drawing** thickness while the layout thickness stays
  1.0 (`divider.rs:108`), so a hairline's whole chain compares **equal** across two instances and the group Skips as usual.
  A former comment (and one audit round) claimed "hairlines gain nothing from Skip" — that mistook the
  `PartialEq` of `ctx.changed` for the decision path — `build` discards `changed`'s return value (`:90-92`); it decides
  nothing. The real trap is elsewhere: if NaN is also used as a **layout** size (`Size{height: Static(NaN)}`),
  `NaN != NaN` in the element comparison makes the chain unequal to itself, and only then does Skip fail.
  `a_hairline_dividers_chain_compares_equal_so_it_can_skip` pins both the positive and the negative case.

## 3. Differences from Compose

- Compose's old `Divider` name is deprecated and renamed to `HorizontalDivider`; winia uses
  the `Divider::horizontal()/vertical()` twin constructors (no legacy baggage).
- `Dp.Hairline` is expressed in winia as the `f32::NAN` sentinel — `Divider::thickness` takes an `f32`, so the sentinel rides in the thickness rather than in a `Dp` (winia has one; it is in the prelude).
- **Negative thickness silently becomes a hairline**: the check at `divider.rs:108` and `:208` is "NaN or <= 0", so
  `.thickness(-2.0)` neither errors nor draws a 2-logical-px line — it draws a hairline. Compose's `Dp` refuses
  negative values for `height`/`width` (it throws at construction); winia chooses to be lenient. This doc entry previously mentioned only 0
  and the sentinel, not negatives.
- No accessibility semantics (not covered by winia's semantics system, same as the other components).

## 4. Running and testing

```bash
cargo run -p winia --example divider_demo
cargo test -p winia --lib components::divider
```

Test coverage: defaults (1dp/OutlineVariant), horizontal/vertical pixel rendering, custom color+thickness,
single-pixel Hairline, padding inset, a Hairline chain comparing equal (Skippable, including the NaN-layout-size counterexample);
DrawNode migration: full node_key coverage (including Hairline NaN semantics), dual-path pixel comparison
(horizontal line padding inset + vertical line byte-for-byte).
