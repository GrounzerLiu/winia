//! Where a selection's two handles sit.
//!
//! A handle belongs to the SELECTION, not to a text node: the start may be in one run and the end in
//! another, so the points are computed by walking the arena once per end (the run's slot key names
//! the node) and asking that run's paragraph where the caret for the offset is.

use crate::layout::node::{LayoutNode, find_node_by_id, find_node_id_by_slot_key};
use crate::text::TextLayout;
use crate::text::selection::SelectionRegistrar;

/// A handle's scene position: the point sits just BELOW the line, which is where the Compose handles
/// hang (the circle is drawn centred there).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HandlePoint {
    pub x: f32,
    pub y: f32,
    /// The line height at that caret, so the caller can offset the circle by its radius.
    pub line_height: f32,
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
    let start_point = point_for(nodes, root, start)?;
    let end_point = point_for(nodes, root, end)?;
    Some([start_point, end_point])
}

fn point_for(nodes: &[LayoutNode], root: usize, end: (u64, usize)) -> Option<HandlePoint> {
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
    let (pad_s, _, pad_e, _) = node.resolved_padding;
    let (inset_x, content_w) = match node.content_box_override {
        Some((ix, _, w_inner, _)) => (ix, w_inner),
        None => (
            if node.layout_direction == crate::layout::LayoutDirection::Rtl {
                pad_e
            } else {
                pad_s
            },
            (node.content_box().width - pad_s - pad_e).max(0.0),
        ),
    };
    let mut align_shift = 0.0;
    let mut window = 0.0;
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
    Some(HandlePoint {
        x: abs_x + inset_x + align_shift + cx * scale_x - window,
        y: abs_y + cy + ch,
        line_height: ch,
    })
}
