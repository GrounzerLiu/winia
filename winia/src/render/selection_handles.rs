//! Drawing the two selection handles.
//!
//! They are drawn with the CONTENT (after `render_pass1` returns), not per node: a handle belongs to
//! the selection, and its two ends can live in different runs. Compose keeps them in an overlay layer
//! for the same reason; here the pass simply runs last on the same canvas.

use crate::layout::node::LayoutNode;
use crate::layout::selection_handles::selection_handle_points;
use crate::text::selection::SelectionRegistrar;
use skia_safe::{Canvas, Paint};

/// The handle box edge in logical pixels — Compose's `HandleWidth`/`HandleHeight` (25.dp).
pub(crate) const HANDLE_SIZE: f32 = 25.0;
/// The bulb radius (half the box) — also the grab radius around the bulb centre.
pub(crate) const HANDLE_RADIUS: f32 = HANDLE_SIZE / 2.0;

pub(crate) fn draw(nodes: &[LayoutNode], root: usize, canvas: &Canvas) {
    let mut seen: Vec<SelectionRegistrar> = Vec::new();
    for idx in 0..nodes.len() {
        let Some(reg) = nodes[idx].registrar.borrow().as_ref().cloned() else {
            continue;
        };
        if seen.iter().any(|r| r.is_same(&reg)) {
            continue;
        }
        seen.push(reg.clone());
        // Handles belong to the field the user is working in: an unfocused field keeps its selection
        // highlight, but not its grab dots (Compose hides them with the focus).
        if !(nodes[idx].focused || nodes[idx].display_focused.get()) {
            continue;
        }
        let Some(points) = selection_handle_points(nodes, root, &reg) else {
            continue;
        };
        let color = nodes[idx].selection_color.get();
        let skia_color = skia_safe::Color::from_argb(255, color.r, color.g, color.b);
        // Compose's `createHandleImage`: a circle of radius `size.width / 2` centred in a
        // square box, unioned with the square quadrant on the tip side — a bulb with a
        // pointed top corner at the tip. The left handle is the mirror image (its box's
        // top-right corner sits at the tip; the right handle's top-left does). Two fills
        // with one paint give the same union silhouette.
        for point in points {
            let r = HANDLE_RADIUS;
            let (centre_x, rect_x) = if point.is_left {
                (point.x - r, point.x - r)
            } else {
                (point.x + r, point.x)
            };
            let mut fill = Paint::default();
            fill.set_anti_alias(true);
            fill.set_color(skia_color);
            canvas.draw_rect(skia_safe::Rect::from_xywh(rect_x, point.y, r, r), &fill);
            canvas.draw_circle((centre_x, point.y + r), r, &fill);
        }
    }
}
