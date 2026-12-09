use super::*;

pub(crate) fn dispatch_key_to_focus(pw: &PerWindow, ke: &crate::input::KbEvent) -> bool {
    let Some(fid) = pw.focused_id else {
        return false;
    };
    let Some(r) = pw.composer.layout_root_idx() else {
        return false;
    };
    dispatch_key_in_arena(pw.composer.arena_nodes(), r, fid, ke)
}

/// ArrowLeft/ArrowRight on a text field: resolve the VISUAL neighbour against the laid-out paragraph
/// and place the caret there, because a logical step disagrees with the visual one inside an RTL run.
/// Line edges wrap in reading order, `Shift+Arrow` extends the existing selection, and a key with
/// nowhere to go is still consumed — letting it fall through would apply the wrong logical move.
fn handle_text_navigation(
    nodes: &[crate::layout::node::LayoutNode],
    root: usize,
    fid: u64,
    ke: &crate::input::KbEvent,
) -> bool {
    use winit::keyboard::{Key, NamedKey};
    if ke.event_type != crate::input::KbEventType::KeyDown
        || ke.is_ctrl_pressed
        || ke.is_alt_pressed
        || ke.is_meta_pressed
    {
        return false;
    }
    #[derive(Clone, Copy)]
    enum Nav {
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        PageUp,
        PageDown,
    }
    let nav = match &ke.key {
        Key::Named(NamedKey::ArrowLeft) => Nav::Left,
        Key::Named(NamedKey::ArrowRight) => Nav::Right,
        Key::Named(NamedKey::ArrowUp) => Nav::Up,
        Key::Named(NamedKey::ArrowDown) => Nav::Down,
        // Home/End mean the START/END of the laid-out LINE. The field's own fallback only knows
        // `\n`, which is the paragraph boundary in a soft-wrapped field.
        Key::Named(NamedKey::Home) => Nav::Home,
        Key::Named(NamedKey::End) => Nav::End,
        // PageUp/PageDown move by the field's VISIBLE height, the way Compose's
        // `moveCursorUpByPage` / `moveCursorDownByPage` do.
        Key::Named(NamedKey::PageUp) => Nav::PageUp,
        Key::Named(NamedKey::PageDown) => Nav::PageDown,
        _ => return false,
    };
    // The focused node is the field's CONTAINER; the input leaf is what carries the measured
    // paragraph and the edit callback, and it is the one marked display-focused.
    let Some((input_idx, input)) = nodes.iter().enumerate().find(|(_, node)| {
        node.display_focused.get()
            && node.ime_edit_callback.borrow().is_some()
            && node.cached_paragraph.borrow().is_some()
    }) else {
        return false;
    };
    // The paragraph is laid out from the DISPLAY text, while `cursor_index` is an EDITING offset.
    // A visual transformation makes the two spaces differ (a password shows bullets of a different
    // byte length): cross the mapping before every paragraph query and back before writing an offset.
    let mapping = crate::text::field::offset_mapping_for_node(nodes, root, input_idx);
    let to_display = |offset: usize| {
        mapping
            .as_ref()
            .map(|m| m.original_to_transformed(offset))
            .unwrap_or(offset)
    };
    let to_original = |offset: usize| {
        mapping
            .as_ref()
            .map(|m| m.transformed_to_original(offset))
            .unwrap_or(offset)
    };
    // Up/Down in a single-line field move focus (Compose: the field does not consume them).
    let max_lines = input
        .modifier
        .elements()
        .iter()
        .find_map(|el| match el {
            crate::modifier::ModifierElement::TextContent { max_lines, .. } => Some(*max_lines),
            _ => None,
        })
        .unwrap_or(usize::MAX);
    if matches!(nav, Nav::Up | Nav::Down) && max_lines == 1 {
        return false;
    }
    // PageUp/PageDown move by the field's VISIBLE height (Compose's `visibleInnerTextFieldRect`):
    // the focused container is the clipped box, while the input leaf's height is the whole
    // paragraph. A container that cannot be resolved falls back to the leaf.
    let visible_height = crate::layout::node::find_node_by_id(nodes, root, fid)
        .map(|index| nodes[index].measured_size.height)
        .filter(|height| *height > 0.0)
        .unwrap_or(input.measured_size.height);
    let edit_offset = input.cursor_index.get();
    let offset = to_display(edit_offset);
    let target = {
        let paragraph = input.cached_paragraph.borrow();
        let Some(paragraph) = paragraph.as_ref() else {
            return false;
        };
        let layout = crate::text::TextLayout::new(paragraph);
        match nav {
            Nav::Left | Nav::Right => layout
                .visual_step(offset, matches!(nav, Nav::Left))
                .map(to_original),
            Nav::Home | Nav::End => {
                let line = layout
                    .line_index_for_offset(offset)
                    .unwrap_or_else(|| layout.get_line_for_offset(offset));
                layout.get_line_range(line).map(|range| {
                    to_original(if matches!(nav, Nav::Home) {
                        range.start
                    } else {
                        range.end
                    })
                })
            }
            Nav::Up | Nav::Down => {
                let Some((x, _, _)) = layout.get_cursor_position(offset) else {
                    return false;
                };
                let line = layout.visual_line_for_offset(offset);
                let adjacent = if matches!(nav, Nav::Up) {
                    line.checked_sub(1)
                } else {
                    Some(line + 1)
                };
                let Some(adjacent) = adjacent else {
                    return true; // first/last line: consume, stay put
                };
                let Some(range) = layout.get_line_range(adjacent) else {
                    return true;
                };
                // Compose keeps the caret's wanted COLUMN across consecutive Up/Down moves, which is
                // what lets a short line be crossed without losing the column. A stale column (the
                // caret moved by typing or a click) is ignored.
                let column = match input.caret_column.get() {
                    Some((at, column)) if at == edit_offset => column,
                    _ => x,
                };
                // Aim at the line's vertical CENTER: a soft-wrapped line's start offset answers the
                // END of the previous line, so anchoring there hit-tests one line up and the clamp
                // drops the wanted column. The line metrics give the true band.
                let Some(target_y) = layout.line_center_y(adjacent) else {
                    return true;
                };
                let target = to_original(
                    layout
                        .get_offset_for_position((column, target_y))
                        .clamp(range.start, range.end),
                );
                input.caret_column.set(Some((target, column)));
                Some(target)
            }
            Nav::PageUp | Nav::PageDown => {
                let Some((x, _, height)) = layout.get_cursor_position(offset) else {
                    return false;
                };
                let line = layout.visual_line_for_offset(offset);
                // A page is the visible height in lines, at least one: when the whole text fits,
                // the target line clamps and the caret keeps its column (Compose's y-based jump).
                let lines = (visible_height / height.max(1.0)).round().max(1.0) as usize;
                let last = layout.line_count().saturating_sub(1);
                let target_line = if matches!(nav, Nav::PageUp) {
                    line.saturating_sub(lines)
                } else {
                    (line + lines).min(last)
                };
                let Some(range) = layout.get_line_range(target_line) else {
                    return true;
                };
                let column = match input.caret_column.get() {
                    Some((at, column)) if at == edit_offset => column,
                    _ => x,
                };
                // Same target as Up/Down: the line's vertical center, not its start offset.
                let Some(target_y) = layout.line_center_y(target_line) else {
                    return true;
                };
                let target = to_original(
                    layout
                        .get_offset_for_position((column, target_y))
                        .clamp(range.start, range.end),
                );
                input.caret_column.set(Some((target, column)));
                Some(target)
            }
        }
    };
    // A document edge has nowhere to go: consume the key so the field's logical step cannot move
    // the caret the wrong way in an RTL run.
    let Some(target) = target else {
        return true;
    };
    let callback = input.ime_edit_callback.borrow();
    let Some(callback) = callback.as_ref() else {
        return false;
    };
    callback(crate::layout::node::ImeEdit::MoveVisual {
        target,
        extend: ke.is_shift_pressed,
        backward: matches!(nav, Nav::Left | Nav::Up | Nav::PageUp),
    });
    // A key repeat can arrive before the next compose: keep the node's caret in step so the next
    // navigation reads where this one left off.
    input.cursor_index.set(target);
    true
}

/// Dispatch a key event to the topmost focused overlay first (overlays own
/// independent composers — the main-tree focus path can never reach them).
/// Falls through (returns false) when no overlay has focus, so callers can
/// continue with the main tree.
pub(crate) fn dispatch_key_to_overlay(pw: &PerWindow, ke: &crate::input::KbEvent) -> bool {
    // Only the arena that OWNS the keyboard gets the key. Walking "the first overlay that has focus"
    // would hand keys to a layer below the modal that is actually on top (an overlay keeps a
    // remembered focus now, see `claim_keyboard_for_overlay`), and falling through to lower surfaces
    // would double-handle a key the owner already acted on.
    let Some(i) = keyboard_scope(pw) else {
        return false;
    };
    let ov = &pw.overlay.layers[i];
    let Some(fid) = ov.focused_id else {
        return false;
    };
    let Some(r) = ov.composer.layout_root_idx() else {
        return false;
    };
    // The owner did not consume — stop here.
    dispatch_key_in_arena(ov.composer.arena_nodes(), r, fid, ke)
}

/// Core key dispatch against one arena: focus path Preview (root→focused) +
/// Bubble (focused→root) + focused-node activation (Enter/Space → onClick).
/// Shared by the main tree and overlay composers (identical semantics).
pub(crate) fn dispatch_key_in_arena(
    nodes: &[crate::layout::node::LayoutNode],
    r: usize,
    fid: u64,
    ke: &crate::input::KbEvent,
) -> bool {
    // Bidi-aware horizontal movement runs BEFORE the field's key handler: that handler steps by
    // logical grapheme, which points the wrong way inside an RTL run.
    if handle_text_navigation(nodes, r, fid, ke) {
        return true;
    }
    // Collect the focus path: root → ... → focused.
    let mut path: Vec<usize> = Vec::new();
    if let Some(idx) = crate::layout::node::find_node_by_id(nodes, r, fid) {
        path.push(idx);
        let mut pid = nodes[idx].parent_id;
        while let Some(id) = pid {
            if let Some(anc) = crate::layout::node::find_node_by_id(nodes, r, id) {
                path.push(anc);
                pid = nodes[anc].parent_id;
            } else {
                break;
            }
        }
        path.reverse(); // path[0] == root, path[last] == focused
    }
    // Preview: root → focused (matching `onPreviewKeyEvent`).
    // Dual track (exp/modifier-node): the enum `on_pre_key` handlers run first, then the node's own
    // key node on the same node.
    for &ni in &path {
        for el in nodes[ni].modifier.elements() {
            if let crate::modifier::ModifierElement::KbEvent {
                on_pre_key: Some(handler),
                ..
            } = el
                && handler(ke)
            {
                return true;
            }
        }
        for k in nodes[ni].modifier.key_nodes() {
            if k.on_pre(ke) {
                return true;
            }
        }
    }
    // Bubble: focused → root (matching `onKeyEvent`).
    for &ni in path.iter().rev() {
        for el in nodes[ni].modifier.elements().iter().rev() {
            if let crate::modifier::ModifierElement::KbEvent {
                on_key: Some(handler),
                ..
            } = el
                && handler(ke)
            {
                return true;
            }
        }
        for k in nodes[ni].modifier.key_nodes() {
            if k.on_event(ke) {
                return true;
            }
        }
    }
    // Keyboard activation of the focused component (Compose `clickable`: Enter/Space on the
    // focused node triggers onClick — only the focused node's own clickable responds, and it does
    // not bubble to ancestors).
    let is_activate = matches!(
        &ke.key,
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter)
    ) || matches!(&ke.key, winit::keyboard::Key::Character(c) if c == " ");
    if ke.event_type == crate::input::KbEventType::KeyDown
        && !ke.repeat
        && is_activate
        && let Some(idx) = crate::layout::node::find_node_by_id(nodes, r, fid)
    {
        if let Some(on_click) = nodes[idx].modifier.on_click() {
            on_click();
            return true;
        }
        // Dual track: a node click handler responds to keyboard activation too.
        if let Some(node_cb) = nodes[idx].modifier.node_click() {
            node_cb.on_click();
            return true;
        }
    }
    false
}

/// Parse a key string from the debug `k` command into a winit Key (a single character →
/// `Character`, a special name → `NamedKey`). Returns None when it cannot be parsed (ignored).
/// Parse a `k` command with modifiers: `ctrl+c`, `shift+ArrowRight`, `ctrl+shift+ArrowLeft`.
///
/// The UI suite drives the REAL key paths through the debug server, so a shortcut that needs a
/// modifier (Ctrl+C, Shift+arrows) could not be tested at all while `k` carried no modifiers. The
/// window's own live modifier state is still the base; these prefixes only add to it.
pub(crate) fn parse_debug_key_with_modifiers(
    s: &str,
) -> Option<(winit::keyboard::Key, bool, bool, bool, bool)> {
    let (mut ctrl, mut shift, mut alt, mut meta) = (false, false, false, false);
    let mut rest = s;
    loop {
        if let Some(r) = rest.strip_prefix("ctrl+") {
            ctrl = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("shift+") {
            shift = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("alt+") {
            alt = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("meta+") {
            meta = true;
            rest = r;
        } else {
            break;
        }
    }
    parse_debug_key(rest).map(|key| (key, ctrl, shift, alt, meta))
}

pub(crate) fn parse_debug_key(s: &str) -> Option<winit::keyboard::Key> {
    use winit::keyboard::{Key, NamedKey};
    match s {
        "Backspace" => Some(Key::Named(NamedKey::Backspace)),
        "Delete" => Some(Key::Named(NamedKey::Delete)),
        "Enter" => Some(Key::Named(NamedKey::Enter)),
        "Escape" => Some(Key::Named(NamedKey::Escape)),
        "ArrowLeft" => Some(Key::Named(NamedKey::ArrowLeft)),
        "ArrowRight" => Some(Key::Named(NamedKey::ArrowRight)),
        "ArrowUp" => Some(Key::Named(NamedKey::ArrowUp)),
        "ArrowDown" => Some(Key::Named(NamedKey::ArrowDown)),
        // The spacebar. winit 0.31 (the version in Cargo.lock) has no `NamedKey::Space`, so a spacebar
        // arrives as `Key::Character(" ")` — the same spelling winia's own activation path checks
        // (`app.rs:4552`), and the one components reading it as activation accept (`overlay.rs`, an
        // editable menu anchor). This name exists so a test can press it at all.
        "Space" => Some(Key::Character(" ".into())),
        "Home" => Some(Key::Named(NamedKey::Home)),
        "PageUp" => Some(Key::Named(NamedKey::PageUp)),
        "PageDown" => Some(Key::Named(NamedKey::PageDown)),
        "End" => Some(Key::Named(NamedKey::End)),
        _ if s.chars().count() == 1 => Some(Key::Character(s.to_string().into())),
        _ => None,
    }
}

/// Find the text node used for grapheme anchor placement (a node with a `cached_paragraph`).
///
/// Two steps:
/// 1. **Upward**: walk the hit path from the innermost node and take the first one with a
///    paragraph — when the hit is the text itself (an input leaf / label / output Text) this
///    matches directly.
/// 2. **Downward** (upward failed and the innermost node is a TextField container): clicking the
///    container's blank area (right of the text / padding / suffix) leaves the input leaf off the
///    hit path, so DFS the container subtree for the first descendant with both a paragraph and a
///    registrar (the TextField input leaf; a label/placeholder has a para but no reg, so it is
///    excluded).
///
/// ⚠ The downward branch must be **restricted to TextField containers** (the modifier holds a
/// `TextFieldVisual`; an input leaf has no such marker): never search downward from blank space
/// that is not a TextField (a page gap / Column gap / SelectionContainer gap) — otherwise the DFS
/// would wrongly match any "para+reg" text in the subtree (e.g. the input leaf of a distant
/// TextField), and a drag started on blank space would select the wrong text or bind the wrong
/// anchor.
///
/// None means there is no locatable text at the click point (a click on empty space → no cursor,
/// no drag-selection).
pub(crate) fn find_anchor_text_node(
    nodes: &[LayoutNode],
    path: &[usize],
    innermost: usize,
) -> Option<usize> {
    if let Some(&i) = path
        .iter()
        .rev()
        .find(|&&i| nodes[i].cached_paragraph.borrow().is_some())
    {
        return Some(i);
    }
    let is_tf_container = nodes[innermost]
        .modifier
        .elements()
        .iter()
        .any(|el| matches!(el, crate::modifier::ModifierElement::TextFieldVisual { .. }));
    if !is_tf_container {
        return None;
    }
    // Search downward: the input leaf inside the TextField container's subtree (both para and registrar).
    pub(crate) fn dfs(nodes: &[LayoutNode], idx: usize) -> Option<usize> {
        if nodes[idx].cached_paragraph.borrow().is_some() && nodes[idx].registrar.borrow().is_some()
        {
            return Some(idx);
        }
        for &c in &nodes[idx].children {
            if let Some(f) = dfs(nodes, c) {
                return Some(f);
            }
        }
        None
    }
    dfs(nodes, innermost)
}

/// Does the node or its subtree declare an IME need (a non-empty `ime_callback`)?
///
/// ⚠ TextField containment: focus and keyboard live on the container (focusable is on the
/// container's modifier), while `ime_callback` is on the **input leaf**
/// (`set_current_node_ime_callback`). Checking only the focused node itself would mean the IME
/// never opens when a TextField is focused. So DFS the subtree (the same strategy as
/// `find_anchor_text_node`); a focusable subtree without an `ime_callback` (a Button and the like)
/// does not match → focusing it does not open the IME.
pub(crate) fn node_or_descendant_wants_ime(nodes: &[LayoutNode], idx: usize) -> bool {
    if nodes[idx].ime_callback.borrow().is_some() {
        return true;
    }
    for &c in &nodes[idx].children {
        if node_or_descendant_wants_ime(nodes, c) {
            return true;
        }
    }
    false
}

/// Find the first node in the subtree that declares an `ime_callback` (the TextField input leaf).
///
/// ⚠ Same root cause as `node_or_descendant_wants_ime`: focus is on the container while
/// `ime_callback` is on the input leaf, so a Preedit event has to be dispatched to the node that
/// actually holds the callback.
pub(crate) fn find_descendant_ime_callback(nodes: &[LayoutNode], idx: usize) -> Option<usize> {
    if nodes[idx].ime_callback.borrow().is_some() {
        return Some(idx);
    }
    for &c in &nodes[idx].children {
        if let Some(f) = find_descendant_ime_callback(nodes, c) {
            return Some(f);
        }
    }
    None
}
