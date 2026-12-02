use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FOCUS_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static CURRENT_FOCUS_WINDOW: RefCell<u64> = const { RefCell::new(0) };
}

static FOCUS_REQUESTS: std::sync::Mutex<Vec<QueuedCommand>> = std::sync::Mutex::new(Vec::new());

/// One command waiting for the next frame, bound to the window that issued it.
#[derive(Debug, Clone)]
struct QueuedCommand {
    window_id: u64,
    command: FocusCommand,
}

/// What the composition can ask the window's focus owner to do.
///
/// `FocusRequester::request_focus` and `FocusManager::move_focus` both go through this queue, so both
/// take effect on the same frame and share one implementation of every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FocusCommand {
    Request(u64),
    Move(super::direction::FocusDirection),
    Clear { force: bool },
    Capture(u64),
    Free(u64),
}

impl FocusCommand {
    pub(crate) fn push(window_id: u64, command: FocusCommand) {
        FOCUS_REQUESTS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(QueuedCommand { window_id, command });
    }
}

pub(crate) struct FocusWindowGuard {
    prev: u64,
}

impl Drop for FocusWindowGuard {
    fn drop(&mut self) {
        CURRENT_FOCUS_WINDOW.with(|c| c.replace(self.prev));
    }
}

pub(crate) fn focus_window(window_id: u64) -> FocusWindowGuard {
    let prev = CURRENT_FOCUS_WINDOW.with(|c| c.replace(window_id));
    FocusWindowGuard { prev }
}

pub(crate) fn current_focus_window() -> u64 {
    CURRENT_FOCUS_WINDOW.with(|c| *c.borrow())
}

/// Drain the queued focus commands for the current window (called from `app`'s
/// `RedrawRequested`, before compose).
pub(crate) fn take_focus_commands() -> Vec<FocusCommand> {
    let current = current_focus_window();
    let mut req = FOCUS_REQUESTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut drained = Vec::new();
    let mut kept = Vec::new();
    for item in req.drain(..) {
        if item.window_id == 0 || item.window_id == current {
            drained.push(item.command);
        } else {
            kept.push(item);
        }
    }
    *req = kept;
    drained
}

/// A focus requester: call `request_focus()` to give the associated component focus.
#[derive(Debug, Clone)]
pub struct FocusRequester {
    pub(crate) id: u64,
    pub(crate) window_id: u64,
}

impl FocusRequester {
    pub fn new() -> Self {
        FocusRequester {
            id: NEXT_FOCUS_ID.fetch_add(1, Ordering::Relaxed),
            window_id: current_focus_window(),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Capture focus: until [`free_focus`](Self::free_focus), requests and moves from anyone else are
    /// refused, and `clear_focus(false)` does nothing. Compose's `captureFocus()`.
    ///
    /// Used by a popup or an overlay that must not lose focus to the page behind it.
    pub fn capture_focus(&self) {
        FocusCommand::push(self.window_id, FocusCommand::Capture(self.id));
    }

    /// Release a capture taken by [`capture_focus`](Self::capture_focus).
    pub fn free_focus(&self) {
        FocusCommand::push(self.window_id, FocusCommand::Free(self.id));
    }

    /// Request focus. Works with or without the `debug-server` feature; the request is applied
    /// on the next frame's `RedrawRequested`.
    pub fn request_focus(&self) {
        FocusCommand::push(self.window_id, FocusCommand::Request(self.id));
        // Also go through the debug channel, preserving the old behaviour.
        #[cfg(feature = "debug-server")]
        crate::debug::queue_event(crate::debug::DebugEvent::RequestFocus { id: self.id });
    }
}

impl Default for FocusRequester {
    fn default() -> Self {
        Self::new()
    }
}

impl From<&FocusRequester> for FocusRequester {
    fn from(fr: &FocusRequester) -> Self {
        fr.clone()
    }
}
