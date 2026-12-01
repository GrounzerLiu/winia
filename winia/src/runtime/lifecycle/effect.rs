//! Reading the window's lifecycle from a composable, and running work while it is at least `X`.
//!
//! ## Why a function rather than a composition local
//!
//! The owner is already reachable from the `Composer` (`set_lifecycle_owner`), so a `CompositionLocal`
//! would be a second copy of the same fact and would need every host to provide it. A bare `Composer`
//! (a test, a subcomposition) simply has none, and the helpers below say so by returning `None`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{LifecycleOwner, LifecycleState};
use crate::runtime::composer::ComposeCtx;

/// The window's lifecycle owner, if this composition belongs to one.
pub fn lifecycle_owner(ctx: &ComposeCtx<'_>) -> Option<LifecycleOwner> {
    ctx.lifecycle_owner()
}

/// The current lifecycle state, subscribing this composition to later transitions.
///
/// Returns `None` in a composition with no owner. Reading this is what makes a composable recompose
/// when its window is minimised, focused, or destroyed.
pub fn lifecycle_state(ctx: &ComposeCtx<'_>) -> Option<LifecycleState> {
    ctx.lifecycle_owner().map(|owner| owner.state().get())
}

/// Run `on_enter` when the window reaches `at_least`, and `on_exit` when it drops below it.
///
/// Both callbacks may run more than once: a window that is minimised and restored enters twice. That
/// is the same contract as Compose's `LifecycleStartEffect`, and it is what a camera or a poll wants.
/// `on_exit` also runs when the composable leaves the composition while active, so a resource opened
/// here is released on both paths.
///
/// The callbacks run after the composition commits (they are side effects, never part of composition).
/// With no lifecycle owner — a bare `Composer` in a test — nothing runs; use an owner-aware test
/// harness to exercise it.
pub fn lifecycle_effect(
    ctx: &mut ComposeCtx<'_>,
    at_least: LifecycleState,
    on_enter: impl Fn() + Send + Sync + 'static,
    on_exit: impl Fn() + Send + Sync + 'static,
) {
    let Some(state) = lifecycle_state(ctx) else {
        return;
    };
    let active = state.is_at_least(at_least);
    let on_enter: Arc<dyn Fn() + Send + Sync> = Arc::new(on_enter);
    let on_exit: Arc<dyn Fn() + Send + Sync> = Arc::new(on_exit);

    // Starts `false` so a composable that appears while the window is already active enters on its
    // first pass, which is the only reading that cannot silently skip work.
    let was_active = ctx.remember_value(|| Arc::new(AtomicBool::new(false)));

    // The flag moves inside the committed callback, not here: a pass that unwinds must retry the
    // transition, and a flag flipped during composition would make the next pass believe it already
    // happened.
    if was_active.load(Ordering::SeqCst) != active {
        if active {
            let enter = on_enter.clone();
            let flag = was_active.clone();
            ctx.side_effect(move || {
                if !flag.swap(true, Ordering::SeqCst) {
                    enter();
                }
            });
        } else {
            let exit = on_exit.clone();
            let flag = was_active.clone();
            ctx.side_effect(move || {
                if flag.swap(false, Ordering::SeqCst) {
                    exit();
                }
            });
        }
    }

    // Re-registered every pass on purpose: `remember_on_forget` REPLACES the callback at the same key,
    // so the slot always holds the current closures and this never stacks.
    {
        let exit = on_exit.clone();
        let was_active = was_active.clone();
        ctx.remember_on_forget(move || {
            if was_active.swap(false, Ordering::SeqCst) {
                exit();
            }
        });
    }
}
