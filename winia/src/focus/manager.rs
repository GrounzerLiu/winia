//! The public focus manager — Compose's `androidx.compose.ui.focus.FocusManager`.

use super::direction::FocusDirection;
use super::requester::FocusCommand;

/// Commands the composition sends to the window's focus owner.
///
/// A handle rather than a reference into the window: composition never holds the window arena, so a
/// command is queued and applied on the next frame by the same drain that serves `FocusRequester`.
/// [`move_focus`](Self::move_focus) therefore returns nothing while Compose returns a `Boolean`;
/// `docs/focus.md` records the deviation and its reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusManager {
    pub(crate) window_id: u64,
}

/// The manager this composition uses, when a window provided one.
static LOCAL_FOCUS_MANAGER: std::sync::LazyLock<
    crate::runtime::composition_local::CompositionLocal<Option<FocusManager>>,
> = std::sync::LazyLock::new(|| {
    crate::runtime::composition_local::CompositionLocal::new_static(|| None)
});

/// The focus manager for the current composition (Compose's `LocalFocusManager.current`).
///
/// Falls back to a manager bound to the window being composed, so a headless test or a component
/// rendered outside a `Window` still gets a working handle instead of a panic.
pub fn focus_manager(_ctx: &crate::ComposeCtx) -> FocusManager {
    LOCAL_FOCUS_MANAGER
        .try_current()
        .flatten()
        .unwrap_or_else(FocusManager::current)
}

/// Provide a manager to everything inside `content` (called by `Window`).
pub(crate) fn provide_focus_manager<R>(manager: FocusManager, content: impl FnOnce() -> R) -> R {
    LOCAL_FOCUS_MANAGER.provides(Some(manager), content)
}

impl FocusManager {
    /// A manager for `window_id`. `Window` builds one from the composer's own id, so a command
    /// issued during composition is drained by THAT window rather than by whichever window happens
    /// to drain first.
    pub(crate) fn for_window(window_id: u64) -> Self {
        Self { window_id }
    }

    /// A manager for the window being composed (the same binding `FocusRequester::new` uses).
    pub(crate) fn current() -> Self {
        Self {
            window_id: super::requester::current_focus_window(),
        }
    }

    /// Move focus in `direction`; applied on the next frame.
    pub fn move_focus(self, direction: FocusDirection) {
        FocusCommand::push(self.window_id, FocusCommand::Move(direction));
    }

    /// Clear focus. `force` overrides a capture, as in Compose.
    pub fn clear_focus(self, force: bool) {
        FocusCommand::push(self.window_id, FocusCommand::Clear { force });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus::{focus_window, take_focus_commands};

    /// A manager is a queue handle: `move_focus` and `clear_focus` must reach the same drain the
    /// requester uses, bound to the window the manager was created in.
    #[test]
    fn move_and_clear_reach_the_shared_queue() {
        let manager = {
            let _window = focus_window(77);
            FocusManager::current()
        };
        manager.move_focus(FocusDirection::Next);
        manager.clear_focus(true);

        let _window = focus_window(77);
        let commands = take_focus_commands();
        assert!(
            commands.contains(&FocusCommand::Move(FocusDirection::Next)),
            "the move must be queued for its window"
        );
        assert!(
            commands.contains(&FocusCommand::Clear { force: true }),
            "the clear must be queued too"
        );
    }

    /// A manager created outside any window is detached (`window_id == 0`), which the drain accepts for
    /// whichever window drains next — the same lenient fallback `FocusRequester::new` has.
    #[test]
    fn a_detached_manager_still_queues() {
        let manager = FocusManager::current();
        manager.move_focus(FocusDirection::Previous);
        let commands = take_focus_commands();
        assert!(commands.contains(&FocusCommand::Move(FocusDirection::Previous)));
    }
}
