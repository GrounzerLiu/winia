//! Effect API — the Jetpack Compose LaunchedEffect / DisposableEffect family.
//!
//! - LaunchedEffect: start an async task when the key changes, cancel it when the point leaves
//! - DisposableEffect: run a synchronous setup/cleanup pair keyed the same way
//! - remember_coroutine_scope: the coroutine scope bound to the composition's lifetime
//! - observe_watch: turn a watch channel into a State bound to the composition's lifetime
//! - remember_updated_state: follow the latest value from a long-lived effect
//! - on_forget: register a cleanup for one composition point (what the effects build on)
//!
//! Requires the tokio runtime (already a project dependency).
//!
//! # Timing: setup and restarts run after composition commits
//!
//! `DisposableEffect` setup/key-change cleanup and `LaunchedEffect` start/key-change restart are queued
//! during composition and run after the slot tree is materialized and the dependency frame is closed.
//! The drain follows Compose's phase order: every old cleanup, then every new setup, then `SideEffect`.
//! `LaunchedEffect` invokes its block factory inside a generation supervisor after all retired bodies
//! have stopped; `produce_state` inherits that timing. A composition that panics before commit drops
//! queued setup/key-change callbacks without running them, leaving the previously installed setup or
//! task untouched. Removal cleanup still runs from `on_forget` during slot teardown, under a no-deps
//! frame so its reads cannot subscribe the surviving tree.
//!
//! # Lock discipline
//!
//! User code (the effect body and the cleanup a caller returns) is NEVER invoked while one of this
//! module's `Mutex` guards is alive. A panic in it would poison the guard, and every later
//! `lock().unwrap()` in that effect would panic — the instance would be dead for the rest of the run.
//! A caller that re-enters the same state from its cleanup would deadlock outright, `std::sync::Mutex`
//! being non-reentrant. Every site below therefore takes what it needs under the lock and calls out
//! after releasing it.

mod disposable;
mod frame_clock;
mod hooks;
mod launched;
mod produce;
mod scope;
mod watch;

pub use disposable::DisposableEffect;
pub(crate) use frame_clock::forget_window;
pub use frame_clock::{FrameClock, frame_tick, with_frame_nanos};
pub use hooks::{on_forget, remember_updated_state, side_effect};
pub use launched::LaunchedEffect;
pub use produce::produce_state;
pub use scope::{CoroutineScope, remember_coroutine_scope};
pub use watch::observe_watch;

#[cfg(test)]
mod tests;
