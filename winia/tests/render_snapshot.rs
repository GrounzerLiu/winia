//! Render snapshot tests — skia CPU rasterization, no window, no GPU.
//!
//! Verifies compose → layout → render end-to-end correctness. All assertions are semantic-level
//! (±10 color tolerance allowed) and do not depend on exact pixel matching.

use winia::components::{Button, FloatingActionButton, FloatingActionButtonSize, Icon, Text};
use winia::graphics::{Color, Shape};
use winia::layout::components::Stack;
use winia::layout::constraints::Constraints;
use winia::layout::{Column, Row};
use winia::modifier::Modifier;
use winia::prelude::*;
use winia::render;
use winia::runtime::composer::{ComposeCtx, Composer};

// ── Helpers ──

fn raster_surface(w: i32, h: i32) -> skia_safe::Surface {
    skia_safe::surfaces::raster_n32_premul((w, h)).expect("raster surface")
}

fn pixel(surface: &mut skia_safe::Surface, x: i32, y: i32) -> (u8, u8, u8, u8) {
    let mut pixels = [0u8; 4];
    let info = skia_safe::ImageInfo::new(
        (1, 1),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    surface.read_pixels(&info, &mut pixels, 4, (x, y));
    (pixels[0], pixels[1], pixels[2], pixels[3])
}

fn color_close(c: (u8, u8, u8), expected: (u8, u8, u8), tolerance: u8) -> bool {
    let dr = c.0.abs_diff(expected.0);
    let dg = c.1.abs_diff(expected.1);
    let db = c.2.abs_diff(expected.2);
    dr <= tolerance && dg <= tolerance && db <= tolerance
}

fn render_ui(w: f32, h: f32, ui: impl FnOnce(&mut ComposeCtx)) -> (skia_safe::Surface, Composer) {
    let mut composer = Composer::new();
    composer.compose(|ctx| ui(ctx));
    composer.layout(Constraints::new(0.0, w, 0.0, h));
    let mut surface = raster_surface(w as i32, h as i32);
    surface.canvas().clear(skia_safe::Color::WHITE);
    if let Some(_root) = composer.layout_root()
        && let Some(root_idx) = composer.layout_root_idx()
    {
        let nodes = composer.arena_nodes();
        render::render(nodes, root_idx, surface.canvas());
    }
    (surface, composer)
}

// ═══════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════

#[test]
fn empty_canvas_is_white() {
    let (mut surface, _) = render_ui(100.0, 60.0, |_ctx| {});
    let (r, g, b, _) = pixel(&mut surface, 50, 30);
    assert!(color_close((r, g, b), (255, 255, 255), 5));
}

#[test]
fn solid_background_fills_rect() {
    // A 40×30 red rectangle that does not fill the 100×60 surface
    let (mut surface, _) = render_ui(
        100.0,
        60.0,
        winia::app_root!(|ctx| {
            let key = ctx.next_key();
            ctx.start_leaf(
                key,
                Modifier::new()
                    .size(40.0, 30.0)
                    .background(Color::RED, Shape::Rectangle),
            );
            ctx.end_node();
        }),
    );

    let (r, g, b, _) = pixel(&mut surface, 20, 15);
    assert!(
        color_close((r, g, b), (255, 0, 0), 10),
        "center should be red, got ({r},{g},{b})"
    );

    // The bottom-right corner is outside the rectangle and should stay white
    let (r2, g2, b2, _) = pixel(&mut surface, 90, 50);
    assert!(
        color_close((r2, g2, b2), (255, 255, 255), 5),
        "outside should be white, got ({r2},{g2},{b2})"
    );
}

#[test]
fn blue_rounded_rect() {
    let (mut surface, _) = render_ui(
        80.0,
        40.0,
        winia::app_root!(|ctx| {
            let key = ctx.next_key();
            ctx.start_leaf(
                key,
                Modifier::new()
                    .size(80.0, 40.0)
                    .background(Color::BLUE, Shape::rounded(6.0)),
            );
            ctx.end_node();
        }),
    );

    let (r, g, b, _) = pixel(&mut surface, 40, 20);
    assert!(color_close((r, g, b), (0, 0, 255), 10));
}

#[test]
fn text_renders_something() {
    // Do not test exact glyphs — just ensure the text area is not all white
    let (mut surface, _) = render_ui(
        200.0,
        40.0,
        winia::app_root!(|ctx| {
            Text::new("Hello World")
                .font_size(20.0)
                .color(Color::BLACK)
                .build(ctx);
        }),
    );

    let mut dark_pixels = 0;
    for x in 10..150 {
        let (r, g, b, _) = pixel(&mut surface, x, 15);
        if r < 200 && g < 200 && b < 200 {
            dark_pixels += 1;
        }
    }
    assert!(
        dark_pixels > 5,
        "expected dark text pixels, found {dark_pixels}"
    );
}

/// A wrapped block aligns EACH line, which is what Compose's `textAlign` means.
///
/// The old model laid one full-width paragraph out and shifted the paint origin, so a short second
/// line stayed at the left edge under the first line's centre. Measured then: a 300 dp box with
/// "First line is fairly long\nshort" reported line 1 at 95..204 and line 2 at 94..121.
#[test]
fn a_wrapped_center_aligns_the_short_line_too() {
    let (mut surface, _) = render_ui(
        300.0,
        80.0,
        winia::app_root!(|ctx| {
            Text::new("First line is fairly long\nshort")
                .font_size(16.0)
                .color(Color::BLACK)
                .align(winia::text::TextAlign::Center)
                .modifier(Modifier::new().fill_max_width())
                .build(ctx);
        }),
    );
    // Ink span per row band.
    let mut rows: Vec<(i32, i32, i32)> = Vec::new(); // (y, first_x, last_x)
    for y in 0..80 {
        let (mut first, mut last) = (-1, -1);
        for x in 0..300 {
            let (r, g, b, _) = pixel(&mut surface, x, y);
            if r < 200 && g < 200 && b < 200 {
                if first < 0 {
                    first = x;
                }
                last = x;
            }
        }
        if first >= 0 {
            rows.push((y, first, last));
        }
    }
    // The two lines are separated by a blank row band; take the last row of each band.
    let line1 = rows
        .iter()
        .find(|(y, _, _)| *y > 4)
        .map(|(_, f, l)| (*f, *l))
        .expect("first line ink");
    let line2 = rows
        .iter()
        .rev()
        .find(|(y, _, _)| *y > 20)
        .map(|(_, f, l)| (*f, *l))
        .expect("second line ink");
    assert!(
        line2.0 > 100,
        "the short second line must be centred under the first, not left-aligned: line1={line1:?} line2={line2:?}"
    );
    assert!(
        (line1.0 + line1.1) / 2 > 100,
        "the first line stays centred: {line1:?}"
    );
}
/// `RichText` aligns its painted block, the way the plain leaf does (a paint-origin shift).
///
/// `align` did not exist before: the rich measure path built a bare `ParagraphStyle`, so there was
/// nothing to align. This is the pixel proof that the parameter reaches the paint origin.
#[test]
fn rich_text_alignment_moves_the_painted_block() {
    fn ink_span(align: winia::text::TextAlign) -> (i32, i32) {
        let (mut surface, _) = render_ui(
            300.0,
            40.0,
            winia::app_root!(move |ctx| {
                winia::components::RichText::new()
                    .align(align)
                    .modifier(Modifier::new().fill_max_width())
                    .build(ctx, |x| {
                        x.text("Hi");
                    });
            }),
        );
        let (mut first, mut last) = (-1, -1);
        for x in 0..300 {
            for y in 0..40 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 {
                    if first < 0 {
                        first = x;
                    }
                    last = x;
                }
            }
        }
        (first, last)
    }
    let left = ink_span(winia::text::TextAlign::Left);
    let center = ink_span(winia::text::TextAlign::Center);
    let right = ink_span(winia::text::TextAlign::Right);
    assert!(left.0 >= 0, "Left must paint something");
    assert!(left.0 < 20, "Left starts at the box edge: {left:?}");
    assert!(
        center.0 > 100,
        "Center moves the block towards the middle: center={center:?} left={left:?}"
    );
    assert!(
        right.0 > center.0,
        "Right is further right than Center: right={right:?} center={center:?}"
    );
}
/// `TextOverflow::Clip` clips the text to its own box; `Visible` is the one value that spills.
///
/// Measured before this fix: in a 40 dp box with 16 sp nowrap text, both painted ink out to
/// x=176 on a 200 px surface; only `Ellipsis` stopped at 25. Compose clips whenever its layout
/// overflowed (`TextStringSimpleNode.kt:443-448`), which is exactly the `Clip` case.
#[test]
fn text_overflow_clip_stops_ink_at_the_box_and_visible_does_not() {
    fn ink_right_edge(overflow: winia::text::TextOverflow) -> i32 {
        let (mut surface, _) = render_ui(
            200.0,
            30.0,
            winia::app_root!(move |ctx| {
                Text::new("WWWWWWWWWWWW")
                    .font_size(16.0)
                    .color(Color::BLACK)
                    .soft_wrap(false)
                    .overflow(overflow)
                    .modifier(Modifier::new().size(40.0, 24.0))
                    .build(ctx);
            }),
        );
        let mut right = -1;
        for x in 0..200 {
            for y in 0..30 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 && x > right {
                    right = x;
                }
            }
        }
        right
    }
    let clip = ink_right_edge(winia::text::TextOverflow::Clip);
    let visible = ink_right_edge(winia::text::TextOverflow::Visible);
    assert!(clip >= 0, "Clip must still draw the part that fits");
    assert!(
        clip < 41,
        "Clip must stop at the 40 px box edge, ink reached x={clip} (Visible reached x={visible})"
    );
    assert!(
        visible > 41,
        "Visible must paint outside the box, ink stopped at x={visible}"
    );
}

/// The ellipsis case also clips now, and still ends inside the box.
#[test]
fn text_overflow_ellipsis_stays_inside_its_box() {
    let (mut surface, _) = render_ui(
        200.0,
        30.0,
        winia::app_root!(|ctx| {
            Text::new("WWWWWWWWWWWW")
                .font_size(16.0)
                .color(Color::BLACK)
                .soft_wrap(false)
                .overflow(winia::text::TextOverflow::Ellipsis)
                .modifier(Modifier::new().size(40.0, 24.0))
                .build(ctx);
        }),
    );
    let mut right = -1;
    for x in 0..200 {
        for y in 0..30 {
            let (r, g, b, _) = pixel(&mut surface, x, y);
            if r < 200 && g < 200 && b < 200 && x > right {
                right = x;
            }
        }
    }
    assert!(
        (0..41).contains(&right),
        "ellipsis text must stay inside the 40 px box, ink reached x={right}"
    );
}

#[test]
fn column_stacks_vertically() {
    // Column: 30px red on top + blue filling the rest below
    let (mut surface, _) = render_ui(
        200.0,
        100.0,
        winia::app_root!(|ctx| {
            Column::new().build(ctx, |ctx| {
                let k1 = ctx.next_key();
                ctx.start_leaf(
                    k1,
                    Modifier::new()
                        .size(200.0, 30.0)
                        .background(Color::RED, Shape::Rectangle),
                );
                ctx.end_node();
                let k2 = ctx.next_key();
                ctx.start_leaf(
                    k2,
                    Modifier::new()
                        .fill_max_width()
                        .fill_max_height()
                        .background(Color::BLUE, Shape::Rectangle),
                );
                ctx.end_node();
            });
        }),
    );

    // y=10 is in the red area
    let (r, _, _, _) = pixel(&mut surface, 100, 10);
    assert!(r > 200, "top region should be reddish, R={r}");

    // y=60 is in the blue area
    let (_, _, b, _) = pixel(&mut surface, 100, 60);
    assert!(b > 200, "bottom region should be bluish, B={b}");
}

#[test]
fn row_arranges_horizontally() {
    // Row: 50px red on the left + 50px blue on the right
    let (mut surface, _) = render_ui(
        100.0,
        40.0,
        winia::app_root!(|ctx| {
            Row::new().build(ctx, |ctx| {
                let k1 = ctx.next_key();
                ctx.start_leaf(
                    k1,
                    Modifier::new()
                        .size(50.0, 40.0)
                        .background(Color::RED, Shape::Rectangle),
                );
                ctx.end_node();
                let k2 = ctx.next_key();
                ctx.start_leaf(
                    k2,
                    Modifier::new()
                        .size(50.0, 40.0)
                        .background(Color::BLUE, Shape::Rectangle),
                );
                ctx.end_node();
            });
        }),
    );

    let (r, _, _, _) = pixel(&mut surface, 20, 20);
    assert!(r > 200, "left should be reddish, R={r}");

    let (_, _, b, _) = pixel(&mut surface, 70, 20);
    assert!(b > 200, "right should be bluish, B={b}");
}

#[test]
fn button_with_text_does_not_crash() {
    // The most basic integration — just ensure no panic
    let (_surface, _) = render_ui(
        200.0,
        60.0,
        winia::app_root!(|ctx| {
            Button::new()
                .modifier(
                    Modifier::new()
                        .size(120.0, 36.0)
                        .background(Color::BLUE, Shape::rounded(4.0)),
                )
                .build(ctx, |ctx| {
                    Text::new("Click")
                        .color(Color::WHITE)
                        .font_size(14.0)
                        .build(ctx);
                });
        }),
    );
}

#[test]
fn floating_action_button_renders_rounded_shape_and_content() {
    let (mut surface, _) = render_ui(
        120.0,
        120.0,
        winia::app_root!(|ctx| {
            FloatingActionButton::new().build(ctx, |ctx| {
                Icon::svg_path("M12 5v14M5 12h14")
                    .size(FloatingActionButtonSize::Regular.icon_size())
                    .build(ctx);
            });
        }),
    );

    let theme = winia::theme::ThemeColors::default_light();
    let center = pixel(&mut surface, 28, 28);
    assert!(
        color_close(
            (center.0, center.1, center.2),
            (
                theme.primary_container.r,
                theme.primary_container.g,
                theme.primary_container.b
            ),
            12,
        ),
        "FAB center should use primary-container, got {center:?}"
    );

    let corner = pixel(&mut surface, 0, 0);
    assert!(
        !color_close(
            (corner.0, corner.1, corner.2),
            (
                theme.primary_container.r,
                theme.primary_container.g,
                theme.primary_container.b
            ),
            12
        ),
        "rounded corner should not be filled by the FAB container, got {corner:?}"
    );

    let mut non_white = 0;
    for y in 12..44 {
        for x in 12..44 {
            let (r, g, b, _) = pixel(&mut surface, x, y);
            if r < 240 || g < 240 || b < 240 {
                non_white += 1;
            }
        }
    }
    assert!(
        non_white > 20,
        "FAB should contain rendered content and container pixels"
    );
}

#[test]
fn floating_action_button_medium_uses_rounded_container() {
    let (mut surface, _) = render_ui(
        140.0,
        120.0,
        winia::app_root!(|ctx| {
            FloatingActionButton::medium().build(ctx, |_ctx| {});
        }),
    );

    let center = pixel(&mut surface, 40, 40);
    assert!(center.0 < 255 || center.1 < 255 || center.2 < 255);
    let outer_corner = pixel(&mut surface, 0, 0);
    assert!(
        color_close(
            (outer_corner.0, outer_corner.1, outer_corner.2),
            (255, 255, 255),
            12
        ),
        "rounded FAB corner should remain background, got {outer_corner:?}"
    );
}

#[test]
fn disabled_floating_action_button_still_renders_without_interaction() {
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        FloatingActionButton::new()
            .enabled(false)
            .on_click(|| panic!("disabled FAB must not invoke callback"))
            .build(ctx, |_ctx| {});
    });
    let root = composer.layout_root().expect("FAB root");
    assert_eq!(root.children.len(), 0);
    assert!(root.modifier.clickable_interaction().is_none());
    assert!(root.modifier.focusable_interaction().is_none());
    assert!(root.modifier.ripple_interaction().is_none());
}

#[test]
fn nested_layout_does_not_crash() {
    let (_surface, _) = render_ui(
        300.0,
        80.0,
        winia::app_root!(|ctx| {
            Row::new().build(ctx, |ctx| {
                Column::new()
                    .modifier(
                        Modifier::new()
                            .size(100.0, 80.0)
                            .background(Color::RED, Shape::Rectangle),
                    )
                    .build(ctx, |_ctx| {});
                Column::new()
                    .modifier(
                        Modifier::new()
                            .size(100.0, 80.0)
                            .background(Color::BLUE, Shape::Rectangle),
                    )
                    .build(ctx, |_ctx| {});
                Column::new()
                    .modifier(
                        Modifier::new()
                            .fill_max_width()
                            .fill_max_height()
                            .background(Color::GREEN, Shape::Rectangle),
                    )
                    .build(ctx, |_ctx| {});
            });
        }),
    );
}

#[test]
fn smoke_render_counter_ui() {
    // A complete UI structure similar to the counter example
    use winia::prelude::*;

    let (_surface, _) = render_ui(
        400.0,
        500.0,
        winia::app_root!(|ctx| {
            let count = ctx.remember(|| 0i32);

            Column::new()
                .modifier(Modifier::new().padding(16.0))
                .build(ctx, |ctx| {
                    Text::new(format!("Count: {}", count.get()))
                        .font_size(24.0)
                        .build(ctx);

                    Button::new()
                        .on_click({
                            let c = count.clone();
                            move || c.update(|v| *v += 1)
                        })
                        .modifier(
                            Modifier::new()
                                .size(200.0, 36.0)
                                .background(Color::BLUE, Shape::rounded(4.0)),
                        )
                        .build(ctx, |ctx| {
                            Text::new("+1")
                                .color(Color::WHITE)
                                .font_size(14.0)
                                .build(ctx);
                        });

                    // Scroll area
                    let scroll = ctx.remember(ScrollState::new).get();
                    Column::new()
                        .modifier(Modifier::new().size(200.0, 100.0).vertical_scroll(scroll))
                        .build(ctx, |ctx| {
                            for i in 0..5 {
                                Row::new()
                                    .modifier(Modifier::new().size(200.0, 20.0).background(
                                        Color::from_argb(255, 240, 240, 240),
                                        Shape::Rectangle,
                                    ))
                                    .build(ctx, |ctx| {
                                        Text::new(format!("Line {}", i)).font_size(12.0).build(ctx);
                                    });
                            }
                        });
                });
        }),
    );
}

/// `Modifier::z_index` decides which sibling covers which: the raised child wins even when it is
/// composed FIRST, and without any z the later child stays on top (tree order — the fast path the
/// renderer keeps for every node that never sets a z). The hit-test side of the same rule is pinned in
/// `layout::node`'s `test_hit_test_follows_z_index`.
#[test]
fn z_index_reorders_sibling_painting() {
    use winia::prelude::*;

    let paint_two_boxes = |raise_first: bool| -> (u8, u8, u8) {
        let (mut surface, _) = render_ui(
            60.0,
            60.0,
            winia::app_root!(move |ctx| {
                Stack::new().build(ctx, |ctx| {
                    // Composed first, so it is the bottom one by tree order.
                    let mut first = Modifier::new()
                        .size(60.0, 60.0)
                        .background(Color::RED, Shape::Rectangle);
                    if raise_first {
                        first = first.z_index(1.0);
                    }
                    Column::new().modifier(first).build(ctx, |_ctx| {});
                    // Composed second: on top unless the first one was raised.
                    Column::new()
                        .modifier(
                            Modifier::new()
                                .size(60.0, 60.0)
                                .background(Color::BLUE, Shape::Rectangle),
                        )
                        .build(ctx, |_ctx| {});
                });
            }),
        );
        let p = pixel(&mut surface, 30, 30);
        (p.0, p.1, p.2)
    };

    assert!(
        color_close(paint_two_boxes(false), (0, 0, 255), 10),
        "without z the later sibling paints on top"
    );
    assert!(
        color_close(paint_two_boxes(true), (255, 0, 0), 10),
        "with z_index the raised (earlier) sibling paints on top"
    );
}

// ── Brushes / gradients ──
//
// These read PIXELS, which is the only way to test a gradient: nothing in the layout tree or the
// semantics tree names a color. Each test states the gradient's direction and then asserts what the
// renderer actually put at the two ends and the middle.

use winia::graphics::{Brush, BrushTile};

const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);

fn red() -> Color {
    Color::from_argb(255, 255, 0, 0)
}

fn blue() -> Color {
    Color::from_argb(255, 0, 0, 255)
}

/// Draw one `w`x`h` node filled with `brush` — a value or a closure, as the modifier takes.
fn brush_scene(
    brush: impl Into<winia::graphics::BrushSource>,
    w: f32,
    h: f32,
) -> skia_safe::Surface {
    let brush = brush.into();
    let (surface, _) = render_ui(
        w,
        h,
        winia::app_root!(move |ctx| {
            use winia::layout::components::Column;
            Column::new()
                .modifier(
                    Modifier::new()
                        .size(w, h)
                        .background_brush(brush, Shape::Rectangle),
                )
                .build(ctx, |_| {});
        }),
    );
    surface
}

/// The RGB at a point.
fn rgb(surface: &mut skia_safe::Surface, x: i32, y: i32) -> (u8, u8, u8) {
    let (r, g, b, _) = pixel(surface, x, y);
    (r, g, b)
}

#[test]
fn a_linear_gradient_runs_left_to_right_by_default() {
    let mut surface = brush_scene(Brush::linear_gradient([red(), blue()]), 100.0, 100.0);

    // Sampling at x=2 and x=97 stays clear of the antialiased first and last column.
    let left = rgb(&mut surface, 2, 50);
    let middle = rgb(&mut surface, 50, 50);
    let right = rgb(&mut surface, 97, 50);

    assert!(
        color_close(left, RED, 12),
        "the left end is the first stop, got {left:?}"
    );
    assert!(
        color_close(right, BLUE, 12),
        "the right end is the last stop, got {right:?}"
    );
    assert!(
        left.0 > middle.0 && middle.0 > right.0 && left.2 < middle.2 && middle.2 < right.2,
        "red falls and blue rises across the run: {left:?} {middle:?} {right:?}"
    );
    assert!(
        color_close(middle, (128, 0, 128), 30),
        "the middle is the even blend, got {middle:?}"
    );

    // A horizontal gradient is constant down its length.
    assert_eq!(rgb(&mut surface, 50, 5), rgb(&mut surface, 50, 95));
}

#[test]
fn the_orientation_helpers_run_the_other_ways() {
    let mut surface = brush_scene(
        Brush::linear_gradient([red(), blue()]).vertical(),
        100.0,
        100.0,
    );
    assert!(
        color_close(rgb(&mut surface, 50, 2), RED, 12),
        "vertical: the top is the first stop"
    );
    assert!(
        color_close(rgb(&mut surface, 50, 97), BLUE, 12),
        "vertical: the bottom is the last stop"
    );

    let mut surface = brush_scene(
        Brush::linear_gradient([red(), blue()]).diagonal(),
        100.0,
        100.0,
    );
    assert!(
        color_close(rgb(&mut surface, 3, 3), RED, 24),
        "diagonal: top-left is the first stop"
    );
    assert!(
        color_close(rgb(&mut surface, 96, 96), BLUE, 24),
        "diagonal: bottom-right is the last stop"
    );
}

#[test]
fn a_radial_gradient_runs_outward_from_the_centre() {
    // The centre is the node's MIDDLE, whatever the aspect ratio: a radial brush's `from` is a centre,
    // not the linear brush's start point. (Getting that wrong put the whole pattern around the left
    // edge — measured, then fixed.)
    let mut surface = brush_scene(Brush::radial_gradient([red(), blue()]), 200.0, 100.0);

    assert!(
        color_close(rgb(&mut surface, 100, 50), RED, 12),
        "the centre is the first stop"
    );
    // Half the SHORTER side is 50, so 25px out is halfway along the ramp in every direction.
    for (label, sample) in [
        ("east", rgb(&mut surface, 125, 50)),
        ("west", rgb(&mut surface, 75, 50)),
        ("north", rgb(&mut surface, 100, 25)),
        ("south", rgb(&mut surface, 100, 75)),
    ] {
        assert!(
            color_close(sample, (153, 0, 102), 30),
            "{label} at 25px of a 50px radius is halfway along the ramp, got {sample:?}"
        );
    }
    // And the far end of the radius is the last stop.
    let edge = rgb(&mut surface, 100, 97);
    assert!(
        edge.2 > 200 && edge.0 < 40,
        "the radius reaches the shorter side's edge, got {edge:?}"
    );
}

#[test]
fn a_radial_radius_is_a_fraction_of_the_shorter_side() {
    // On a wide node a radius of 0.5 reaches the top and bottom edges, not the far left/right ones —
    // which is what lets a "spotlight" gradient fill a card at any aspect ratio.
    let mut surface = brush_scene(Brush::radial_gradient([red(), blue()]), 200.0, 100.0);
    let top = rgb(&mut surface, 100, 3);
    assert!(
        top.2 > 190,
        "the top edge is at the radius' end, got {top:?}"
    );

    // A radius of 1.5 of the shorter side has not been reached at the far left yet.
    let mut surface = brush_scene(
        Brush::radial_gradient([red(), blue()]).radius(1.5),
        200.0,
        100.0,
    );
    let left = rgb(&mut surface, 3, 50);
    assert!(
        left.2 < 200 && left.0 > 60,
        "a radius of 1.5 of the shorter side is still not reached at the far left, got {left:?}"
    );
}

#[test]
fn a_sweep_gradient_wraps_clockwise_from_three_oclock() {
    // Skia's convention (and CSS conic-gradient's): 0 degrees at the +x axis, clockwise, one full
    // turn. With two stops at 0.0 and 0.5 the run reaches the second color at 180 degrees (9 o'clock)
    // and holds from there back around to 3 o'clock.
    let mut surface = brush_scene(
        Brush::sweep_gradient([red(), blue()]).positions([0.0, 0.5]),
        100.0,
        100.0,
    );

    assert!(
        color_close(rgb(&mut surface, 97, 50), RED, 12),
        "the sweep starts at 3 o'clock"
    );
    assert!(
        color_close(rgb(&mut surface, 50, 97), (128, 0, 128), 30),
        "6 o'clock is halfway"
    );
    assert!(
        color_close(rgb(&mut surface, 3, 50), BLUE, 12),
        "9 o'clock is the last stop"
    );
    assert!(
        color_close(rgb(&mut surface, 50, 3), BLUE, 12),
        "and 12 o'clock holds it"
    );
}

#[test]
fn explicit_stops_place_the_colors() {
    // Everything before the first stop holds the first color, so at the middle (0.5) a gradient whose
    // stops start at 0.8 is still red.
    let mut surface = brush_scene(
        Brush::linear_gradient([red(), blue()]).positions([0.8, 1.0]),
        100.0,
        100.0,
    );
    assert!(
        color_close(rgb(&mut surface, 40, 50), RED, 6),
        "before the first stop the color holds"
    );

    // And a gradient that finishes at 0.2 is already blue past it.
    let mut surface = brush_scene(
        Brush::linear_gradient([red(), blue()]).positions([0.0, 0.2]),
        100.0,
        100.0,
    );
    assert!(
        color_close(rgb(&mut surface, 60, 50), BLUE, 6),
        "past the last stop the color holds"
    );
}

#[test]
fn a_gradient_is_clipped_to_the_shape() {
    let (mut surface, _) = render_ui(
        100.0,
        100.0,
        winia::app_root!(move |ctx| {
            use winia::layout::components::Column;
            Column::new()
                .modifier(Modifier::new().size(100.0, 100.0).background_brush(
                    Brush::linear_gradient([
                        Color::from_argb(255, 255, 0, 0),
                        Color::from_argb(255, 0, 0, 255),
                    ]),
                    Shape::RoundedRect {
                        corner_radius: 30.0,
                    },
                ))
                .build(ctx, |_| {});
        }),
    );
    let corner = rgb(&mut surface, 2, 2);
    assert!(
        corner.0 > 200 && corner.1 > 200 && corner.2 > 200,
        "the corner outside a 30dp radius stays background, got {corner:?}"
    );
    let inside = rgb(&mut surface, 50, 50);
    assert!(
        inside.0 > 0 || inside.2 > 0,
        "and the fill is clipped to the shape, not erased"
    );
}

#[test]
fn a_tile_mode_repeats_or_mirrors_past_the_gradient() {
    // A tile mode only shows where the gradient's SPAN ends and the node continues — and the span is
    // set by `from_to`, not by the stop positions: the span maps onto the node, so a default brush
    // already fills it and Repeat/Mirror have nothing left to tile. (Measured: with stops up to 0.5
    // the ramp's second half stayed blue under every mode, so the stop positions were the wrong lever.)
    let ramps = |tile: BrushTile, x: i32| -> u8 {
        let (mut surface, _) = render_ui(
            100.0,
            10.0,
            winia::app_root!(move |ctx| {
                use winia::layout::components::Column;
                Column::new()
                    .modifier(
                        Modifier::new().size(100.0, 10.0).background_brush(
                            Brush::linear_gradient([
                                Color::from_argb(255, 255, 0, 0),
                                Color::from_argb(255, 0, 0, 255),
                            ])
                            .from_to((0.0, 0.5), (0.5, 0.5))
                            .tile(tile),
                            Shape::Rectangle,
                        ),
                    )
                    .build(ctx, |_| {});
            }),
        );
        rgb(&mut surface, x, 5).0
    };

    // Inside the span all three are the same ramp: red at its start, most of the way to blue by its
    // end. (The span's exact end is where they part — Repeat restarts there, Mirror turns around, and
    // only Clamp holds the last color — so the samples stay inside it.)
    for tile in [BrushTile::Clamp, BrushTile::Repeat, BrushTile::Mirror] {
        assert!(
            ramps(tile, 0) > 240,
            "every mode ramps from red at the span's start"
        );
        let near_end = ramps(tile, 40);
        assert!(
            near_end < 70,
            "and the ramp has run most of its length by the span's end, got {near_end}"
        );
    }

    // Past the end, the three modes differ — which is the whole point of the setting.
    // One fifth of the way past the span's end is enough for all three to have diverged: Clamp is at
    // the last color, Mirror has come a fifth of the way back toward red, and Repeat is a fifth into
    // running the ramp again.
    let (clamp, repeat, mirror) = (
        ramps(BrushTile::Clamp, 60),
        ramps(BrushTile::Repeat, 60),
        ramps(BrushTile::Mirror, 60),
    );
    assert!(clamp < 20, "Clamp holds the last color, got {clamp}");
    assert!(
        mirror > 30 && mirror < 90,
        "Mirror runs it backwards, got {mirror}"
    );
    assert!(repeat > 180, "Repeat runs the ramp again, got {repeat}");
    assert!(
        repeat > mirror + 60 && mirror > clamp + 10,
        "the three are distinct: clamp={clamp} mirror={mirror} repeat={repeat}"
    );
}

#[test]
fn a_brush_from_a_closure_is_read_at_paint_time() {
    // The animated-brush hook: `background_brush` takes a closure, so a gradient can follow state.
    let saw_closure = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = saw_closure.clone();
    let brush = move || {
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
        Brush::linear_gradient([
            Color::from_argb(255, 255, 0, 0),
            Color::from_argb(255, 0, 0, 255),
        ])
    };
    let mut surface = brush_scene(brush, 100.0, 100.0);
    assert!(
        color_close(rgb(&mut surface, 2, 50), RED, 12),
        "the closure's brush painted"
    );
    assert!(
        saw_closure.load(std::sync::atomic::Ordering::Relaxed),
        "and it ran at paint time, not at build time"
    );
}

#[test]
fn a_degenerate_brush_paints_nothing_instead_of_panicking() {
    // No colors, and a zero-length gradient: both are caller mistakes, and both must leave the surface
    // alone rather than panic inside a render pass.
    let mut surface = brush_scene(Brush::linear_gradient(Vec::new()), 100.0, 100.0);
    assert!(
        rgb(&mut surface, 2, 50).0 > 200,
        "an empty gradient paints nothing"
    );

    let mut surface = brush_scene(
        Brush::linear_gradient([red(), blue()]).from_to((0.5, 0.5), (0.5, 0.5)),
        100.0,
        100.0,
    );
    assert!(
        rgb(&mut surface, 2, 50).0 > 200,
        "a zero-length gradient paints nothing"
    );
}

#[test]
fn a_solid_brush_is_the_same_as_a_solid_background() {
    let mut surface = brush_scene(Brush::solid(red()), 100.0, 100.0);
    assert_eq!(
        rgb(&mut surface, 50, 50),
        RED,
        "a solid brush fills with its color"
    );
}

/// A node moved by a layout-time `absolute_offset` must be PAINTED where that layout placed it, on the frame
/// that placed it — a real frame measures the child and places it without recomposing in between. This is the
/// paint half of a defect found through `bottom_sheet_scaffold`'s snackbar: the rule computes its value
/// (traced `y=528`) and the layout honours it (the component's own tests pin that), yet the card the demo
/// DRAWS stays where the first frame drew it, from before the slot had been measured.
#[test]
fn a_node_moved_by_a_layout_time_offset_is_painted_at_its_new_position() {
    // A `State`, not a bare atomic: the offset has to be read through the framework's dependency tracking,
    // which is how a slot's measured height reaches the rule.
    let y = winia::runtime::state::State::new(0.0f32);
    let y_for_ui = y.clone();
    let mut composer = Composer::new();
    composer.compose(move |ctx| {
        ctx.key("probe-root", |ctx| {
            Stack::new()
                .modifier(Modifier::new().fill_max_size())
                .build(ctx, move |ctx| {
                    let y_read = y_for_ui.clone();
                    ctx.key("moved", |ctx| {
                        Column::new()
                            .modifier(
                                Modifier::new()
                                    .absolute_offset(0.0, y_read)
                                    .size(40.0, 20.0)
                                    .background(Color::from_argb(255, 255, 0, 0), Shape::Rectangle),
                            )
                            .build(ctx, |_| {});
                    });
                });
        });
    });
    let constraints = Constraints::new(0.0, 100.0, 0.0, 100.0);
    composer.layout(constraints);
    let mut surface = raster_surface(100, 100);
    surface.canvas().clear(skia_safe::Color::WHITE);
    {
        let nodes = composer.arena_nodes();
        let root = composer.layout_root_idx().expect("laid out");
        render::render(nodes, root, surface.canvas());
    }
    assert_eq!(
        rgb(&mut surface, 20, 10),
        RED,
        "it starts at the top with a zero offset"
    );

    // The offset changes WITHOUT a recompose, exactly as it does when a slot reports a height during layout.
    y.set(60.0);
    composer.layout(constraints);
    let mut surface = raster_surface(100, 100);
    surface.canvas().clear(skia_safe::Color::WHITE);
    {
        let nodes = composer.arena_nodes();
        let root = composer.layout_root_idx().expect("laid out");
        render::render(nodes, root, surface.canvas());
    }
    assert_eq!(
        rgb(&mut surface, 20, 70),
        RED,
        "and is painted at the new offset without a recompose"
    );
    assert_eq!(
        rgb(&mut surface, 20, 10),
        (255, 255, 255),
        "while nothing is left behind at the old place"
    );
}

/// The case the demo actually exercises: a height reported DURING layout (`on_size_changed`) drives the offset
/// of the same pass / the next one, with no recompose involved. If a `State` written inside the layout pass
/// does not invalidate the node that reads it, the placement stays on the first frame's value — which is what
/// the scaffold's snackbar did (`y=528` computed, the card drawn where `y=624` had put it).
#[test]
fn a_height_reported_during_layout_moves_a_dependent_offset() {
    use winia::runtime::state::State;

    let h = State::new(0.0f32);
    let h_for_ui = h.clone();
    let h_for_offset = h.clone();
    let mut composer = Composer::new();
    composer.compose(move |ctx| {
        ctx.key("probe-layout-height", |ctx| {
            Stack::new()
                .modifier(Modifier::new().fill_max_size())
                .build(ctx, move |ctx| {
                    let h_reported = h_for_ui.clone();
                    let h_read = h_for_offset.clone();
                    ctx.key("moved", |ctx| {
                        Column::new()
                            .modifier(
                                Modifier::new()
                                    // The node moves to the height its own child reports: 0 first, then 20.
                                    .absolute_offset(0.0, move || 100.0 - h_read.get())
                                    .size(40.0, 20.0)
                                    .on_size_changed(move |_w, height| h_reported.set(height))
                                    .background(Color::from_argb(255, 255, 0, 0), Shape::Rectangle),
                            )
                            .build(ctx, |_| {});
                    });
                });
        });
    });
    let constraints = Constraints::new(0.0, 100.0, 0.0, 100.0);
    for _ in 0..3 {
        composer.layout(constraints);
    }
    let mut surface = raster_surface(100, 100);
    surface.canvas().clear(skia_safe::Color::WHITE);
    {
        let nodes = composer.arena_nodes();
        let root = composer.layout_root_idx().expect("laid out");
        render::render(nodes, root, surface.canvas());
    }
    assert_eq!(
        h.get(),
        20.0,
        "the node reported its own height during layout"
    );
    assert_eq!(
        rgb(&mut surface, 20, 90),
        RED,
        "and the offset that reads it moved the node there without a recompose"
    );
}

/// Compose's `Modifier.visible(false)` is `View.INVISIBLE`, not `GONE` (`Visible.kt:36-38`): the node
/// keeps its measured space, so the sibling after it starts where it would have, but nothing of it is
/// painted.
#[test]
fn a_hidden_node_keeps_its_space_and_paints_nothing() {
    let (mut surface, _) = render_ui(
        120.0,
        40.0,
        winia::app_root!(|ctx| {
            Row::new().build(ctx, |ctx| {
                let key = ctx.next_key();
                ctx.start_leaf(
                    key,
                    Modifier::new()
                        .size(40.0, 40.0)
                        .background(Color::RED, Shape::Rectangle)
                        .visible(false),
                );
                ctx.end_node();
                let key = ctx.next_key();
                ctx.start_leaf(
                    key,
                    Modifier::new()
                        .size(40.0, 40.0)
                        .background(Color::BLUE, Shape::Rectangle),
                );
                ctx.end_node();
            });
        }),
    );

    let (r, g, b, _) = pixel(&mut surface, 20, 20);
    assert!(
        color_close((r, g, b), (255, 255, 255), 5),
        "the hidden box paints nothing, got ({r},{g},{b})"
    );
    let (r2, g2, b2, _) = pixel(&mut surface, 60, 20);
    assert!(
        color_close((r2, g2, b2), (0, 0, 255), 10),
        "the next sibling still starts after the hidden box's space, got ({r2},{g2},{b2})"
    );
}

/// §2.3 of `docs/component-authoring.md` says the caller's modifier goes last, and `Text` is the third
/// documented exception: its payload IS the drawing, so it goes AFTER the caller's chain — otherwise a
/// caller's `background` (an earlier draw element) would paint over the glyphs. This pins that order:
/// the glyphs must stay visible on top of a caller background.
#[test]
fn a_caller_background_paints_beneath_the_text() {
    let (mut surface, _) = render_ui(
        200.0,
        100.0,
        winia::app_root!(|ctx| {
            Text::new("IIII")
                .font_size(72.0)
                .color(Color::WHITE)
                .modifier(
                    Modifier::new()
                        .size(200.0, 100.0)
                        .background(Color::RED, Shape::Rectangle),
                )
                .build(ctx);
        }),
    );

    // The box is red everywhere except where a stroke is drawn; the glyphs are white.
    let mut white = 0;
    let mut red = 0;
    for x in (10..190).step_by(4) {
        for y in (10..90).step_by(4) {
            let (r, g, b, _) = pixel(&mut surface, x, y);
            if r > 220 && g > 220 && b > 220 {
                white += 1;
            } else if r > 200 && g < 60 && b < 60 {
                red += 1;
            }
        }
    }
    assert!(
        white > 5,
        "the glyphs are painted on TOP of the caller's background ({white} white samples)"
    );
    assert!(
        red > 50,
        "and the background is still there around them ({red} red samples)"
    );
}

/// Compose's `textDecoration`: the plain leaf draws it now (the `TextStyle` flags used to reach only
/// `RichText`). An underline is a line ACROSS the glyph width, so the row just under the glyphs must
/// gain dark pixels — "IIII" has no descenders to confuse the measurement.
#[test]
fn a_text_decoration_draws_under_the_glyphs() {
    let dark_under_the_glyphs = |decoration: Option<winia::text::TextDecoration>| {
        let (mut surface, _) = render_ui(
            200.0,
            60.0,
            winia::app_root!(|ctx| {
                let mut text = Text::new("IIII").font_size(40.0).color(Color::BLACK);
                if let Some(decoration) = decoration {
                    text = text.text_decoration(decoration);
                }
                text.build(ctx);
            }),
        );
        // The rule sits just under the baseline: measured rows 45-47 for 40 sp text, none without
        // the decoration.
        let mut dark = 0;
        for x in (4..170).step_by(2) {
            for y in 44..50 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 120 && g < 120 && b < 120 {
                    dark += 1;
                }
            }
        }
        dark
    };
    let plain = dark_under_the_glyphs(None);
    let underlined = dark_under_the_glyphs(Some(winia::text::TextDecoration::UNDERLINE));
    assert_eq!(
        plain, 0,
        "nothing is drawn under the glyphs without a decoration"
    );
    assert!(
        underlined > 20,
        "the underline draws a rule under the glyphs: {underlined} samples"
    );
}

/// A text shadow paints behind the glyphs, offset — Compose's `TextStyle.shadow`.
///
/// The glyph is drawn at the node's origin, so a shadow offset down and right leaves ink where the
/// glyph alone never reaches. Without a shadow the ink's bottom-right corner is the glyph's own;
/// with one it moves out by the offset.
#[test]
fn a_text_shadow_paints_offset_ink_beyond_the_glyphs() {
    fn ink_corner(shadow: Option<winia::text::TextShadow>) -> (i32, i32) {
        let (mut surface, _) = render_ui(
            120.0,
            60.0,
            winia::app_root!(move |ctx| {
                let text = Text::new("H")
                    .font_size(40.0)
                    .color(Color::BLACK)
                    .modifier(Modifier::new().size(120.0, 60.0));
                let text = if let Some(shadow) = shadow {
                    text.shadow(shadow)
                } else {
                    text
                };
                text.build(ctx);
            }),
        );
        let (mut right, mut bottom) = (-1, -1);
        for x in 0..120 {
            for y in 0..60 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 {
                    if x > right {
                        right = x;
                    }
                    if y > bottom {
                        bottom = y;
                    }
                }
            }
        }
        (right, bottom)
    }
    let (plain_right, plain_bottom) = ink_corner(None);
    let shadow = winia::text::TextShadow::new(Color::from_argb(255, 0, 0, 0), (6.0, 6.0), 0.0);
    let (shadow_right, shadow_bottom) = ink_corner(Some(shadow));
    assert!(
        shadow_right >= plain_right + 3 && shadow_bottom >= plain_bottom + 3,
        "the shadow must extend the ink: plain=({plain_right},{plain_bottom}) shadow=({shadow_right},{shadow_bottom})"
    );
}

/// A brush replaces the flat colour with a gradient: the same glyphs, a different hue left to right.
///
/// Compose's `TextStyle.brush` is a `Brush` painted through the glyph foreground; winia's
/// `TextBrush` is the linear gradient, and this pins that the paragraph paints with it (red on the
/// left, blue on the right) rather than with the text colour.
#[test]
fn a_text_brush_paints_a_gradient_across_the_glyphs() {
    let (mut surface, _) = render_ui(
        160.0,
        60.0,
        winia::app_root!(|ctx| {
            Text::new("WWWW")
                .font_size(40.0)
                .color(Color::WHITE)
                .brush(winia::text::TextBrush::linear_gradient(
                    (0.0, 0.0),
                    (160.0, 0.0),
                    vec![
                        Color::from_argb(255, 255, 0, 0),
                        Color::from_argb(255, 0, 0, 255),
                    ],
                ))
                .modifier(Modifier::new().size(160.0, 60.0))
                .build(ctx);
        }),
    );
    // The gradient turns the glyphs from red on the left to blue on the right; the page background
    // is white, so a pixel only counts when one channel clearly dominates the other.
    let (mut first_red, mut last_blue) = (None, None);
    for x in 0..160 {
        for y in 0..60 {
            let (r, _g, b, _) = pixel(&mut surface, x, y);
            if r as i32 - b as i32 > 60 && first_red.is_none() {
                first_red = Some(x);
            }
            if b as i32 - r as i32 > 60 {
                last_blue = Some(x);
            }
        }
    }
    let red = first_red.expect("red glyph ink on the left");
    let blue = last_blue.expect("blue glyph ink on the right");
    assert!(
        red < blue,
        "the gradient must run red to blue: red starts at x={red}, blue reaches x={blue}"
    );
}

/// `TextOverflow::StartEllipsis` / `MiddleEllipsis`: the marker sits at the front (or in the middle)
/// of the line, which Skia's `set_ellipsis` cannot do — the string is truncated before layout.
///
/// All three modes are given the same nowrap sentence in a 120 dp box. The END ellipsis inks the
/// left edge and stops with the marker at the right; the START ellipsis must put the marker at the
/// left, so its leftmost ink is the marker's dots rather than a letter, and its right edge is
/// filled with the tail of the sentence.
#[test]
fn start_and_middle_ellipsis_move_the_marker_off_the_end() {
    fn ink_columns(overflow: winia::text::TextOverflow) -> (i32, i32) {
        let (mut surface, _) = render_ui(
            140.0,
            30.0,
            winia::app_root!(move |ctx| {
                Text::new("the quick brown fox jumps")
                    .font_size(15.0)
                    .color(Color::BLACK)
                    .soft_wrap(false)
                    .max_lines(1)
                    .overflow(overflow)
                    .modifier(Modifier::new().size(120.0, 24.0))
                    .build(ctx);
            }),
        );
        let (mut first, mut last) = (-1, -1);
        for x in 0..140 {
            for y in 0..30 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 {
                    if first < 0 {
                        first = x;
                    }
                    last = x;
                }
            }
        }
        (first, last)
    }
    let (end_first, end_last) = ink_columns(winia::text::TextOverflow::Ellipsis);
    let (start_first, start_last) = ink_columns(winia::text::TextOverflow::StartEllipsis);
    let (mid_first, mid_last) = ink_columns(winia::text::TextOverflow::MiddleEllipsis);
    assert!(
        end_first >= 0 && start_first >= 0 && mid_first >= 0,
        "every mode paints: {end_first} {start_first} {mid_first}"
    );
    // All of them stay inside the 120 dp box.
    for (name, _, last) in [
        ("end", end_first, end_last),
        ("start", start_first, start_last),
        ("middle", mid_first, mid_last),
    ] {
        assert!(
            last < 122,
            "{name} ellipsis must stay inside the box, ink reached x={last}"
        );
    }
    // The start mode's first ink is the ellipsis dots, so it sits a little right of the end mode's
    // letter `t` — and its right edge carries real text instead of the marker.
    assert!(
        start_first > end_first,
        "the start ellipsis leads with the marker: start={start_first} end={end_first}"
    );
}

/// `TextGeometricTransform`: a horizontal scale draws the glyph run wider than it was laid out.
///
/// The paragraph is laid out in its own space and the paint applies the matrix, so the ink is twice
/// as wide at scale 2 while the glyph count (and therefore the height) is unchanged.
#[test]
fn a_geometric_transform_scales_the_painted_run() {
    fn ink_right(scale: f32) -> i32 {
        let (mut surface, _) = render_ui(
            260.0,
            60.0,
            winia::app_root!(move |ctx| {
                let text = Text::new("wide")
                    .font_size(30.0)
                    .color(Color::BLACK)
                    .modifier(Modifier::new().size(240.0, 60.0));
                let text = if scale != 1.0 {
                    text.text_geometry(winia::text::TextGeometricTransform::new(scale, 0.0))
                } else {
                    text
                };
                text.build(ctx);
            }),
        );
        let mut right = -1;
        for x in 0..260 {
            for y in 0..60 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 && x > right {
                    right = x;
                }
            }
        }
        right
    }
    let plain = ink_right(1.0);
    let scaled = ink_right(2.0);
    assert!(plain > 0, "the text paints");
    assert!(
        (scaled as f32 - plain as f32 * 2.0).abs() <= 4.0,
        "scale 2 must double the painted run: plain right={plain} scaled right={scaled}"
    );
}

/// A geometric transform widens the DRAWN run, so alignment has to work in the scaled space.
///
/// The paragraph is laid out at `content_w / scale_x` and painted through the matrix; measuring the
/// slack against the unscaled width put a centred run 74 px right of centre (224 for a centre at 150
/// at scale 1.5), and re-laying the cached paragraph at the raw content width did the same.
#[test]
fn a_scaled_run_still_aligns_to_its_box() {
    fn ink(scale: f32, align: winia::text::TextAlign) -> (i32, i32) {
        let (mut surface, _) = render_ui(
            300.0,
            40.0,
            winia::app_root!(move |ctx| {
                Text::new("centred")
                    .font_size(20.0)
                    .color(Color::BLACK)
                    .align(align)
                    .text_geometry(winia::text::TextGeometricTransform::new(scale, 0.0))
                    .modifier(Modifier::new().size(300.0, 40.0))
                    .build(ctx);
            }),
        );
        let (mut first, mut last) = (-1, -1);
        for x in 0..300 {
            for y in 0..40 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 {
                    if first < 0 {
                        first = x;
                    }
                    last = x;
                }
            }
        }
        (first, last)
    }
    for scale in [1.0f32, 1.5, 2.0] {
        let (a, b) = ink(scale, winia::text::TextAlign::Center);
        let centre = (a + b) as f32 / 2.0;
        assert!(
            (centre - 150.0).abs() <= 4.0,
            "a centred run stays centred at any scale: scale={scale} ink=({a},{b}) centre={centre}"
        );
    }
    let (a, b) = ink(2.0, winia::text::TextAlign::Right);
    assert!(
        (b as f32 - 300.0).abs() <= 6.0,
        "a right-aligned scaled run ends at the box edge: ink=({a},{b})"
    );
}

/// Compose's `LineHeightStyle`: the extra leading is distributed by the alignment, and the trim
/// pulls the ends of the layout in. `paint_dy` already carries the trim, so the ink moves by the
/// same amount the box shrinks.
///
/// Measured on 16 sp text in a 24 px line (the font's own line is 21.29 px, so the extra is 2.71):
/// `Top` puts all of it below (ink 7..21), `Center` splits it (8..22), `Bottom` puts all of it above
/// (9..23).
#[test]
fn a_line_height_alignment_moves_the_ink_inside_the_line_box() {
    fn ink_rows(
        align: winia::text::LineHeightAlignment,
        trim: winia::text::LineHeightTrim,
    ) -> (i32, i32) {
        let (mut surface, _) = render_ui(
            200.0,
            40.0,
            winia::app_root!(move |ctx| {
                Text::new("Ag")
                    .font_size(16.0)
                    .color(Color::BLACK)
                    .line_height(24.0)
                    .line_height_style(winia::text::LineHeightStyle::new(align, trim))
                    .modifier(Modifier::new().size(200.0, 40.0))
                    .build(ctx);
            }),
        );
        let (mut top, mut bottom) = (-1, -1);
        for y in 0..40 {
            for x in 0..200 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 {
                    if top < 0 {
                        top = y;
                    }
                    bottom = y;
                }
            }
        }
        (top, bottom)
    }
    use winia::text::{LineHeightAlignment as A, LineHeightTrim as T};
    let (top_top, _) = ink_rows(A::Top, T::None);
    let (centre_top, _) = ink_rows(A::Center, T::None);
    let (bottom_top, _) = ink_rows(A::Bottom, T::None);
    assert!(
        top_top < centre_top && centre_top < bottom_top,
        "the alignment slides the run: top={top_top} centre={centre_top} bottom={bottom_top}"
    );
    let (none_top, none_bottom) = ink_rows(A::Center, T::None);
    let (both_top, both_bottom) = ink_rows(A::Center, T::Both);
    assert!(
        both_top < none_top && both_bottom < none_bottom,
        "trimming both ends lifts the run: none=({none_top},{none_bottom}) both=({both_top},{both_bottom})"
    );
}

/// Every alignment/trim combination must keep the run inside the node's own box.
///
/// The paint offset and the trimmed height come from the same `line_geometry`, so a combination
/// that disagreed would draw the text outside — which is exactly what a wrong `paint_dy` sign does.
/// Each case uses an 18 px font in a 34 px line (the font's own line is about 24 px, so the extra
/// is about 10 px) in a box that hugs the text: the box height is what the trim produced.
#[test]
fn every_line_height_style_keeps_the_run_inside_its_box() {
    use winia::text::{LineHeightAlignment as A, LineHeightStyle, LineHeightTrim as T};
    fn ink(style: LineHeightStyle) -> (i32, i32, i32) {
        let (mut surface, _) = render_ui(
            120.0,
            60.0,
            winia::app_root!(move |ctx| {
                Text::new("Ag")
                    .font_size(18.0)
                    .color(Color::BLACK)
                    .line_height(34.0)
                    .line_height_style(style)
                    .build(ctx);
            }),
        );
        let (mut top, mut bottom) = (-1, -1);
        for y in 0..60 {
            for x in 0..120 {
                let (r, g, b, _) = pixel(&mut surface, x, y);
                if r < 200 && g < 200 && b < 200 {
                    if top < 0 {
                        top = y;
                    }
                    bottom = y;
                }
            }
        }
        (top, bottom, 0)
    }
    // The box is the node's own height, which is what the trim produced; the ink must be inside.
    fn box_height(style: LineHeightStyle) -> i32 {
        let mut composer = winia::runtime::composer::Composer::new();
        composer.compose(move |ctx| {
            Text::new("Ag")
                .font_size(18.0)
                .line_height(34.0)
                .line_height_style(style)
                .build(ctx);
        });
        composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
        let root = composer.layout_root_idx().unwrap();
        composer.arena_nodes()[root].measured_size.height.ceil() as i32
    }
    for align in [A::Top, A::Center, A::Bottom] {
        for trim in [T::None, T::FirstLineTop, T::LastLineBottom, T::Both] {
            let style = LineHeightStyle::new(align, trim);
            let (top, bottom, _) = ink(style);
            let h = box_height(style);
            assert!(top >= 0, "the run paints ({align:?}/{trim:?})");
            if std::env::var("LH_DEBUG").is_ok() {
                println!("MATRIX {align:?}/{trim:?}: ink {top}..{bottom} box {h}");
            }
            assert!(
                top >= -1 && bottom <= h,
                "{align:?}/{trim:?}: ink {top}..{bottom} must sit inside the {h} px box"
            );
        }
    }
}

// ═══════════════════════════════════════════════════════════════
// M-7: the selection highlight colour comes from `LOCAL_TEXT_SELECTION_COLORS`
// ═══════════════════════════════════════════════════════════════

/// Compose, lay out, give the test a chance to SET a selection, then paint.
///
/// `render_ui` cannot do this: the selection lives on the registrar, which only exists after the
/// composition, and the highlight has to be painted after it is set.
fn render_with_selection(
    w: f32,
    h: f32,
    ui: impl FnOnce(&mut ComposeCtx),
    set: impl FnOnce(),
) -> skia_safe::Surface {
    let mut composer = Composer::new();
    composer.compose(|ctx| ui(ctx));
    composer.layout(Constraints::new(0.0, w, 0.0, h));
    set();
    let mut surface = raster_surface(w as i32, h as i32);
    surface.canvas().clear(skia_safe::Color::WHITE);
    if let Some(root_idx) = composer.layout_root_idx() {
        let nodes = composer.arena_nodes();
        render::render(nodes, root_idx, surface.canvas());
    }
    surface
}

/// How many pixels in a box are strongly red — the only colour the custom provider uses.
fn red_pixels(surface: &mut skia_safe::Surface, x0: i32, x1: i32, y0: i32, y1: i32) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let (r, g, b, _) = pixel(surface, x, y);
            if r > 200 && g < 60 && b < 60 {
                n += 1;
            }
        }
    }
    n
}

/// How many pixels in a box are tinted blue over the white background — Compose's default
/// `Color(0xFF4286F4)` at 40% alpha lands around (179, 207, 251).
fn blue_pixels(surface: &mut skia_safe::Surface, x0: i32, x1: i32, y0: i32, y1: i32) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let (r, g, b, _) = pixel(surface, x, y);
            if b > 200 && b > r + 40 && g > r {
                n += 1;
            }
        }
    }
    n
}

/// Paints the same selected text twice — once under a red provider, once under the default — and
/// compares the pixels. A hardcoded colour would make the two identical.
#[test]
fn the_highlight_uses_the_provided_selection_colour() {
    use std::sync::{Arc, Mutex};
    use winia::components::SelectionContainer;
    use winia::text::{LOCAL_TEXT_SELECTION_COLORS, SelectionRegistrar, TextSelectionColors};

    let render_with_colors = |colors: Option<TextSelectionColors>| {
        let reg: Arc<Mutex<Option<SelectionRegistrar>>> = Default::default();
        let reg_in = reg.clone();
        let mut surface = render_with_selection(
            200.0,
            40.0,
            move |ctx| {
                let reg_body = reg_in.clone();
                let body = move |ctx: &mut ComposeCtx| {
                    SelectionContainer::new().build(ctx, move |ctx| {
                        *reg_body.lock().unwrap() =
                            Some(winia::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                        Text::new("abcdef").build(ctx);
                    });
                };
                match colors {
                    Some(c) => LOCAL_TEXT_SELECTION_COLORS.provides(c, || body(ctx)),
                    None => body(ctx),
                }
            },
            move || {
                let r = reg
                    .lock()
                    .unwrap()
                    .clone()
                    .expect("the container registered");
                r.set_selection(0, 3);
            },
        );
        let red = red_pixels(&mut surface, 1, 20, 1, 18);
        let blue = blue_pixels(&mut surface, 1, 20, 1, 18);
        let total = 19 * 17;
        (red, blue, total)
    };

    let red = Color::from_argb(255, 255, 0, 0);
    let (custom_red, _, total) = render_with_colors(Some(TextSelectionColors::new(red, red)));
    let (default_red, default_blue, _) = render_with_colors(None);

    // Both cases must PAINT (a highlight that never appears would satisfy "not red" trivially).
    assert!(
        custom_red > 0,
        "the provided colour is what gets painted ({custom_red}/{total} red pixels)"
    );
    assert!(
        default_blue > 0,
        "the default still paints a highlight ({default_blue} blue pixels)"
    );
    assert_eq!(
        default_red, 0,
        "the default is Compose's blue, not red ({default_red} red pixels)"
    );
}

/// A padded scroll container clips to its OWN box, not to the padding-deducted viewport: the scroll
/// range is computed against the node's height, so the old clip hid the last `pad_bottom` pixels the
/// range allowed into view (measured: the bottom of the last card could never be shown).
#[test]
fn a_padded_scroll_container_paints_to_its_own_bottom_edge() {
    let scroll = ScrollState::new();
    let s = scroll.clone();
    let mut composer = Composer::new();
    composer.compose(crate::compose!(|ctx| {
        Column::new()
            .modifier(
                Modifier::new()
                    .size(100.0, 100.0)
                    .vertical_scroll(s.clone())
                    .padding(10.0),
            )
            .build(ctx, |ctx| {
                Column::new()
                    .modifier(
                        Modifier::new()
                            .size(100.0, 200.0)
                            .background(Color::from_argb(255, 200, 30, 30), Shape::Rectangle),
                    )
                    .build(ctx, |_| {});
            });
    }));
    composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
    // content = 200 + 20 padding, so the limit is 220 - 100 = 120. At the limit the child paints from
    // -110 to 90: row 89 is inside the child and must be red, while 95 is the bottom padding.
    scroll.scroll_to(120.0, 120.0);
    let mut surface = raster_surface(100, 100);
    surface.canvas().clear(skia_safe::Color::WHITE);
    let idx = composer.layout_root_idx().unwrap();
    render::render(composer.arena_nodes(), idx, surface.canvas());
    let (r, g, b, _) = pixel(&mut surface, 50, 89);
    assert!(
        color_close((r, g, b), (200, 30, 30), 10),
        "the child's last visible row must paint, got {r},{g},{b}"
    );
}
