//! Where a selection's two handles sit.
//!
//! A handle belongs to the SELECTION, not to a text node: the start may be in one run and the end in
//! another, so the points are computed by walking the arena once per end (the run's slot key names
//! the node) and asking that run's paragraph where the caret for the offset is.

use crate::layout::node::{LayoutNode, find_node_by_id, find_node_id_by_slot_key};
use crate::text::TextLayout;
use crate::text::selection::SelectionRegistrar;

/// A handle's scene position: the TIP of the handle, just below the line — Compose hangs
/// its handles there too (the bulb hangs below the line, the tip touches the caret's x at
/// the line's bottom edge, adjusted up 1px by `getAdjustedCoordinates`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HandlePoint {
    /// The caret x the tip points at (painted position, horizontal window included).
    pub x: f32,
    /// The line bottom at that caret, minus Compose's 1px adjustment.
    pub y: f32,
    /// The line height at that caret.
    pub line_height: f32,
    /// Whether this is a LEFT (mirrored) handle: its box's top-right corner sits at (x, y)
    /// and the bulb hangs to the left; otherwise the box's top-left sits there and the bulb
    /// hangs to the right (Compose's `isLeftSelectionHandle`).
    pub is_left: bool,
}

/// Compose's `isLeftSelectionHandle` + `isHandleLtrDirection`: the start handle is left iff
/// the direction reads LTR (or the handles crossed in RTL); the end handle is its mirror.
/// Winia's registrar normalizes selections, so `crossed` is always false here (the same
/// direction-blindness recorded for Shift+click in docs/text-field.md).
pub(crate) fn is_left_handle(is_start: bool, rtl: bool, crossed: bool) -> bool {
    let ltr_direction = (!rtl && !crossed) || (rtl && crossed);
    if is_start {
        ltr_direction
    } else {
        !ltr_direction
    }
}

/// Both handles of a selection, `[start, end]`, or None when there is no selection or its runs left
/// the tree.
pub(crate) fn selection_handle_points(
    nodes: &[LayoutNode],
    root: usize,
    reg: &SelectionRegistrar,
) -> Option<[HandlePoint; 2]> {
    let (start, end) = reg.selection_ends()?;
    // A COLLAPSED selection is a caret, not a selection: Compose draws handles only once there is a
    // range to grab. Without this every text field showed a handle dot at its caret, because
    // `TextField` re-registers its (collapsed) selection on every composition.
    if start == end {
        return None;
    }
    let start_point = point_for(nodes, root, start, true)?;
    let end_point = point_for(nodes, root, end, false)?;
    Some([start_point, end_point])
}

fn point_for(
    nodes: &[LayoutNode],
    root: usize,
    end: (u64, usize),
    is_start: bool,
) -> Option<HandlePoint> {
    let (slot_key, offset) = end;
    let id = find_node_id_by_slot_key(nodes, root, slot_key)?;
    let idx = find_node_by_id(nodes, root, id)?;
    let (abs_x, abs_y) = crate::app::node_abs_position(nodes, root, id);
    let node = &nodes[idx];
    let borrow = node.cached_paragraph.try_borrow().ok()?;
    let para = borrow.as_ref()?;
    let layout = TextLayout::new(para);
    // The registrar speaks the run's content bytes; a truncated paragraph answers in display bytes.
    let display = para.display_offset(offset.min(para.content_len()));
    let (cx, cy, ch) = layout.get_cursor_position(display)?;

    // Paint shifts a nowrap line by its horizontal window (`render/pass.rs`'s x_off: content
    // origin, alignment slack, then minus the window). A handle has to sit where the glyphs
    // actually are, so the same window is subtracted here — the stored offset when the field
    // hoists one, else the derived caret window of a focused nowrap field.
    let scale_x = crate::layout::node::text_transform(node)
        .map(|t| t.scale_x)
        .unwrap_or(1.0);
    let (pad_s, pad_t, pad_e, pad_b) = node.resolved_padding;
    let (inset_x, content_w, content_h) = match node.content_box_override {
        Some((ix, _, w_inner, h_inner)) => (ix, w_inner, h_inner),
        None => (
            if node.layout_direction == crate::layout::LayoutDirection::Rtl {
                pad_e
            } else {
                pad_s
            },
            (node.content_box().width - pad_s - pad_e).max(0.0),
            (node.content_box().height - pad_t - pad_b).max(0.0),
        ),
    };
    let mut align_shift = 0.0;
    let mut window = 0.0;
    let mut vwindow = 0.0;
    let text_params = node.modifier.elements().iter().find_map(|el| match el {
        crate::modifier::ModifierElement::TextContent {
            soft_wrap, align, ..
        } => Some((*soft_wrap, *align)),
        _ => None,
    });
    if let Some((soft_wrap, align)) = text_params
        && !soft_wrap
    {
        let drawn_width = para.max_width().min(para.max_intrinsic_width()) * scale_x;
        let slack = drawn_width - content_w;
        align_shift = match align {
            crate::text::TextAlign::Center => slack / 2.0,
            crate::text::TextAlign::Right => slack,
            _ => 0.0,
        };
        window = if let Some(state) = node.modifier.text_field_scroll_state() {
            let max_off = (drawn_width - content_w).max(0.0);
            state.offset.peek().clamp(0.0, max_off)
        } else if node.display_focused.get() {
            let caret = crate::text::field::offset_mapping_for_node(nodes, root, idx)
                .map(|m| m.original_to_transformed(node.cursor_index.get()))
                .unwrap_or_else(|| node.cursor_index.get());
            layout
                .get_cursor_position(caret)
                .map(|(ccx, _, _)| crate::render::pass::horizontal_window_offset(ccx, content_w))
                .unwrap_or(0.0)
        } else {
            0.0
        };
    }
    // Vertical mirror: a wrapped leaf under a vertical window paints its lines shifted up by
    // the same window the hit-testing adds back, so the handle tip follows the painted caret.
    if text_params.map(|(soft_wrap, _)| soft_wrap).unwrap_or(false) {
        let max_off_y = (para.height() - content_h).max(0.0);
        vwindow = match node
            .modifier
            .text_field_scroll_state()
            .filter(|s| s.orientation == crate::scroll::overscroll::Orientation::Vertical)
        {
            Some(state) => state.offset.peek().clamp(0.0, max_off_y),
            None if node.display_focused.get() => {
                let caret = crate::text::field::offset_mapping_for_node(nodes, root, idx)
                    .map(|m| m.original_to_transformed(node.cursor_index.get()))
                    .unwrap_or_else(|| node.cursor_index.get());
                layout
                    .get_cursor_position(caret)
                    .map(|(_, cyy, chh)| ((cyy + chh) - content_h).max(0.0).min(max_off_y))
                    .unwrap_or(0.0)
            }
            None => 0.0,
        };
    }
    Some(HandlePoint {
        x: abs_x + inset_x + align_shift + cx * scale_x - window,
        // Compose's getAdjustedCoordinates: the tip sits 1px above the line bottom.
        y: abs_y + cy + ch - 1.0 - vwindow,
        line_height: ch,
        is_left: is_left_handle(
            is_start,
            node.layout_direction == crate::layout::LayoutDirection::Rtl,
            false,
        ),
    })
}
#[cfg(test)]
mod tests {
    use super::is_left_handle;

    #[test]
    fn left_handle_mirroring_follows_compose() {
        // LTR, not crossed: start is left (mirrored), end is right.
        assert!(is_left_handle(true, false, false), "ltr start");
        assert!(!is_left_handle(false, false, false), "ltr end");
        // RTL, not crossed: start is right, end is left.
        assert!(!is_left_handle(true, true, false), "rtl start");
        assert!(is_left_handle(false, true, false), "rtl end");
        // Crossed handles swap both directions.
        assert!(!is_left_handle(true, false, true), "ltr crossed start");
        assert!(is_left_handle(true, true, true), "rtl crossed start");
    }
}
