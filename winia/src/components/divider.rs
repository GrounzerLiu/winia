//! Divider component — mirrors material3 `HorizontalDivider` / `VerticalDivider`
//! (Compose material3 Divider.kt + M3 token v0_117)
//!
//! M3 implementation notes (alignment items):
//! - **Two forms**: horizontal (fillMaxWidth × thickness) and vertical (thickness × fillMaxHeight);
//!   the old `Divider` name was deprecated in Compose and renamed to HorizontalDivider — winia provides
//!   both `Divider::horizontal()` / `Divider::vertical()` constructors (no deprecated legacy baggage);
//! - **Thickness**: 1dp by default (`DividerTokens.Thickness`); the `DIVIDER_HAIRLINE` sentinel
//!   renders as one DEVICE pixel at any density (Compose's `Dp.Hairline` — see
//!   `draw_divider_line` for the mechanism and the one deviation);
//! - **Color**: default OutlineVariant (`DividerTokens.Color = ColorSchemeKeyTokens.OutlineVariant`);
//! - **Drawing**: drawLine in the Canvas is centred on the thickness (start/end y = thickness/2 — the stroke centre
//!   aligns with the container centre line, avoiding sub-pixel offset);
//! - **M3 size variants** (full-width / inset 16dp / middle-inset 16dp) are done via the user modifier
//!   padding — the component itself only draws a full-width/full-height line, same as Compose (no built-in inset parameter).
//!
//! Architecture: same as Slider/ProgressIndicators — custom Canvas drawing via `Modifier::draw()`, no interaction.

use crate::composable;
use crate::graphics::Color;
use crate::layout::BoxLayout;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::theme::{ThemeColors, WiniaTheme};

/// Default thickness (`DividerTokens.Thickness = 1dp`)
pub const DIVIDER_THICKNESS: f32 = 1.0;
/// Sentinel value: renders as one DEVICE pixel (mirrors Compose `Dp.Hairline`) — a single-pixel line at any DPI
/// Sentinel thickness: one DEVICE pixel at any density (Compose's `Dp.Hairline`, which is
/// `Dp(0f)`). The layout still reserves one logical px — see `build` for why it cannot be
/// zero here. An explicit `thickness(0.0)` means the same thing.
pub const DIVIDER_HAIRLINE: f32 = f32::NAN;

/// Default values (mirrors Compose `DividerDefaults`)
pub struct DividerDefaults;

impl DividerDefaults {
    /// Default thickness (`DividerTokens.Thickness = 1dp`)
    pub fn thickness() -> f32 {
        DIVIDER_THICKNESS
    }
    /// Default color (`DividerTokens.Color = OutlineVariant`)
    pub fn color(theme: &ThemeColors) -> Color {
        theme.outline_variant
    }
}

/// Divider (mirrors Compose `HorizontalDivider` / `VerticalDivider`)
///
/// `Divider::horizontal()`: fillMaxWidth × thickness; `Divider::vertical()`: thickness × fillMaxHeight.
/// User modifiers can override the size / add padding to implement the M3 inset/middle-inset variants.
#[derive(Clone)]
pub struct Divider {
    vertical: bool,
    thickness: f32,
    modifier: Modifier,
    color: Option<Color>,
}

impl Divider {
    /// Horizontal divider (mirrors `HorizontalDivider`)
    pub fn horizontal() -> Self {
        Self {
            vertical: false,
            thickness: DIVIDER_THICKNESS,
            modifier: Modifier::new(),
            color: None,
        }
    }

    /// Vertical divider (mirrors `VerticalDivider`)
    pub fn vertical() -> Self {
        Self {
            vertical: true,
            thickness: DIVIDER_THICKNESS,
            modifier: Modifier::new(),
            color: None,
        }
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    /// Line thickness in logical px; `DIVIDER_HAIRLINE` (or 0) is a one-device-pixel hairline.
    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = thickness;
        self
    }

    /// Color (default OutlineVariant)
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.vertical);
        ctx.changed(&self.thickness);
        ctx.changed(&self.color);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let color = self.color.unwrap_or_else(|| DividerDefaults::color(&theme));
        let vertical = self.vertical;
        let thickness = self.thickness;
        // Layout thickness for the hairline sentinel (and an explicit 0): one LOGICAL px.
        //
        // Compose's current `HorizontalDivider` asks for `height(Dp.Hairline)` — zero height,
        // `Dp.Hairline` being `Dp(0f)` — and paints its line anyway, because its `Canvas` is
        // not gated on the element having size. winia's renderer is: `render_pass1` returns
        // early for `w <= 0.0 || h <= 0.0`, so a zero-height divider paints NOTHING at all
        // (measured). Reserving one logical px is the smallest extent that still draws, and
        // the line itself is one DEVICE px at any density (see `draw_divider_line`), so this
        // is the only part that differs from Compose: a hairline occupies 1 logical px here
        // where Compose gives it none.
        let layout_thickness = if thickness.is_nan() || thickness <= 0.0 {
            1.0
        } else {
            thickness
        };

        // Framework CustomDraw receives the NODE rect (padding not applied);
        // user modifier padding (M3 inset/middle-inset variants) shrinks the content
        // area. Snapshot padding here into plain f32 (evaluated at build time — Divider's
        // inset padding is a static value; dynamic padding (Dimension::Dynamic) is snapshotted once,
        // later changes do not update the drawing. Static value changes are compared exactly via param_eq → Enter rebuilds and recomputes.
        // storing the Modifier in the node would involve Debug/key, so it is decoupled into four f32s).
        let (pad_s, pad_t, pad_e, pad_b) = self.modifier.get_padding_sides();
        let m = if vertical {
            Modifier::new()
                .fill_max_height()
                .width(layout_thickness)
                .draw_node(DividerNode {
                    vertical: true,
                    thickness,
                    color,
                    pad_s,
                    pad_t,
                    pad_e,
                    pad_b,
                })
        } else {
            Modifier::new()
                .fill_max_width()
                .height(layout_thickness)
                .draw_node(DividerNode {
                    vertical: false,
                    thickness,
                    color,
                    pad_s,
                    pad_t,
                    pad_e,
                    pad_b,
                })
        };

        let m = m.then(self.modifier);
        match ctx.start_restartable_group(key, m, BoxLayout::new()) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {}
        }
        ctx.end_restartable_group();
    }
}

/// Divider draw node (migrated from exp/divider-node: the original `.draw` anonymous closures ×2).
///
/// Copies the `SliderTrackNode` shape: a named struct + `DrawNode`, reusing
/// `draw_divider_line` inside `draw`. The padding inset is decoupled into four static f32s (snapshotted via
/// `get_padding_sides()` at build time — the M3 inset variant is a static value; dynamic padding is snapshotted once,
/// and not stored — storing the Modifier in the node would involve Debug/key).
/// `thickness` may be `DIVIDER_HAIRLINE` (NaN) — under `to_bits`, NaN==NaN always holds
/// (`to_bits` compares bitwise, so equal NaN payloads are equal; under `changed`'s `PartialEq`,
/// NaN != NaN is always dirty — the two have different semantics, see the comments).
#[derive(Debug)]
pub(crate) struct DividerNode {
    pub(crate) vertical: bool,
    pub(crate) thickness: f32,
    pub(crate) color: Color,
    pub(crate) pad_s: f32,
    pub(crate) pad_t: f32,
    pub(crate) pad_e: f32,
    pub(crate) pad_b: f32,
}

impl crate::modifier::DrawNode for DividerNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        let inner = skia_safe::Rect::new(
            rect.left + self.pad_s,
            rect.top + self.pad_t,
            rect.right - self.pad_e,
            rect.bottom - self.pad_b,
        );
        draw_divider_line(canvas, inner, self.vertical, self.thickness, self.color);
    }
    fn node_key(&self) -> String {
        format!(
            "divider:{}:{}:{:?}:{}:{}:{}:{}",
            self.vertical,
            self.thickness.to_bits(),
            self.color,
            self.pad_s.to_bits(),
            self.pad_t.to_bits(),
            self.pad_e.to_bits(),
            self.pad_b.to_bits(),
        )
    }
}

/// Draw the line: `thickness` in logical px, or a DEVICE hairline for the sentinel / 0.
///
/// The hairline strokes with width 0, which Skia draws as one pixel whatever the canvas
/// transform — the same mechanism as Compose's `HorizontalDivider`, which strokes with
/// `thickness.toPx()` and whose `Dp.Hairline` is `Dp(0f)`. A logical 1px stroke instead (what
/// this did) is `density` device px wide, so at 1.5x it covered one full row plus half of the
/// next and the "one physical pixel at any DPI" claim in the docs was false.
pub(crate) fn draw_divider_line(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    vertical: bool,
    thickness: f32,
    color: Color,
) {
    // Anything at or below zero is the hairline (the sentinel is `f32::NAN`, and a negative
    // thickness has no meaning as an extent); a real thickness is stroked at that width.
    let px = if thickness.is_nan() || thickness <= 0.0 {
        0.0
    } else {
        thickness
    };
    let mut paint = skia_safe::Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(px);
    paint.set_color(skia_color(color));
    if px > 0.0 {
        // A real thickness is centred on itself (`thickness / 2`), which keeps the stroke
        // inside its own box; the box scales with the canvas, so nothing needs snapping.
        if vertical {
            let cx = rect.left + px / 2.0;
            canvas.draw_line(
                skia_safe::Point::new(cx, rect.top),
                skia_safe::Point::new(cx, rect.bottom),
                &paint,
            );
        } else {
            let cy = rect.top + px / 2.0;
            canvas.draw_line(
                skia_safe::Point::new(rect.left, cy),
                skia_safe::Point::new(rect.right, cy),
                &paint,
            );
        }
        return;
    }
    // The hairline. A device hairline covers half a pixel either side of the point it is
    // centred on, so centring it on the node's edge — Compose's `thickness.toPx() / 2` with a
    // zero thickness — splits it across two rows at 50 % each. Snap it to the middle of the
    // device row its ideal centre falls in instead, and it is one fully covered pixel.
    //
    // The snap has to happen in DEVICE space: the local origin is not the device origin once
    // the canvas is translated, and a fractional translation (an overlay placed at a
    // fractional position, a graphics layer mid-slide) puts the line back off-grid. The
    // residual is carried back into local units, so this is at most half a device pixel from
    // the ideal position — and exactly the ideal position when the translation is integral.
    //
    // Below a scale of 0.5 the divider's one-logical-px box is itself sub-pixel and the snapped
    // row falls outside it; no snap choice fixes that, and desktop scale factors are >= 1.
    let m = canvas.local_to_device_as_3x3();
    let snap = |centre_local: f32, scale: f32, translate_device: f32| -> f32 {
        let scale = scale.abs().max(f32::EPSILON);
        let device = centre_local * scale + translate_device;
        centre_local + (device.floor() + 0.5 - device) / scale
    };
    if vertical {
        let half = 0.5 / m.scale_x().abs().max(f32::EPSILON);
        let cx = snap(rect.left + half, m.scale_x(), m.translate_x());
        canvas.draw_line(
            skia_safe::Point::new(cx, rect.top),
            skia_safe::Point::new(cx, rect.bottom),
            &paint,
        );
    } else {
        let half = 0.5 / m.scale_y().abs().max(f32::EPSILON);
        let cy = snap(rect.top + half, m.scale_y(), m.translate_y());
        canvas.draw_line(
            skia_safe::Point::new(rect.left, cy),
            skia_safe::Point::new(rect.right, cy),
            &paint,
        );
    }
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Constraints;
    use crate::runtime::composer::Composer;

    // ── Default values ──
    #[test]
    fn defaults_match_compose() {
        let theme = ThemeColors::light_from_seed(0x6750A4);
        // Thickness = 1dp
        assert_eq!(DividerDefaults::thickness(), 1.0);
        // Color = OutlineVariant
        assert_eq!(DividerDefaults::color(&theme), theme.outline_variant);
    }

    // ── Pixel tests: horizontal/vertical rendering ──
    fn render_divider(build: impl FnOnce(&mut ComposeCtx)) -> (Vec<[u8; 4]>, usize) {
        use skia_safe::{Color as SkColor, surfaces};
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let mut composer = Composer::new();
        let scene = |ctx: &mut ComposeCtx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| build(ctx));
        };
        composer.compose(scene);
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        let mut surface = surfaces::raster_n32_premul((300, 300)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(SkColor::WHITE);
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        crate::render::render(nodes, root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        (px.to_vec(), pm.width() as usize)
    }

    /// Render the divider through the tree with the canvas scaled the way the app scales it for
    /// HiDPI (`canvas.scale(scale_factor)`) and translated by `translate` DEVICE px, which is
    /// what an overlay at a fractional position or a graphics layer mid-slide does.
    fn render_divider_transformed(
        scale: f32,
        translate: (f32, f32),
        build: impl FnOnce(&mut ComposeCtx),
    ) -> (Vec<[u8; 4]>, usize) {
        use skia_safe::{Color as SkColor, surfaces};
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let mut composer = Composer::new();
        let scene = |ctx: &mut ComposeCtx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| build(ctx));
        };
        composer.compose(scene);
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        let side = (300.0 * scale) as i32;
        let mut surface = surfaces::raster_n32_premul((side, side)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(SkColor::WHITE);
        // The order the app uses for an overlay: `render_overlays` runs on the DEVICE context
        // (the tree's `canvas.scale` has been restored) and translates by device px itself
        // before scaling the overlay's content up from logical units.
        canvas.translate(translate);
        canvas.scale((scale, scale));
        let root = composer.layout_root_idx().expect("root");
        crate::render::render(composer.arena_nodes(), root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        (px.to_vec(), pm.width() as usize)
    }

    fn render_divider_scaled(
        scale: f32,
        build: impl FnOnce(&mut ComposeCtx),
    ) -> (Vec<[u8; 4]>, usize) {
        render_divider_transformed(scale, (0.0, 0.0), build)
    }

    fn px_at(buf: &[[u8; 4]], w: usize, x: usize, y: usize) -> [u8; 4] {
        let p = buf[y * w + x];
        [p[2], p[1], p[0], p[3]]
    }

    fn color_eq(c: Color, px: [u8; 4], tol: u8) -> bool {
        (c.r as i16 - px[0] as i16).abs() <= tol as i16
            && (c.g as i16 - px[1] as i16).abs() <= tol as i16
            && (c.b as i16 - px[2] as i16).abs() <= tol as i16
            && (c.a as i16 - px[3] as i16).abs() <= tol as i16
    }

    #[test]
    fn horizontal_divider_pixels() {
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let color = DividerDefaults::color(&theme);
        let (buf, w) = render_divider(|ctx| {
            Divider::horizontal().build(ctx);
        });
        // fillMaxWidth → the line spans the entire width; height 1dp → at y≈0 (BoxLayout default alignment)
        // scanning the first row (y=0), the entire row should be the divider color
        let mut found = 0;
        for x in 0..w {
            if color_eq(color, px_at(&buf, w, x, 0), 6) {
                found += 1;
            }
        }
        assert!(
            found > w * 9 / 10,
            "水平分隔线应横跨 90%+ 宽度，found={found}/{w}"
        );
    }
    #[test]
    fn vertical_divider_pixels() {
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let color = DividerDefaults::color(&theme);
        let (buf, w) = render_divider(|ctx| {
            Divider::vertical().build(ctx);
        });
        // fillMaxHeight → the line spans the entire height; width 1dp → at x≈0
        let mut found = 0;
        for y in 0..300 {
            if color_eq(color, px_at(&buf, w, 0, y), 6) {
                found += 1;
            }
        }
        assert!(found > 270, "垂直分隔线应纵贯 90%+ 高度，found={found}");
    }

    #[test]
    fn custom_color_and_thickness() {
        // Custom color + 3dp thickness: the line should appear on rows y=0..3
        let custom = Color::from_argb(255, 255, 0, 0);
        let (buf, w) = render_divider(|ctx| {
            Divider::horizontal()
                .thickness(3.0)
                .color(custom)
                .build(ctx);
        });
        let mut rows = 0;
        for y in 0..3 {
            if color_eq(custom, px_at(&buf, w, 10, y), 6) {
                rows += 1;
            }
        }
        assert!(rows >= 2, "3dp 厚度线应占 2-3 行，rows={rows}");
        // there should be no color below
        assert!(
            !color_eq(custom, px_at(&buf, w, 10, 10), 6),
            "3dp 线不应延伸到 y=10"
        );
    }

    #[test]
    fn hairline_renders_single_pixel() {
        // DIVIDER_HAIRLINE at density 1.0: the same single row as before the device-hairline
        // change, and fully covered (see the multi-scale test for the HiDPI case).
        let custom = Color::from_argb(255, 0, 0, 255);
        let (buf, w) = render_divider(|ctx| {
            Divider::horizontal()
                .thickness(DIVIDER_HAIRLINE)
                .color(custom)
                .build(ctx);
        });
        let mut rows = 0;
        for y in 0..5 {
            if color_eq(custom, px_at(&buf, w, 10, y), 6) {
                rows += 1;
            }
        }
        assert_eq!(rows, 1, "Hairline 应只占 1 行，rows={rows}");
    }

    #[test]
    fn padding_insets_divider_line() {
        // M3 inset variant: modifier padding should inset the drawing (a workaround: CustomDraw gets the node rect)
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let color = DividerDefaults::color(&theme);
        let (buf, w) = render_divider(|ctx| {
            Divider::horizontal()
                .modifier(Modifier::new().padding_start(20.0))
                .build(ctx);
        });
        // the line should start at x=20 (not appear at x<20)
        let mut early = 0;
        for x in 0..15 {
            if color_eq(color, px_at(&buf, w, x, 0), 6) {
                early += 1;
            }
        }
        assert_eq!(
            early, 0,
            "padding_start(20) 后 x<15 不应有线，early={early}"
        );
        // the line should appear at x>=20
        let mut later = 0;
        for x in 22..40 {
            if color_eq(color, px_at(&buf, w, x, 0), 6) {
                later += 1;
            }
        }
        assert!(later > 0, "padding_start(20) 后线应从 x=20 开始");
    }

    // ── DividerNode migration (exp/divider-node) ──
    #[test]
    fn divider_node_key_covers_all_static_params() {
        use crate::modifier::DrawNode;
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let color = DividerDefaults::color(&theme);
        let mk = |vertical: bool, thickness: f32, color: Color, pad_s: f32| DividerNode {
            vertical,
            thickness,
            color,
            pad_s,
            pad_t: 0.0,
            pad_e: 0.0,
            pad_b: 0.0,
        };
        let base = mk(false, 1.0, color, 0.0);
        assert_eq!(base.node_key(), mk(false, 1.0, color, 0.0).node_key());
        assert_ne!(
            base.node_key(),
            mk(true, 1.0, color, 0.0).node_key(),
            "vertical 应进 key"
        );
        assert_ne!(
            base.node_key(),
            mk(false, 2.0, color, 0.0).node_key(),
            "thickness 应进 key"
        );
        let other = Color::from_argb(255, 1, 2, 3);
        assert_ne!(
            base.node_key(),
            mk(false, 1.0, other, 0.0).node_key(),
            "color 应进 key"
        );
        assert_ne!(
            base.node_key(),
            mk(false, 1.0, color, 20.0).node_key(),
            "pad_s 应进 key"
        );
        // Hairline (NaN): same-payload NaN → to_bits equal → key equal.
        // This IS the skip decision's input for this node: `Modifier::param_eq` compares the node track by
        // `node_key_of` (`modifier.rs:3397-3412`), so a hairline divider's key is stable and the group can
        // skip. The NaN only defeats `ctx.changed`'s own `PartialEq` — and `build` discards that return value,
        // so it decides nothing here.
        let h1 = mk(false, DIVIDER_HAIRLINE, color, 0.0);
        let h2 = mk(false, DIVIDER_HAIRLINE, color, 0.0);
        assert_eq!(
            h1.node_key(),
            h2.node_key(),
            "同 Hairline key 应相等（to_bits 按位比）"
        );
        assert_ne!(base.node_key(), h1.node_key(), "Hairline 与 1.0 key 应不等");
    }

    /// The chain a hairline divider builds compares EQUAL across two instances, which is what the group's
    /// Skip decision reads (`Modifier::param_eq`, `modifier.rs:3397-3412`: the node track by `node_key_of`,
    /// the elements by value). Two things make that work, and the second assertion shows what would break it:
    ///
    /// - `build` keeps the sentinel OUT of the layout extent (`layout_thickness` is 1.0 for a hairline,
    ///   `divider.rs:108`) and puts NaN only in the draw node, whose key is `to_bits()`-based and therefore
    ///   bitwise stable;
    /// - the elements of the chain are compared by value, and a `Size` holding NaN would compare unequal to
    ///   itself (`size_value_eq`, `modifier.rs:3581-3590`: `Static(a) == Static(b)` with `NaN != NaN`), so a
    ///   NaN in the LAYOUT extent would cost the group its skip — the shape the first version of this test
    ///   accidentally built.
    #[test]
    fn a_hairline_dividers_chain_compares_equal_so_it_can_skip() {
        use crate::modifier::{DrawNode, Modifier};
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let color = DividerDefaults::color(&theme);
        // `layout` mirrors `build`'s `layout_thickness`, `paint` the thickness the node draws with.
        let chain = |layout: f32, paint: f32| -> Modifier {
            Modifier::new()
                .fill_max_width()
                .height(layout)
                .draw_node(DividerNode {
                    vertical: false,
                    thickness: paint,
                    color,
                    pad_s: 0.0,
                    pad_t: 0.0,
                    pad_e: 0.0,
                    pad_b: 0.0,
                })
        };
        assert!(
            chain(1.0, DIVIDER_HAIRLINE).param_eq(&chain(1.0, DIVIDER_HAIRLINE)),
            "the hairline chain `build` produces must compare equal, or its group can never skip"
        );
        assert!(
            chain(DIVIDER_THICKNESS, DIVIDER_THICKNESS)
                .param_eq(&chain(DIVIDER_THICKNESS, DIVIDER_THICKNESS)),
            "and a 1 dp divider's, for the same reason"
        );
        assert!(
            !chain(1.0, DIVIDER_HAIRLINE).param_eq(&chain(DIVIDER_THICKNESS, DIVIDER_THICKNESS)),
            "the hairline and a real thickness are different nodes"
        );
        // The trap, asserted so nobody reintroduces it: NaN as the LAYOUT extent is not bitwise-compared by
        // the element track.
        assert!(
            !chain(DIVIDER_HAIRLINE, DIVIDER_HAIRLINE)
                .param_eq(&chain(DIVIDER_HAIRLINE, DIVIDER_HAIRLINE)),
            "a NaN height in the chain compares unequal to itself through the Size element"
        );
    }

    #[test]
    fn divider_node_renders_identical_to_enum_draw() {
        // True dual-path comparison: same params, one path via draw_node(DividerNode), one via the old `.draw` anonymous closure
        // (the pre-migration build side replicated line by line, including the padding inset), same 300×300 surface
        // byte-for-byte assert_eq.
        let theme = ThemeColors::light_from_seed(0x6750A4);
        let color = DividerDefaults::color(&theme);
        let render_with = |modifier: Modifier| {
            let mut composer = Composer::new();
            let scene = |ctx: &mut ComposeCtx| {
                WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                    let key = ctx.next_key();
                    ctx.start_leaf(key, modifier.clone());
                    ctx.end_node();
                });
            };
            composer.compose(scene);
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
            let mut surface = skia_safe::surfaces::raster_n32_premul((300, 300)).unwrap();
            let canvas = surface.canvas();
            canvas.clear(skia_safe::Color::WHITE);
            let root = composer.layout_root_idx().expect("root");
            let nodes = composer.arena_nodes();
            crate::render::render(nodes, root, canvas);
            let pm = surface.peek_pixels().expect("pixmap");
            pm.pixels::<[u8; 4]>().expect("pixels").to_vec()
        };
        // horizontal line + padding_start(20) inset scenario
        let node_mod = Modifier::new()
            .fill_max_width()
            .height(1.0)
            .draw_node(DividerNode {
                vertical: false,
                thickness: 1.0,
                color,
                pad_s: 20.0,
                pad_t: 0.0,
                pad_e: 0.0,
                pad_b: 0.0,
            });
        let enum_mod = Modifier::new()
            .fill_max_width()
            .height(1.0)
            .draw(move |canvas, rect| {
                let inner =
                    skia_safe::Rect::new(rect.left + 20.0, rect.top, rect.right, rect.bottom);
                draw_divider_line(canvas, inner, false, 1.0, color);
            });
        let px_node = render_with(node_mod);
        let px_enum = render_with(enum_mod);
        assert_eq!(px_node.len(), 300 * 300);
        assert_eq!(
            px_node, px_enum,
            "node 路与旧 draw 路必须逐字节一致（含 padding 内缩）"
        );
        // vertical line comparison
        let node_v = Modifier::new()
            .fill_max_height()
            .width(2.0)
            .draw_node(DividerNode {
                vertical: true,
                thickness: 2.0,
                color,
                pad_s: 0.0,
                pad_t: 0.0,
                pad_e: 0.0,
                pad_b: 0.0,
            });
        let enum_v = Modifier::new()
            .fill_max_height()
            .width(2.0)
            .draw(move |canvas, rect| {
                draw_divider_line(canvas, rect, true, 2.0, color);
            });
        assert_eq!(
            render_with(node_v),
            render_with(enum_v),
            "垂直线双路必须一致"
        );
    }

    #[test]
    fn hairline_is_one_device_pixel_under_a_fractional_translation() {
        // The snap has to happen in DEVICE space. An overlay at a fractional position, or a
        // graphics layer mid-slide, translates the canvas by a fraction of a device pixel; a
        // snap that assumed the local origin were the device origin would put the line back
        // across two rows, which is the smear the hairline exists to avoid.
        let custom = Color::from_argb(255, 0, 0, 255);
        for translate in [0.0f32, 0.25, 0.4, 0.75] {
            let (buf, w) = render_divider_transformed(1.5, (0.0, translate), |ctx| {
                Divider::horizontal()
                    .thickness(DIVIDER_HAIRLINE)
                    .color(custom)
                    .build(ctx);
            });
            // The ideal centre in device px, and the row it falls in.
            let ideal = (0.0 + 0.5 / 1.5) * 1.5 + translate;
            let row = ideal.floor() as usize;
            let x = 60usize;
            let touched: Vec<usize> = (0..8)
                .filter(|y| px_at(&buf, w, x, *y) != [255, 255, 255, 255])
                .collect();
            assert_eq!(
                touched,
                vec![row],
                "translate {translate}: one device row, at the row the line falls in"
            );
            assert!(
                color_eq(custom, px_at(&buf, w, x, row), 2),
                "translate {translate}: fully covered, not split across two rows"
            );
        }
    }

    #[test]
    fn hairline_is_one_device_pixel_vertically() {
        // The vertical branch is where an axis swap (`scale_y` for `scale_x`, `rect.top` for
        // `rect.left`) would ship unnoticed: every other divider test uses a real thickness,
        // where the snap is inactive.
        let custom = Color::from_argb(255, 0, 0, 255);
        for scale in [1.0f32, 1.5, 2.0] {
            let (buf, w) = render_divider_scaled(scale, |ctx| {
                Divider::vertical()
                    .thickness(DIVIDER_HAIRLINE)
                    .color(custom)
                    .modifier(Modifier::new().padding_start(7.3))
                    .build(ctx);
            });
            let ideal = (7.3 + 0.5 / scale) * scale;
            let column = ideal.floor() as usize;
            let y = (40.0 * scale) as usize;
            let touched: Vec<usize> = (0..(12.0 * scale) as usize)
                .filter(|x| px_at(&buf, w, *x, y) != [255, 255, 255, 255])
                .collect();
            assert_eq!(
                touched,
                vec![column],
                "scale {scale}: one device COLUMN for a vertical hairline"
            );
            assert!(
                color_eq(custom, px_at(&buf, w, column, y), 2),
                "scale {scale}: fully covered"
            );
        }
    }

    #[test]
    fn hairline_is_one_device_pixel_at_any_density_and_position() {
        // Compose's promise for `Dp.Hairline`: "a single pixel divider regardless of screen
        // density". winia renders under `canvas.scale(scale_factor)`, and the old code stroked
        // with a LOGICAL 1px width, so at 1.5x it covered a full device row plus half of the
        // next (measured (0,0,255) then (127,127,255)) — one and a half pixels, and the claim
        // in the docs was false. It is a Skia device hairline now (stroke width 0, which is one
        // pixel whatever the transform), centred on a device row so it is fully covered.
        //
        // The fractional position is the part that needs the snap: a device pixel of layout
        // lands anywhere inside a device pixel of the screen, and an un-snapped hairline
        // straddles two rows at partial alpha again.
        let custom = Color::from_argb(255, 0, 0, 255);
        for scale in [1.0f32, 1.5, 2.0] {
            for padding_top in [0.0f32, 7.3] {
                let (buf, w) = render_divider_scaled(scale, |ctx| {
                    Divider::horizontal()
                        .thickness(DIVIDER_HAIRLINE)
                        .color(custom)
                        .modifier(Modifier::new().padding_top(padding_top))
                        .build(ctx);
                });
                // The row the line's ideal centre falls in: half a device pixel into the row at
                // the divider's own top edge (the stroke is centred there).
                let ideal_device = (padding_top + 0.5 / scale) * scale;
                let row = ideal_device.floor() as usize;
                let x = (40.0 * scale) as usize;
                let touched: Vec<usize> = (0..(12.0 * scale) as usize)
                    .filter(|y| px_at(&buf, w, x, *y) != [255, 255, 255, 255])
                    .collect();
                assert_eq!(
                    touched,
                    vec![row],
                    "scale {scale}, padding_top {padding_top}: exactly one device row, at the                      row the line falls in"
                );
                assert!(
                    color_eq(custom, px_at(&buf, w, x, row), 2),
                    "scale {scale}, padding_top {padding_top}: and that row is fully covered,                      not a half-alpha smear"
                );
            }
        }
    }
}
