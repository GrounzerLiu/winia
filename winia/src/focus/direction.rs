//! Focus directions — Compose's `androidx.compose.ui.focus.FocusDirection`.

/// Where [`FocusManager::move_focus`](crate::focus::FocusManager::move_focus) should send focus.
///
/// `Left`/`Right` are PHYSICAL directions: the geometric search behind them works in coordinates, and
/// a right-to-left layout does not mirror them. That is a documented difference from the way text
/// direction flips alignment, not an oversight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusDirection {
    /// The next focusable in reading order (Tab).
    Next,
    /// The previous focusable in reading order (Shift+Tab).
    Previous,
    Left,
    Right,
    Up,
    Down,
    /// The first focusable inside the current focus group.
    In,
    /// The first focusable outside the current focus group.
    Out,
    /// Enter the node's `focusProperties { enter }` target.
    Enter,
    /// Leave through the node's `focusProperties { exit }` target.
    Exit,
}
