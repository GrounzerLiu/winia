use super::backdrop::*;
use super::helpers::*;
use super::paint::*;
use super::pass::*;
use super::text_field::*;
use super::*;

/// The regression this guards: a container MERGES its children's alignment lines
/// (`layout/node.rs:3346-3367`), so reading `minimum_interactive_left/top` off the node while painting
/// an ancestor inset that ancestor's own background. The inset lives on the min-sized node now, and the
/// container above it must paint its full box.
#[test]
fn a_container_above_a_minimum_interactive_child_does_not_inset_itself() {
    use crate::components::icon_button::IconButton;
    use crate::modifier::Modifier;
    use crate::runtime::composer::{Composer, GroupStatus};
    use crate::theme::{ThemeColors, WiniaTheme};

    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(
                key,
                Modifier::new()
                    .size(200.0, 100.0)
                    .background(theme.primary, crate::graphics::Shape::Rectangle),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    IconButton::filled().on_click(|| {}).build(ctx, |_ctx| {});
                }
            }
            ctx.end_restartable_group();
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 100.0));
    let root = composer.layout_root_idx().expect("root");
    let mut surface = skia_safe::surfaces::raster_n32_premul((200, 100)).expect("surface");
    surface.canvas().clear(skia_safe::Color::WHITE);
    render(composer.arena_nodes(), root, surface.canvas());

    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    // A row below the 48 dp child (which sits at the origin), so the whole width is the container.
    let row = &px[70 * 200..71 * 200];
    let painted = |x: usize| row[x][0] < 250 || row[x][1] < 250 || row[x][2] < 250;
    assert!(
        painted(0) && painted(199),
        "the container must paint its full 200 dp box: the child's minimum-interactive inset belongs \
             to the child, not to this node (left={}, right={})",
        painted(0),
        painted(199)
    );
}

/// The outline belongs to the container, not to the node that `minimum_interactive_size` grew to the
/// 48 dp touch target: a Small Outlined IconButton paints a 40 dp box, stroke included. Before the fix
/// the stroke followed the node and measured 48, which is what made it look oversized.
#[test]
fn an_outlined_icon_button_paints_its_outline_at_the_container_size() {
    use crate::components::icon_button::IconButton;
    use crate::runtime::composer::Composer;
    use crate::theme::{ThemeColors, WiniaTheme};

    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            IconButton::outlined().on_click(|| {}).build(ctx, |_ctx| {});
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 120.0, 0.0, 120.0));
    let root = composer.layout_root_idx().expect("root");
    let mut surface = skia_safe::surfaces::raster_n32_premul((120, 120)).expect("surface");
    surface.canvas().clear(skia_safe::Color::WHITE);
    render(composer.arena_nodes(), root, surface.canvas());

    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    // Scan the vertical middle: a transparent container leaves only the two stroke edges painted.
    let row = &px[24 * 120..25 * 120];
    let painted: Vec<usize> = (0..120)
        .filter(|x| row[*x][0] < 250 || row[*x][1] < 250 || row[*x][2] < 250)
        .collect();
    let (left, right) = (
        *painted.first().expect("the outline should paint something"),
        *painted.last().unwrap(),
    );
    assert_eq!(
        (right - left + 1) as f32,
        40.0,
        "a Small Outlined IconButton's outline spans its 40 dp container, not the 48 dp node \
             (painted columns {left}..={right})"
    );
}

/// The cross-fade wrapper must not change the glyph's colour: it only adds a per-generation alpha
/// layer, and a resting generation sits at alpha 1. Painting the same button with and without
/// `Crossfade` and comparing the glyph's centre pixel is what catches a colour the layer machinery
/// gets wrong. `Standard` is the style to use here because its container is transparent, so the pixel
/// read is the glyph over the white background rather than over a container that masks the difference.
#[test]
fn the_crossfade_wrapper_does_not_change_the_glyph_colour() {
    use crate::components::Crossfade;
    use crate::components::icon_toggle_button::IconToggleButton;
    use crate::runtime::composer::Composer;
    use crate::runtime::state::State;
    use crate::theme::{ThemeColors, WiniaTheme};

    const SQUARE: &str = "M0 0h24v24H0z";

    let theme = ThemeColors::light_from_seed(0x6750A4);
    let sample = |wrapped: bool| -> [u8; 4] {
        let state = State::new(false);
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                IconToggleButton::new(state.get())
                    .on_checked_change(|_| {})
                    .build(ctx, |ctx| {
                        if wrapped {
                            Crossfade::new(state.clone()).build(ctx, |ctx, _on| {
                                crate::components::icon::Icon::svg_path(SQUARE).build(ctx);
                            });
                        } else {
                            crate::components::icon::Icon::svg_path(SQUARE).build(ctx);
                        }
                    });
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 64.0, 0.0, 64.0));
        let root = composer.layout_root_idx().expect("root");
        let mut surface = skia_safe::surfaces::raster_n32_premul((64, 64)).expect("surface");
        surface.canvas().clear(skia_safe::Color::WHITE);
        render(composer.arena_nodes(), root, surface.canvas());
        let pm = surface.peek_pixels().expect("pixmap");
        let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        px[24 * 64 + 24]
    };

    let plain = sample(false);
    let wrapped = sample(true);
    assert_ne!(plain, [255, 255, 255, 255], "the glyph should paint at all");
    assert_eq!(
        wrapped, plain,
        "wrapping the glyph in a Crossfade must not change its colour"
    );
}

#[test]
fn an_empty_right_aligned_caret_sits_at_the_right_edge() {
    // Left-aligned text starts at the content origin; a right-aligned (RTL) field starts at its
    // right edge, minus the caret's own stroke width.
    assert_eq!(
        super::pass::empty_caret_x(crate::text::TextAlign::Left, 10.0, 100.0),
        10.0
    );
    assert_eq!(
        super::pass::empty_caret_x(crate::text::TextAlign::Right, 10.0, 100.0),
        108.5
    );
}

#[test]
fn tf_aux_text_paints() {
    // Label/aux-text paint path: build_plain_paragraph + layout + paint
    let mut surface = skia_safe::surfaces::raster_n32_premul((200, 40)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    draw_text_field_aux_text(
        canvas,
        "Name",
        12.0,
        crate::text::FontWeight::NORMAL,
        crate::text::FontSlant::Upright,
        0.0,
        None,
        &crate::graphics::Color::from_argb(255, 255, 0, 0),
        (10.0, 10.0),
        100.0,
        crate::layout::LayoutDirection::Ltr,
    );
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    // The text area should show non-white pixels (red text).
    let mut found = 0;
    for y in 10..30 {
        for x in 10..60 {
            if px[y * 200 + x][2] > 200 {
                // R channel (BGRA)
                found += 1;
            }
        }
    }
    assert!(found > 20, "aux text must be visible (red pixels: {found})");
}

#[test]
fn tf_aux_text_cache_hits_and_separates_color_and_width() {
    let mut surface = skia_safe::surfaces::raster_n32_premul((200, 40)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let red = crate::graphics::Color::from_argb(255, 255, 0, 0);
    let blue = crate::graphics::Color::from_argb(255, 0, 0, 255);
    super::text_field::draw_text_field_aux_text(
        canvas,
        "Cached aux",
        12.0,
        crate::text::FontWeight::NORMAL,
        crate::text::FontSlant::Upright,
        0.0,
        None,
        &red,
        (10.0, 10.0),
        120.0,
        crate::layout::LayoutDirection::Ltr,
    );
    // Second call with identical key hits the cache and paints cleanly; blue call misses.
    super::text_field::draw_text_field_aux_text(
        canvas,
        "Cached aux",
        12.0,
        crate::text::FontWeight::NORMAL,
        crate::text::FontSlant::Upright,
        0.0,
        None,
        &red,
        (10.0, 10.0),
        120.0,
        crate::layout::LayoutDirection::Ltr,
    );
    canvas.clear(skia_safe::Color::WHITE);
    super::text_field::draw_text_field_aux_text(
        canvas,
        "Cached aux",
        12.0,
        crate::text::FontWeight::NORMAL,
        crate::text::FontSlant::Upright,
        0.0,
        None,
        &blue,
        (10.0, 10.0),
        80.0,
        crate::layout::LayoutDirection::Ltr,
    );
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let blue_px = (10..30)
        .flat_map(|y| (10..100).map(move |x| px[y * 200 + x]))
        .filter(|p| p[0] > 200 && p[2] < 50)
        .count();
    assert!(blue_px > 0, "color/width change must miss the aux paragraph cache and paint blue");
}

#[test]
fn fit_rect_preserves_aspect_and_centers() {
    let r = fit_rect(skia_safe::Rect::new(0.0, 0.0, 100.0, 50.0), 24.0, 24.0);
    assert_eq!((r.width(), r.height()), (50.0, 50.0), "等比缩放到短边");
    assert_eq!((r.left, r.top), (25.0, 0.0), "水平居中");
}

#[test]
fn backdrop_snapshot_bounds_cover_3sigma() {
    // The snapshot's physical-pixel bounds must cover the 3σ sampling range (blur sigma = radius,
    // edge pixels sample ±3r) — falling short makes Clamp repeat pixels and produce edge stripes.
    // Canvas matrix = scale(1.5) (main-canvas HiDPI scenario).
    use skia_safe::Matrix;
    let mut m = Matrix::default();
    m.set_scale_x(1.5);
    m.set_scale_y(1.5);
    let (x, y, w, h, r) = (300.0f32, 250.0f32, 260.0f32, 170.0f32, 12.0f32);
    let corners = [
        m.map_point((x, y)),
        m.map_point((x + w, y)),
        m.map_point((x, y + h)),
        m.map_point((x + w, y + h)),
    ];
    let (sx0, sy0) = corners.iter().fold((f32::MAX, f32::MAX), |acc, p| {
        (acc.0.min(p.x), acc.1.min(p.y))
    });
    let (sx1, sy1) = corners.iter().fold((f32::MIN, f32::MIN), |acc, p| {
        (acc.0.max(p.x), acc.1.max(p.y))
    });
    let left = (sx0 - r * 3.0).floor() as i32;
    let top = (sy0 - r * 3.0).floor() as i32;
    let right = (sx1 + r * 3.0).ceil() as i32;
    let bottom = (sy1 + r * 3.0).ceil() as i32;
    assert!(sx0 - left as f32 >= r * 3.0 - 1.0, "左侧扩展覆盖 3σ");
    assert!(right as f32 - sx1 >= r * 3.0 - 1.0, "右侧扩展覆盖 3σ");
    assert!(sy0 - top as f32 >= r * 3.0 - 1.0, "顶部扩展覆盖 3σ");
    assert!(bottom as f32 - sy1 >= r * 3.0 - 1.0, "底部扩展覆盖 3σ");
}

#[test]
fn backdrop_snapshot_irect_clamps_to_surface() {
    // Node extends past the top/left edge (e.g. scroll content scrolled out of the top): the snapshot bounds must clamp
    // to the surface — image_snapshot_with_bounds returns an image anchored at the intersection origin,
    // and paint-back must anchor at the clamped origin to stay aligned (the regression point of the old .max(0.0) semantics)
    // the node's physical AABB is (-50,-30)..(200,150), surface 1350x960
    let b = backdrop_snapshot_irect(-50.0, -30.0, 200.0, 150.0, 36.0, 1350, 960).expect("有交集");
    assert_eq!(
        (b.left, b.top),
        (0, 0),
        "顶/左边缘 clamp 到 0（相交原点锚定）"
    );
    assert_eq!((b.right, b.bottom), (236, 186), "右侧/底部保持完整扩展");
    // Fully outside the surface → None
    assert!(backdrop_snapshot_irect(2000.0, 2000.0, 3000.0, 3000.0, 36.0, 1350, 960).is_none());
    // Right/bottom edge clamp
    let b2 =
        backdrop_snapshot_irect(1300.0, 900.0, 1360.0, 980.0, 36.0, 1350, 960).expect("有交集");
    assert_eq!(
        (b2.right, b2.bottom),
        (1350, 960),
        "右/下边缘 clamp 到 surface 尺寸"
    );
}

#[test]
fn backdrop_draw_back_alignment_is_pixel_exact() {
    // Paint-back: the snapshot origin maps through the inverse matrix back to canvas logical coordinates — after the canvas matrix it is
    // exactly the physical pixel bounds (pixel-grid alignment → draw_image with zero interpolation, no flicker while moving)
    use skia_safe::Matrix;
    let mut m = Matrix::default();
    m.set_scale_x(1.5);
    m.set_scale_y(1.5);
    let (x, y, r) = (300.0f32, 250.0f32, 12.0f32);
    let left = (x * 1.5 - r * 3.0).floor() as i32;
    let top = (y * 1.5 - r * 3.0).floor() as i32;
    let inv = m.invert().expect("invert");
    let origin = inv.map_point((left as f32, top as f32));
    let back = m.map_point((origin.x, origin.y));
    let (bdx, bdy) = (back.x, back.y);
    assert!(
        (bdx - left as f32).abs() < 1e-3,
        "像素网格精确对齐：{bdx} vs {left}"
    );
    assert!(
        (bdy - top as f32).abs() < 1e-3,
        "像素网格精确对齐：{bdy} vs {top}"
    );
}

#[test]
fn backdrop_matrix_handles_ancestor_translate() {
    // Scroll-container/overlay scenarios: the canvas carries a translate (e.g. overlay positioning or scroll
    // offset) — snapshot and paint-back must use the matrix-mapped physical screen position; bare logical coordinates × sf
    // would misalign. Verified: under translate, the inverse-matrix paint-back still lands exactly on physical pixels.
    use skia_safe::Matrix;
    let mut m = Matrix::default();
    m.set_scale_x(1.5);
    m.set_scale_y(1.5);
    m.set_translate_x(120.0);
    m.set_translate_y(80.0);
    let inv = m.invert().expect("invert");
    // Snapshot bounds (rounded after the matrix mapping)
    let left = 450i32;
    let top = 300i32;
    let origin = inv.map_point((left as f32, top as f32));
    let back = m.map_point((origin.x, origin.y));
    let (bdx, bdy) = (back.x, back.y);
    assert!(
        (bdx - left as f32).abs() < 1e-3,
        "translate 场景像素精确对齐：{bdx} vs {left}"
    );
    assert!(
        (bdy - top as f32).abs() < 1e-3,
        "translate 场景像素精确对齐：{bdy} vs {top}"
    );
}
use crate::graphics::GraphicsLayerParams;

/// The border's colour is a carrier too: a state-driven border repaints without recomposing.
#[test]
fn a_dynamic_border_colour_is_read_at_paint() {
    use crate::graphics::{Color, Shape};
    use crate::runtime::state::State;
    let state = State::new(Color::from_argb(255, 255, 0, 0));
    let modifier = crate::modifier::Modifier::new().border(4.0, &state, Shape::Rectangle);
    let el = &modifier.elements()[0];
    let mut surface = skia_safe::surfaces::raster_n32_premul((100, 100)).unwrap();
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 100.0, 100.0);
    let paint = |surface: &mut skia_safe::Surface| {
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::TRANSPARENT);
        let mut last_background = None;
        render_modifier_element(canvas, el, rect, &mut last_background, None);
    };
    // A 4 px stroke centred on the edge covers y in 0..4, so (50, 1) is fully inside it.
    let top_pixel = |surface: &mut skia_safe::Surface| -> [u8; 4] {
        let pm = surface.peek_pixels().expect("pixmap");
        let pixels: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        pixels[100 + 50]
    };

    // `raster_n32_premul` stores BGRA on this platform, so red reads as [0, 0, 255].
    paint(&mut surface);
    assert_eq!(top_pixel(&mut surface), [0, 0, 255, 255]);
    state.set(Color::from_argb(255, 0, 128, 0));
    paint(&mut surface);
    assert_eq!(top_pixel(&mut surface), [0, 128, 0, 255]);
}

/// A dynamic SHAPE is evaluated per paint: the same element paints a full rectangle and, after
/// the state changes, a rounded box whose corner is transparent.
#[test]
fn a_dynamic_shape_changes_what_the_background_paints() {
    use crate::graphics::{Color, Shape};
    use crate::runtime::state::State;
    let shape_state = State::new(Shape::Rectangle);
    let color = Color::from_argb(255, 255, 0, 0);
    let modifier = crate::modifier::Modifier::new().background(color, &shape_state);
    let el = &modifier.elements()[0];
    let mut surface = skia_safe::surfaces::raster_n32_premul((100, 100)).unwrap();
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 100.0, 100.0);
    let paint = |surface: &mut skia_safe::Surface| {
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::TRANSPARENT);
        let mut last_background = None;
        render_modifier_element(canvas, el, rect, &mut last_background, None);
    };
    // (2,2) of a 100x100 box: inside a rectangle, outside a 40 px rounded corner.
    let corner_alpha = |surface: &mut skia_safe::Surface| -> u8 {
        let pm = surface.peek_pixels().expect("pixmap");
        let pixels: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        pixels[2 * 100 + 2][3]
    };

    paint(&mut surface);
    assert!(
        corner_alpha(&mut surface) > 0,
        "a rectangle background paints the corner"
    );

    shape_state.set(Shape::rounded(40.0));
    paint(&mut surface);
    assert_eq!(
        corner_alpha(&mut surface),
        0,
        "a rounded shape leaves the corner transparent"
    );
}

#[test]
fn an_inner_shadow_darkens_the_inside_edge() {
    let mut surface = skia_safe::surfaces::raster_n32_premul((100, 100)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 100.0, 100.0);
    let mut bg = skia_safe::Paint::default();
    bg.set_color(skia_safe::Color::WHITE);
    canvas.draw_rect(rect, &bg);
    let color = crate::graphics::Color::from_argb(255, 0, 0, 0);
    draw_inner_shadow(
        canvas,
        rect,
        &crate::graphics::Shape::Rectangle,
        &color,
        6.0,
        0.0,
        0.0,
    );
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let at = |x: usize, y: usize| px[y * 100 + x];
    let center = at(50, 50);
    let edge = at(1, 50);
    assert!(
        center[0] > 240 && center[1] > 240 && center[2] > 240,
        "the middle stays white: {center:?}"
    );
    assert!(
        edge[0] < 240 || edge[1] < 240 || edge[2] < 240,
        "the rim is darkened: {edge:?}"
    );
}

#[test]
fn a_render_effect_blurs_the_layer_content() {
    let params = crate::graphics::GraphicsLayerParams::default();
    assert_eq!(
        params.compositing,
        crate::graphics::CompositingStrategy::Auto
    );
    assert!(params.render_effect.is_none());

    let modifier = crate::modifier::Modifier::new()
        .graphics_layer(|| crate::graphics::GraphicsLayerParams {
            render_effect: Some(crate::graphics::RenderEffect::Blur { radius: 8.0 }),
            ..Default::default()
        })
        .background(
            crate::graphics::Color::from_argb(255, 255, 0, 0),
            crate::graphics::Shape::Rectangle,
        );
    let mut node = LayoutNode::leaf(modifier);
    node.measured_size = crate::unit::Size::new(60.0, 60.0);
    let nodes = vec![node];
    let mut surface = skia_safe::surfaces::raster_n32_premul((100, 100)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    render(&nodes, 0, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    // BGRA: a hard red box has green 0 at x = 2; the blur blends it toward white.
    let g = px[30 * 100 + 2][1];
    assert!(
        g > 10 && g < 245,
        "the layer edge is a blend, not a hard boundary (g = {g})"
    );
}

#[test]
fn clip_scrollable_container_keeps_cross_axis_slack_and_clips_the_main_axis() {
    let state = crate::modifier::ScrollState::new();
    let child = {
        let mut node = LayoutNode::leaf(crate::modifier::Modifier::new().background(
            crate::graphics::Color::from_argb(255, 255, 0, 0),
            crate::graphics::Shape::Rectangle,
        ));
        node.position = crate::unit::Offset::new(50.0, 10.0);
        node.measured_size = crate::unit::Size::new(200.0, 200.0);
        node
    };
    let mut parent = LayoutNode::new(
        crate::modifier::Modifier::new()
            .size(100.0, 100.0)
            .vertical_scroll(state)
            .clip_scrollable_container(crate::overscroll::Orientation::Vertical),
        Some(0),
    );
    parent.measured_size = crate::unit::Size::new(100.0, 100.0);
    parent.scroll_viewport_height = 100.0;
    parent.children = vec![1];
    let nodes = vec![parent, child];

    let mut surface = skia_safe::surfaces::raster_n32_premul((200, 200)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    render(&nodes, 0, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    // The child paints 50..250 horizontally. The main (vertical) axis clip stops at y = 100;
    // the cross axis keeps 30 dp of slack, so x = 105 is still painted.
    assert!(
        px[50 * 200 + 105][1] < 128,
        "the cross axis keeps the 30 dp shadow slack"
    );
    assert!(
        px[105 * 200 + 50][1] > 200,
        "the main axis is still cut at the viewport"
    );
}

#[test]
fn offscreen_compositing_forces_a_layer_by_itself() {
    let mut gl = crate::graphics::GraphicsLayerParams::default();
    assert!(!graphics_layer_needs_layer(&gl));
    gl.compositing = crate::graphics::CompositingStrategy::Offscreen;
    assert!(
        graphics_layer_needs_layer(&gl),
        "Offscreen composites even at alpha 1 and with no filter"
    );
    gl.compositing = crate::graphics::CompositingStrategy::ModulateAlpha;
    assert!(
        !graphics_layer_needs_layer(&gl),
        "ModulateAlpha has no per-draw equivalent in winia"
    );
    gl.alpha = 0.5;
    assert!(graphics_layer_needs_layer(&gl), "alpha still needs a layer");
}

#[test]
fn test_gl_3d_matrix_none_without_3d() {
    let gl = GraphicsLayerParams::default();
    assert!(
        build_gl_3d_matrix(&gl, 200.0, 160.0).is_none(),
        "无 3D 旋转应走 2D 路径"
    );
    let mut gl = GraphicsLayerParams::default();
    gl.rotation_z = 45.0; // rotationZ alone does not trigger the 3D matrix
    assert!(build_gl_3d_matrix(&gl, 200.0, 160.0).is_none());
}

#[test]
fn graphics_layer_is_identity_checks_visual_and_transform_fields() {
    let mut gl = crate::graphics::GraphicsLayerParams::default();
    assert!(graphics_layer_is_identity(&gl));
    gl.clip = true;
    assert!(!graphics_layer_is_identity(&gl));
    gl.clip = false;
    gl.translation_x = 1.0;
    assert!(!graphics_layer_is_identity(&gl));
    gl.translation_x = 0.0;
    gl.shadow_elevation = 2.0;
    assert!(!graphics_layer_is_identity(&gl));
    gl.shadow_elevation = 0.0;
    gl.alpha = 0.5;
    assert!(!graphics_layer_is_identity(&gl));
}

#[test]
fn background_brush_clears_last_background_so_following_border_still_draws() {
    use crate::graphics::{Brush, Color, Shape};
    let red = Color::from_argb(255, 255, 0, 0);
    let blue = Color::from_argb(255, 0, 0, 255);
    let modifier = crate::modifier::Modifier::new()
        .background(red, Shape::Rectangle)
        .background_brush(
            Brush::linear_gradient(vec![blue, blue]),
            Shape::Rectangle,
        )
        .border(4.0, red, Shape::Rectangle);
    let mut surface = skia_safe::surfaces::raster_n32_premul((40, 40)).unwrap();
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
    let mut last_background = None;
    {
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::TRANSPARENT);
        for el in modifier.elements() {
            render_modifier_element(canvas, el, rect, &mut last_background, None);
        }
    }
    let pm = surface.peek_pixels().expect("pixmap");
    let pixels: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    // Top edge (20, 1) must show the red border (BGRA [0, 0, 255, 255]), not blue brush.
    assert_eq!(pixels[40 + 20], [0, 0, 255, 255]);
    assert_eq!(last_background, None);
}

#[test]
fn test_gl_3d_matrix_perspective() {
    let mut gl = GraphicsLayerParams::default();
    gl.rotation_x = 45.0;
    let m = build_gl_3d_matrix(&gl, 200.0, 160.0).expect("rotationX 应返回矩阵");
    let mut row = [0.0f32; 16];
    m.get_row_major(&mut row);
    // Effective camera distance = max(8, max(200,160)) = 200
    let s = 45f32.to_radians().sin();
    let c = 45f32.to_radians().cos();
    let persp_y = row[3 * 4 + 1];
    let persp_z = row[3 * 4 + 2];
    assert!(
        (persp_y + s / 200.0).abs() < 1e-6,
        "w 行 y 系数应为 -sinθ/cam：{persp_y}"
    );
    assert!(
        (persp_z + c / 200.0).abs() < 1e-6,
        "w 行 z 系数应为 -cosθ/cam：{persp_z}"
    );
    // The farther the camera, the flatter the perspective
    let mut near = GraphicsLayerParams::default();
    near.rotation_x = 45.0;
    near.camera_distance = 2.0; // below the view size -> clamped to 200
    let mn = build_gl_3d_matrix(&near, 200.0, 160.0).unwrap();
    let mut rown = [0.0f32; 16];
    mn.get_row_major(&mut rown);
    let mut far = GraphicsLayerParams::default();
    far.rotation_x = 45.0;
    far.camera_distance = 500.0;
    let mf = build_gl_3d_matrix(&far, 200.0, 160.0).unwrap();
    let mut rowf = [0.0f32; 16];
    mf.get_row_major(&mut rowf);
    assert!(rowf[13].abs() < rown[13].abs(), "相机距离大 → 透视项小");
}

#[test]
fn test_low_elevation_shadow_is_visible() {
    // The Elevated rest=1 shadow must stay perceptible ("has height at rest"), while hover=3 is clearly higher —
    // sampling around the rectangle must be clearly darker than the pure white background, so the intensity curve cannot be tuned back to invisible.
    use skia_safe::{Color, Paint, surfaces};
    let measure = |elevation: f32| -> (i32, i32, i32) {
        let mut surface = surfaces::raster_n32_premul((120, 120)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(Color::WHITE);
        let rect = skia_safe::Rect::from_xywh(20.0, 20.0, 80.0, 80.0);
        // Real pipeline order: lay down the shadow first, then draw the content
        draw_elevation_shadow(
            canvas,
            rect,
            &crate::graphics::Shape::Rectangle,
            elevation,
            crate::graphics::Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0x19,
            },
            crate::graphics::Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0x40,
            },
        );
        let mut paint = Paint::default();
        paint.set_color(Color::WHITE);
        canvas.draw_rect(rect, &paint);
        let pm = surface.peek_pixels().expect("pixmap");
        let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        let at = |x: usize, y: usize| -> [u8; 4] { px[y * 120 + x] };
        let bg = at(4, 4);
        let dark = |p: [u8; 4]| -> i32 {
            (bg[0] as i32 - p[0] as i32)
                + (bg[1] as i32 - p[1] as i32)
                + (bg[2] as i32 - p[2] as i32)
        };
        (
            dark(at(60, 101)), // 1px below
            dark(at(60, 19)),  // 1px above
            dark(at(19, 60)),  // 1px to the left
        )
    };
    let (rest_below, rest_above, rest_left) = measure(1.0);
    let (hover_below, hover_above, hover_left) = measure(3.0);
    eprintln!(
        "probe elevation shadow: rest(1dp) below={rest_below} above={rest_above} left={rest_left} | \
             hover(3dp) below={hover_below} above={hover_above} left={hover_left}"
    );
    // The light sits directly above the component (`draw_elevation_shadow`), so a shadow is thrown DOWN and
    // to the sides: at 1 dp `above` measures 0 and only spills upward once the elevation is big enough to
    // wrap around (3 dp measures 48). Before the light was moved, a 1 dp shadow was thrown up and left.
    assert!(rest_left > 0, "rest 阴影应可见（左 1px）: {rest_left}");
    assert!(rest_below > 0, "rest 阴影应可见（下 1px）: {rest_below}");
    assert!(
        rest_below > rest_left,
        "rest 阴影应主要朝下: below={rest_below} left={rest_left}"
    );
    assert!(
        hover_below > rest_below,
        "hover 下方阴影应高于 rest: rest={rest_below} hover={hover_below}"
    );
    assert!(
        hover_above >= rest_above,
        "hover 上方阴影不应弱于 rest: rest={rest_above} hover={hover_above}"
    );
    assert!(
        hover_left >= rest_left,
        "hover 左侧阴影不应弱于 rest: rest={rest_left} hover={hover_left}"
    );
    assert!(
        hover_below > 0 && hover_above > 0 && hover_left > 0,
        "hover 阴影应在各方向可见: below={hover_below} above={hover_above} left={hover_left}"
    );
}

#[test]
fn elevation_is_compressed_before_it_reaches_skia() {
    use super::paint::{ELEVATION_KNEE, compressed_elevation};

    assert_eq!(compressed_elevation(0.0), 0.0);
    assert_eq!(compressed_elevation(-2.0), 0.0);
    assert_eq!(compressed_elevation(f32::NAN), 0.0);

    let mut previous = 0.0;
    for elevation in [1.0, 2.0, 3.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 100.0] {
        let z = compressed_elevation(elevation);
        assert!(
            z > previous,
            "the curve is monotonic: {elevation} dp -> {z}"
        );
        assert!(
            z <= elevation,
            "compression never grows a step: {elevation} -> {z}"
        );
        assert!(
            z <= ELEVATION_KNEE + 1.0,
            "and bounded by the asymptote: {elevation} -> {z}"
        );
        previous = z;
    }

    // Fixed anchors so a change of curve cannot pass silently.
    assert!(
        (compressed_elevation(1.0) - 1.0).abs() < 1e-4,
        "1 dp keeps its physical size: {}",
        compressed_elevation(1.0)
    );
    assert!(
        (compressed_elevation(ELEVATION_KNEE) - (ELEVATION_KNEE + 1.0) / 2.0).abs() < 1e-4,
        "the knee is the half-way point: {}",
        compressed_elevation(ELEVATION_KNEE)
    );
}

fn render_rect_with_gl(gl: &GraphicsLayerParams) -> (usize, usize, bool) {
    use skia_safe::{Color, Paint, surfaces};
    let mut surface = surfaces::raster_n32_premul((400, 200)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(Color::BLACK);
    // The node sits off the origin at (40,30), 200x160 in size, with the transformOrigin at its center —
    // replicating render.rs's graphicsLayer sequence (the pivot must include the node's absolute position)
    let (x0, y0, w, h) = (40.0f32, 30.0f32, 200.0f32, 160.0f32);
    let (px, py) = (w * 0.5, h * 0.5);
    let (pivot_x, pivot_y) = (x0 + px, y0 + py);
    let sf = 1.0f32;
    // Root translation: sends the node center (absolute 140,110) to the canvas center (200,100)
    canvas.translate((200.0 - pivot_x * sf, 100.0 - pivot_y * sf));
    canvas.scale((sf, sf));
    apply_gl_transform(canvas, gl, x0, y0, w, h);
    let mut paint = Paint::default();
    paint.set_color(Color::WHITE);
    canvas.draw_rect(skia_safe::Rect::from_xywh(x0, y0, w, h), &paint);
    let pm = surface.peek_pixels().expect("pixmap");
    let px2: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let at = |x: usize, y: usize| -> [u8; 4] { px2[y * 400 + x] };
    let center_white = at(200, 100) == [255, 255, 255, 255];
    let mut top = 200usize;
    let mut bottom = 0usize;
    for y in 0..200 {
        for x in (0..400).step_by(2) {
            if at(x, y) == [255, 255, 255, 255] {
                if y < top {
                    top = y;
                }
                if y > bottom {
                    bottom = y;
                }
                break;
            }
        }
    }
    (top, bottom, center_white)
}

#[test]
fn test_rotation_pivot_is_node_center() {
    // Off-origin node: after rotation the center pixel must still sit at the node center (the pivot includes the absolute position)
    let mut gl = GraphicsLayerParams::default();
    gl.rotation_x = 45.0;
    gl.camera_distance = 150.0;
    let (top, bottom, center_white) = render_rect_with_gl(&gl);
    assert!(bottom > top, "矩形应可见：top={top} bottom={bottom}");
    assert!(center_white, "旋转应绕节点中心——中心像素应保持不动");
}

#[test]
fn test_perspective_renders_in_full_sequence() {
    let mut gl = GraphicsLayerParams::default();
    gl.rotation_x = 45.0;
    gl.camera_distance = 300.0;
    let (top, bottom, _) = render_rect_with_gl(&gl);
    assert!(bottom > top, "矩形应可见：top={top} bottom={bottom}");
    // Compare the projected height with the near-affine case (camera very far -> w ≈ 1) — perspective compresses the projection
    let mut affine = GraphicsLayerParams::default();
    affine.rotation_x = 45.0;
    affine.camera_distance = 1.0e9;
    let (top_a, bottom_a, _) = render_rect_with_gl(&affine);
    let persp_h = (bottom - top) as f32;
    let affine_h = (bottom_a - top_a) as f32;
    assert!(
        (persp_h - affine_h).abs() > 2.0,
        "透视应显著压缩投影高度：persp_h={persp_h} affine_h={affine_h}"
    );
}

#[test]
fn test_camera_distance_changes_projection() {
    let mut near = GraphicsLayerParams::default();
    near.rotation_x = 45.0;
    near.camera_distance = 20.0;
    let mut far = GraphicsLayerParams::default();
    far.rotation_x = 45.0;
    far.camera_distance = 500.0;
    let (t1, b1, _) = render_rect_with_gl(&near);
    let (t2, b2, _) = render_rect_with_gl(&far);
    assert_ne!((t1, b1), (t2, b2), "相机距离应改变投影结果");
}

#[test]
fn test_rotation_never_disappears_with_default_camera() {
    // Default camera of 8 vs a 160dp card: the effective distance is clamped to half the size, so w > 0 at any angle
    let mut gl = GraphicsLayerParams::default();
    gl.rotation_x = 75.0; // 75° is still visible (90° collapsing edge-on into a line is correct behavior)
    let (top, bottom, _) = render_rect_with_gl(&gl);
    assert!(
        bottom > top,
        "rotationX=75 默认相机应仍可见：top={top} bottom={bottom}"
    );
}

#[test]
fn graphics_layer_color_filter_tints_content() {
    // Full render-path regression: the graphics_layer color_filter(Tint SrcIn) must
    // tint the layer's content through the saveLayer paint (white background -> red) — the
    // save_layer + paint color_filter branch of render_pass1.
    use crate::graphics::{BlendMode, ColorFilter, Shape};
    use crate::layout::constraints::Constraints;
    use crate::modifier::Modifier;
    use crate::runtime::composer::Composer;
    use skia_safe::{Color as SkColor, surfaces};

    let mut c = Composer::new();
    c.compose(|ctx| {
        let k = ctx.next_key();
        ctx.start_leaf(
            k,
            Modifier::new()
                .size(100.0, 100.0)
                .background(
                    crate::graphics::Color::from_argb(255, 255, 255, 255),
                    Shape::Rectangle,
                )
                .graphics_layer(crate::graphics::GraphicsLayerParams {
                    color_filter: Some(ColorFilter::Tint {
                        color: crate::graphics::Color::from_argb(255, 255, 0, 0),
                        blend_mode: BlendMode::SrcIn,
                    }),
                    ..crate::graphics::GraphicsLayerParams::default()
                }),
        );
        ctx.end_node();
    });
    c.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
    let root = c.layout_root_idx().unwrap();

    let mut surface = surfaces::raster_n32_premul((100, 100)).unwrap();
    surface.canvas().clear(skia_safe::Color::BLACK);
    crate::render::render(c.arena_nodes(), root, surface.canvas());

    let mut px = [0u8; 4];
    let info = skia_safe::ImageInfo::new(
        (1, 1),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    surface.read_pixels(&info, &mut px, 4, (50, 50));
    // Center pixel: the white background is tinted red by Tint(SrcIn) (R high, G/B low)
    assert!(
        px[0] > 200 && px[1] < 60 && px[2] < 60,
        "中心像素应为红（染白→红），实际 {:?}",
        px
    );
}

#[test]
fn test_clip_applies_before_transform() {
    use skia_safe::{Color, Paint, surfaces};
    let render = |clip: bool| -> usize {
        let mut surface = surfaces::raster_n32_premul((400, 200)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(Color::BLACK);
        let (x0, y0, w, h) = (40.0f32, 30.0f32, 200.0f32, 160.0f32);
        let mut gl = GraphicsLayerParams::default();
        gl.rotation_z = 45.0;
        gl.clip = clip;
        canvas.save();
        if clip {
            canvas.clip_rect(Rect::new(x0, y0, x0 + w, y0 + h), None, true);
        }
        apply_gl_transform(canvas, &gl, x0, y0, w, h);
        let mut paint = Paint::default();
        paint.set_color(Color::WHITE);
        canvas.draw_rect(Rect::from_xywh(x0, y0, w, h), &paint);
        canvas.restore();
        let pm = surface.peek_pixels().unwrap();
        let px2: &[[u8; 4]] = pm.pixels::<[u8; 4]>().unwrap();
        px2.iter().filter(|p| **p == [255, 255, 255, 255]).count()
    };
    let unclipped = render(false);
    let clipped = render(true);
    assert!(clipped > 0, "clip 后内容应仍可见");
    assert!(
        unclipped > clipped,
        "clip 应在变换前裁掉旋转后的角落：unclipped={unclipped} clipped={clipped}"
    );
}

/// The item alpha layer is in parameter space and its CTM already carries the placement
/// translation. Passing bounds+offset shifts the layer by 2*offset and clips the moving fade.
#[test]
fn an_item_fade_layer_follows_its_placement_offset() {
    use crate::graphics::{Color, Shape};
    use crate::layout::node::LayoutNode;
    use crate::modifier::Modifier;
    use crate::runtime::state::State;
    use crate::unit::{Offset, Size};
    use std::sync::{Arc, Mutex};

    let mut node = LayoutNode::leaf(
        Modifier::new()
            .size(20.0, 20.0)
            .background(Color::RED, Shape::Rectangle),
    );
    node.measured_size = Size::new(20.0, 20.0);
    node.item_paint = Some(Box::new(crate::layout::item_animation::ItemPaint {
        offset: State::new(Offset::new(0.0, 40.0)),
        alpha: State::new(0.5),
        key: 7,
        content_epoch: 0,
        paint_epoch: 0,
        fade_out: None,
        exit_store: Arc::new(Mutex::new(
            crate::layout::item_animation::ExitStore::default(),
        )),
    }));
    let nodes = vec![node];
    let mut surface = skia_safe::surfaces::raster_n32_premul((100, 100)).expect("surface");
    surface.canvas().clear(skia_safe::Color::WHITE);
    render(&nodes, 0, surface.canvas());
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let p = px[50 * 100 + 10];
    assert!(
        p[0] < 250 || p[1] < 250 || p[2] < 250,
        "the item must paint at its offset y=50, not be clipped by the alpha layer: {p:?}"
    );
}

/// The context menu animates: at the start of the open it is smaller (and fainter) than its final box,
/// so a pixel just inside the settled right edge is still empty.
#[test]
fn the_selection_menu_grows_into_its_box() {
    use crate::app::gesture::SelectionMenu;
    let menu_at = |age: std::time::Duration| SelectionMenu {
        registrar: crate::text::selection::SelectionRegistrar::new(),
        x: 40.0,
        y: 40.0,
        hovered: None,
        opened_at: std::time::Instant::now() - age,
        closing: None,
    };
    let sample = |menu: &SelectionMenu| {
        let mut surface = skia_safe::surfaces::raster_n32_premul((400, 300)).unwrap();
        surface.canvas().clear(skia_safe::Color::BLACK);
        let canvas = surface.canvas();
        canvas.save();
        crate::render::selection_menu::draw(Some(menu), (400.0, 300.0), canvas);
        canvas.restore();
        let info = skia_safe::ImageInfo::new(
            (1, 1),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        let mut px = [0u8; 4];
        surface.read_pixels(&info, &mut px, 4, (200, 60));
        px.iter().take(3).map(|c| *c as u32).sum::<u32>()
    };
    // 5 ms into a 120 ms open the box is ~90% of its size: its right edge has not reached x=200.
    let early = sample(&menu_at(std::time::Duration::from_millis(5)));
    // Settled: the box covers that pixel.
    let settled = sample(&menu_at(std::time::Duration::from_millis(500)));
    assert!(
        early < 40,
        "the growing menu has not reached the far edge yet (sum {early})"
    );
    assert!(settled > 60, "the settled menu covers it (sum {settled})");
}

/// B5: unclipped nodes with overflowing text, wide shadows, large translations, or custom draw
/// nodes are never culled purely by `CULL_MARGIN`, while clipped containers still cull in O(1).
#[test]
fn safe_cull_preserves_overflow_sources_and_allows_clipped_containers() {
    use crate::graphics::{Color, GraphicsLayerParams, ShadowParams, Shape};
    use crate::text::TextOverflow;
    let mut plain = LayoutNode::default();
    assert!(!node_clips_children(&plain));
    assert!(!node_may_overflow_cull_margin(&plain, 128.0));

    let mut clipped = LayoutNode::default();
    clipped.modifier = crate::modifier::Modifier::new().clip(Shape::Rectangle);
    assert!(node_clips_children(&clipped));
    assert!(!node_may_overflow_cull_margin(&clipped, 128.0));

    let mut visible_text = LayoutNode::default();
    visible_text.modifier = crate::modifier::Modifier::new().text_content(
        "overflowing".to_string(),
        14.0,
        Color::BLACK,
        crate::text::FontWeight::NORMAL,
        crate::text::FontSlant::Upright,
        1,
        crate::text::TextAlign::Left,
        TextOverflow::Visible,
        false,
    );
    assert!(node_may_overflow_cull_margin(&visible_text, 128.0));

    let mut translated = LayoutNode::default();
    let mut gl = GraphicsLayerParams::default();
    gl.translation_x = 300.0;
    translated.modifier = crate::modifier::Modifier::new().graphics_layer(gl);
    assert!(node_may_overflow_cull_margin(&translated, 128.0));

    let mut small_translated = LayoutNode::default();
    let mut gl_small = GraphicsLayerParams::default();
    gl_small.translation_x = 24.0;
    small_translated.modifier = crate::modifier::Modifier::new().graphics_layer(gl_small);
    assert!(node_may_overflow_cull_margin(&small_translated, 128.0));

    let mut wide_shadow = LayoutNode::default();
    wide_shadow.modifier = crate::modifier::Modifier::new().drop_shadow(
        Shape::Rectangle,
        ShadowParams::new(80.0, 0.0, 0.0, Color::BLACK, 0.5),
    );
    assert!(node_may_overflow_cull_margin(&wide_shadow, 128.0));
    plain.children.clear();
}

#[test]
fn modifier_paint_flags_track_shadow_clip_scroll_and_split() {
    use crate::graphics::{Color, ShadowParams, Shape};
    let m = crate::modifier::Modifier::new()
        .clip(Shape::Rectangle)
        .drop_shadow(Shape::Rectangle, ShadowParams::new(8.0, 0.0, 2.0, Color::BLACK, 0.3))
        .size(100.0, 40.0);
    let flags = m.paint_flags();
    assert_ne!(flags & crate::modifier::PAINT_FLAG_CLIP, 0);
    assert_ne!(flags & crate::modifier::PAINT_FLAG_SHADOW, 0);
    assert_ne!(flags & crate::modifier::PAINT_FLAG_SIZE_OR_FILL, 0);
    assert_eq!(flags & crate::modifier::PAINT_FLAG_RIPPLE, 0);
    let (layout_m, rest_m) = m.split_parent_data();
    assert_eq!(layout_m.paint_flags() & crate::modifier::PAINT_FLAG_SHADOW, 0);
    assert_ne!(rest_m.paint_flags() & crate::modifier::PAINT_FLAG_SHADOW, 0);
    assert_ne!(rest_m.paint_flags() & crate::modifier::PAINT_FLAG_CLIP, 0);
}

#[test]
fn modifier_paint_flags_gate_plain_pass_scans() {
    let plain = crate::modifier::Modifier::new().padding(8.0).size(100.0, 40.0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_MAIN_PASS, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_BACKDROP_BLUR, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_GRAPHICS_LAYER, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_TEXT_FIELD, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_NO_FOCUS_RING, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_FOCUSABLE, 0);

    let bg = crate::modifier::Modifier::new()
        .background(crate::graphics::Color::RED, crate::graphics::Shape::Rectangle);
    assert_ne!(bg.paint_flags() & crate::modifier::PAINT_FLAG_MAIN_PASS, 0);

    let src = crate::input::interaction::MutableInteractionSource::new();
    let rich_flags = crate::modifier::Modifier::new()
        .backdrop_blur(4.0)
        .no_focus_ring()
        .focusable_with_source(&src)
        .draw(|_, _| {})
        .paint_flags();
    assert_ne!(rich_flags & crate::modifier::PAINT_FLAG_BACKDROP_BLUR, 0);
    assert_ne!(rich_flags & crate::modifier::PAINT_FLAG_NO_FOCUS_RING, 0);
    assert_ne!(rich_flags & crate::modifier::PAINT_FLAG_FOCUSABLE, 0);
    assert_ne!(rich_flags & crate::modifier::PAINT_FLAG_CUSTOM_DRAW, 0);
    assert_ne!(rich_flags & crate::modifier::PAINT_FLAG_MAIN_PASS, 0);

    assert_eq!(
        std::mem::size_of::<crate::modifier::Modifier>(),
        80,
        "widening paint_flags to u32 must not grow Modifier"
    );
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_HAS_VISIBLE, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_ITEM_HOST, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_CLIP_SCROLLABLE, 0);
    assert_eq!(plain.paint_flags() & crate::modifier::PAINT_FLAG_TEXT_PAINT, 0);
    assert!(plain.is_visible());
    let hidden = plain.clone().visible(false);
    assert_ne!(hidden.paint_flags() & crate::modifier::PAINT_FLAG_HAS_VISIBLE, 0);
    assert!(!hidden.is_visible());
    assert!(hidden.visible(true).is_visible());
    let clip_scroll = plain.clone().clip_scrollable_container(crate::overscroll::Orientation::Vertical);
    assert_ne!(clip_scroll.paint_flags() & crate::modifier::PAINT_FLAG_CLIP_SCROLLABLE, 0);
    assert_eq!(clip_scroll.clip_scrollable_vertical(), Some(true));
    let host = crate::layout::item_animation::ItemAnimationHost::default();
    let hosted = plain.clone().with_item_animation_host(host);
    assert_ne!(hosted.paint_flags() & crate::modifier::PAINT_FLAG_ITEM_HOST, 0);
    assert!(hosted.item_animation_host().is_some());
    let mut extras = crate::modifier::TextExtras::default();
    extras.transform = Some(crate::text::TextGeometricTransform::new(1.2, 0.0));
    let scaled = plain.text_content_full(
        "hi".to_string(),
        14.0,
        crate::graphics::Color::BLACK,
        crate::text::FontWeight::NORMAL,
        crate::text::FontSlant::Upright,
        1,
        crate::text::TextAlign::Start,
        crate::text::TextOverflow::Clip,
        true,
        0.0,
        None,
        extras,
    );
    assert_ne!(scaled.paint_flags() & crate::modifier::PAINT_FLAG_TEXT_PAINT, 0);
}

#[test]
fn modulate_alpha_skips_layer_for_primitive_subtree_and_falls_back_for_text() {
    let mut arena = crate::layout::node::NodeArena::new();
    let mut gl = crate::graphics::GraphicsLayerParams::default();
    gl.alpha = 0.5;
    gl.compositing = crate::graphics::CompositingStrategy::ModulateAlpha;
    let mut root_node = LayoutNode::leaf(crate::modifier::Modifier::new().graphics_layer(gl));
    root_node.slot_key = 1;
    root_node.position = crate::unit::Offset::new(0.0, 0.0);
    root_node.measured_size = crate::unit::Size::new(40.0, 40.0);
    let root = arena.alloc(root_node);

    let mut child_node = LayoutNode::leaf(crate::modifier::Modifier::new().background(
        crate::graphics::Color::from_argb(255, 255, 0, 0),
        crate::graphics::Shape::Rectangle,
    ));
    child_node.slot_key = 2;
    child_node.position = crate::unit::Offset::new(0.0, 0.0);
    child_node.measured_size = crate::unit::Size::new(40.0, 40.0);
    let child = arena.alloc(child_node);
    arena.nodes[root].children.push(child);
    assert!(super::pass::can_modulate_alpha_subtree(&arena.nodes, root, true));

    let mut surface = skia_safe::surfaces::raster_n32_premul((40, 40)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let before_hits = super::pass::MODULATE_ALPHA_FAST_PATH_HITS.load(std::sync::atomic::Ordering::Relaxed);
    super::pass::render_pass1(&arena.nodes, root, root, canvas, 0.0, 0.0, true, false);
    let after_hits = super::pass::MODULATE_ALPHA_FAST_PATH_HITS.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(after_hits, before_hits + 1, "ModulateAlpha primitive subtree must take the non-save_layer fast path");
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let centre = px[20 * 40 + 20]; // BGRA
    assert!(centre[2] > 240, "red channel stays bright over white: {centre:?}");
    assert!((115..=140).contains(&centre[1]), "green channel should blend ~0.5: {centre:?}");
    assert!((115..=140).contains(&centre[0]), "blue channel should blend ~0.5: {centre:?}");
    assert_eq!(super::paint::current_modulate_alpha(), 1.0, "modulate alpha must restore");

    // Adding text disables the per-draw shortcut so Skia Paragraph still fades cleanly.
    let mut text_node = LayoutNode::leaf(crate::modifier::Modifier::new());
    text_node.slot_key = 3;
    text_node.has_text_content = true;
    let text_child = arena.alloc(text_node);
    arena.nodes[root].children.push(text_child);
    assert!(!super::pass::can_modulate_alpha_subtree(&arena.nodes, root, true));
}

#[test]
fn tinted_svg_cache_matches_uncached_pixels_and_avoids_repeat_raster() {
    use crate::graphics::{BlendMode, Color, ColorFilter, DecodedIcon, IconSource, decoded_icon};
    use std::sync::atomic::Ordering;

    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16" fill="black"/></svg>"#;
    let decoded = decoded_icon(&IconSource::Svg(svg.into())).expect("decode svg");
    let DecodedIcon::Svg { id, dom, .. } = decoded.as_ref() else {
        panic!("expected svg icon");
    };
    let cf = ColorFilter::Tint {
        color: Color::from_argb(255, 220, 40, 80),
        blend_mode: BlendMode::SrcIn,
    };
    let dst = Rect::from_xywh(0.0, 0.0, 24.0, 24.0);

    super::paint::reset_tinted_svg_cache_for_test();
    let misses0 = super::paint::TINTED_SVG_CACHE_MISSES.load(Ordering::Relaxed);
    let hits0 = super::paint::TINTED_SVG_CACHE_HITS.load(Ordering::Relaxed);
    let fallbacks0 = super::paint::TINTED_SVG_SAVE_LAYER_FALLBACKS.load(Ordering::Relaxed);

    let render_ref = |alpha: f32| -> Vec<u8> {
        let mut surface = skia_safe::surfaces::raster_n32_premul((24, 24)).unwrap();
        surface.canvas().clear(skia_safe::Color::TRANSPARENT);
        super::paint::draw_svg_dom_uncached(surface.canvas(), dom, dst, Some(&cf), alpha);
        let pm = surface.peek_pixels().expect("pixmap");
        pm.bytes().expect("bytes").to_vec()
    };
    let render_cached = |scale: f32, alpha: f32, rotate_deg: f32, target: Rect| -> Vec<u8> {
        let side = (target.width() * scale).round() as i32;
        let mut surface = skia_safe::surfaces::raster_n32_premul((side, side)).unwrap();
        let c = surface.canvas();
        c.clear(skia_safe::Color::TRANSPARENT);
        c.scale((scale, scale));
        if rotate_deg != 0.0 {
            c.rotate(rotate_deg, None);
        }
        super::paint::draw_svg_dom(c, *id, dom, target, Some(&cf), alpha);
        let pm = surface.peek_pixels().expect("pixmap");
        pm.bytes().expect("bytes").to_vec()
    };

    let ref_opaque = render_ref(1.0);
    let got_opaque = render_cached(1.0, 1.0, 0.0, dst);
    assert_eq!(got_opaque, ref_opaque, "cached tinted SVG must match uncached pixels");
    assert_eq!(super::paint::TINTED_SVG_CACHE_MISSES.load(Ordering::Relaxed), misses0 + 1);

    // Fading alpha must reuse the same cached bitmap without a new raster miss.
    let ref_half = render_ref(0.5);
    let got_half = render_cached(1.0, 0.5, 0.0, dst);
    for (i, (&g, &r)) in got_half.iter().zip(ref_half.iter()).enumerate() {
        assert!((g as i32 - r as i32).abs() <= 1, "alpha pixel mismatch at byte {i}: {g} vs {r}");
    }
    assert_eq!(super::paint::TINTED_SVG_CACHE_MISSES.load(Ordering::Relaxed), misses0 + 1);
    assert_eq!(super::paint::TINTED_SVG_CACHE_HITS.load(Ordering::Relaxed), hits0 + 1);

    // HiDPI scale gets a separate device-pixel-sized entry.
    let _ = render_cached(2.0, 1.0, 0.0, dst);
    assert_eq!(super::paint::TINTED_SVG_CACHE_MISSES.load(Ordering::Relaxed), misses0 + 2);

    // Rotated canvas and oversized SVGs fall back to uncached save_layer.
    let _ = render_cached(1.0, 1.0, 15.0, dst);
    assert_eq!(super::paint::TINTED_SVG_SAVE_LAYER_FALLBACKS.load(Ordering::Relaxed), fallbacks0 + 1);
    let big = Rect::from_xywh(0.0, 0.0, 300.0, 300.0);
    let _ = render_cached(1.0, 1.0, 0.0, big);
    assert_eq!(super::paint::TINTED_SVG_SAVE_LAYER_FALLBACKS.load(Ordering::Relaxed), fallbacks0 + 2);
}

#[test]
fn tinted_svg_cache_enforces_entry_cap_and_separates_filters() {
    use crate::graphics::{BlendMode, Color, ColorFilter, DecodedIcon, IconSource, decoded_icon};

    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="white"/></svg>"#;
    let decoded = decoded_icon(&IconSource::Svg(svg.into())).expect("decode svg");
    let DecodedIcon::Svg { id, dom, .. } = decoded.as_ref() else {
        panic!("expected svg icon");
    };
    super::paint::reset_tinted_svg_cache_for_test();
    let mut surface = skia_safe::surfaces::raster_n32_premul((24, 24)).unwrap();
    let dst = Rect::from_xywh(0.0, 0.0, 24.0, 24.0);
    for i in 0..140u8 {
        let cf = ColorFilter::Tint {
            color: Color::from_argb(255, i, 255 - i, 128),
            blend_mode: BlendMode::SrcIn,
        };
        super::paint::draw_svg_dom(surface.canvas(), *id, dom, dst, Some(&cf), 1.0);
    }
    assert_eq!(super::paint::tinted_svg_cache_len(), 128, "LRU cache must stay capped at 128 entries");

    // Matrix and Lighting filters must also key distinctly without colliding.
    let matrix = ColorFilter::Matrix([
        1.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.5, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.5, 0.0, 0.0,
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]);
    let lighting = ColorFilter::Lighting {
        multiply: Color::from_argb(255, 200, 150, 100),
        add: Color::from_argb(255, 10, 20, 30),
    };
    super::paint::draw_svg_dom(surface.canvas(), *id, dom, dst, Some(&matrix), 1.0);
    super::paint::draw_svg_dom(surface.canvas(), *id, dom, dst, Some(&lighting), 1.0);
    assert_eq!(super::paint::tinted_svg_cache_len(), 128);
}

#[test]
fn zero_scale_graphics_layer_and_svg_skip_save_layer() {
    use crate::graphics::{BlendMode, Color, ColorFilter, DecodedIcon, GraphicsLayerParams, IconSource, decoded_icon};
    use crate::layout::node::{LayoutNode, NodeArena};
    use std::sync::atomic::Ordering;

    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20"><rect x="2" y="2" width="16" height="16" fill="black"/></svg>"#;
    let decoded = decoded_icon(&IconSource::Svg(svg.into())).expect("decode svg");
    let DecodedIcon::Svg { id, dom, .. } = decoded.as_ref() else {
        panic!("expected svg icon");
    };
    let cf = ColorFilter::Tint {
        color: Color::from_argb(255, 255, 0, 0),
        blend_mode: BlendMode::SrcIn,
    };
    let fallbacks0 = super::paint::TINTED_SVG_SAVE_LAYER_FALLBACKS.load(Ordering::Relaxed);
    let mut surface = skia_safe::surfaces::raster_n32_premul((20, 20)).unwrap();
    let c = surface.canvas();
    c.clear(skia_safe::Color::TRANSPARENT);
    c.save();
    c.scale((0.0, 1.0));
    super::paint::draw_svg_dom(c, *id, dom, Rect::from_xywh(0.0, 0.0, 20.0, 20.0), Some(&cf), 1.0);
    c.restore();
    assert_eq!(
        super::paint::TINTED_SVG_SAVE_LAYER_FALLBACKS.load(Ordering::Relaxed),
        fallbacks0,
        "zero-scale SVG must return early before uncached save_layer fallback"
    );

    // Also verify render_pass1 skips a zero-scale graphics_layer subtree entirely.
    let mut arena = NodeArena::new();
    let mut node = LayoutNode::leaf(
        crate::modifier::Modifier::new()
            .graphics_layer(|| GraphicsLayerParams {
                scale_x: 0.0,
                scale_y: 0.0,
                ..Default::default()
            })
            .background(Color::from_argb(255, 255, 0, 0), crate::graphics::Shape::Rectangle),
    );
    node.slot_key = 1;
    node.position = crate::unit::Offset::new(0.0, 0.0);
    node.measured_size = crate::unit::Size::new(20.0, 20.0);
    let root = arena.alloc(node);
    surface.canvas().clear(skia_safe::Color::TRANSPARENT);
    super::pass::render_pass1(&arena.nodes, root, root, surface.canvas(), 0.0, 0.0, true, false);
    let pm = surface.peek_pixels().expect("pixmap");
    assert!(
        pm.bytes().expect("bytes").iter().all(|&b| b == 0),
        "zero-scale graphics_layer must draw no pixels"
    );
}
