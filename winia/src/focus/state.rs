//! Compose's `androidx.compose.ui.focus.FocusState`.

/// The focus a node currently has, delivered to `on_focus_changed`.
///
/// Three booleans rather than one, because they answer different questions: `is_focused` is "this node
/// itself is the focus target", `has_focus` also counts an ancestor holding focus (a focusable row with
/// a focused button inside it), and `is_captured` says the node holds a capture that freezes focus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FocusState {
    pub is_focused: bool,
    pub has_focus: bool,
    pub is_captured: bool,
}

impl FocusState {
    /// Compute the state of one node: focused itself, under a focused ancestor, holding a capture.
    pub(crate) fn for_node(focused: bool, ancestor_focused: bool, captured: bool) -> Self {
        Self {
            is_focused: focused && !captured,
            has_focus: (focused || ancestor_focused) && !captured,
            is_captured: captured,
        }
    }
}
