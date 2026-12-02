//! Compose's `androidx.compose.ui.focus.FocusProperties`.

use super::requester::FocusRequester;

/// What `focusProperties { … }` can change about how focus reaches and leaves a node.
///
/// The traversal targets are stored as requester ids because that is what the window resolves against;
/// keeping the `FocusRequester` handle itself would tie a modifier element to a window binding for no
/// benefit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FocusProperties {
    pub can_focus: Option<bool>,
    pub next: Option<u64>,
    pub previous: Option<u64>,
    pub left: Option<u64>,
    pub right: Option<u64>,
    pub up: Option<u64>,
    pub down: Option<u64>,
    /// Where focus goes when it ENTERS this node.
    pub enter: Option<u64>,
    /// Where focus goes when it LEAVES this node's subtree.
    pub exit: Option<u64>,
}

impl FocusProperties {
    /// Keep the node out of focus search and refuse programmatic requests.
    pub fn can_focus(mut self, can_focus: bool) -> Self {
        self.can_focus = Some(can_focus);
        self
    }

    /// The node to focus instead of the next one in reading order (Tab, Shift+Tab backwards).
    pub fn next(mut self, requester: &FocusRequester) -> Self {
        self.next = Some(requester.id());
        self
    }

    pub fn previous(mut self, requester: &FocusRequester) -> Self {
        self.previous = Some(requester.id());
        self
    }

    pub fn left(mut self, requester: &FocusRequester) -> Self {
        self.left = Some(requester.id());
        self
    }

    pub fn right(mut self, requester: &FocusRequester) -> Self {
        self.right = Some(requester.id());
        self
    }

    pub fn up(mut self, requester: &FocusRequester) -> Self {
        self.up = Some(requester.id());
        self
    }

    pub fn down(mut self, requester: &FocusRequester) -> Self {
        self.down = Some(requester.id());
        self
    }

    /// Where focus goes when it enters this node.
    pub fn enter(mut self, requester: &FocusRequester) -> Self {
        self.enter = Some(requester.id());
        self
    }

    /// Where focus goes when it leaves this node's subtree.
    pub fn exit(mut self, requester: &FocusRequester) -> Self {
        self.exit = Some(requester.id());
        self
    }

    /// The target this direction redirects to, if any.
    pub(crate) fn target_for(&self, direction: super::FocusDirection) -> Option<u64> {
        use super::FocusDirection;
        match direction {
            FocusDirection::Next => self.next,
            FocusDirection::Previous => self.previous,
            FocusDirection::Left => self.left,
            FocusDirection::Right => self.right,
            FocusDirection::Up => self.up,
            FocusDirection::Down => self.down,
            FocusDirection::Enter => self.enter,
            FocusDirection::Exit => self.exit,
            FocusDirection::In | FocusDirection::Out => None,
        }
    }
}
