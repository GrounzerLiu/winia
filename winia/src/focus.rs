//! Focus: the public manager and direction, the requester handle a component holds, and the
//! per-window queue the app drains at the next frame.

mod direction;
mod manager;
mod properties;
mod requester;
mod state;

pub use direction::FocusDirection;
pub use manager::FocusManager;
pub use manager::focus_manager;
pub(crate) use manager::provide_focus_manager;
pub use properties::FocusProperties;
pub use requester::FocusRequester;
pub(crate) use requester::{
    FocusCommand, FocusWindowGuard, current_focus_window, focus_window, take_focus_commands,
};
pub use state::FocusState;
