//! Reading the window's lifecycle from a composable, and running work while it is at least `X`.
//!
//! ## Why a function rather than a composition local
//!
//! The owner is already reachable from the `Composer` (`set_lifecycle_owner`), so a `CompositionLocal`
//! would be a second copy of the same fact and would need every host to provide it. A bare `Composer`
//! (a test, a subcomposition) simply has none, and the helpers below say so by returning `None`.
//!
//! ## Where the owner lives, and why the application root has none
//!
//! The owner is attached to the composer of a **window**, because that is the thing Android destroys and
//! recreates. A composition that is not inside a window — the application root that declares `Window`s,
//! or a bare `Composer` — has no owner, so [`lifecycle_owner`] returns `None`, [`lifecycle_state`]
//! returns `None`, and both effect helpers do nothing.
//!
//! Put the effect inside the window content instead:
//!
//! ```ignore
//! Window::new().build(ctx, |ctx| {
//!     lifecycle_effect(ctx, LifecycleState::Started, on_enter, on_exit);
//! });
//! ```
//!
//! Compose differs here: `LocalLifecycleOwner` is provided by the Activity, so an effect anywhere in the
//! composition finds it. winia has no single Activity on desktop — a tree may declare several windows —
//! so a root-level owner would have to pick one arbitrarily and would then report that window's state as
//! if it were the whole application's. Silence only at the root is the cheaper of the two lies; it is
//! recorded as a deviation in `docs/lifecycle-adr.md`.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{LifecycleOwner, LifecycleState};
use crate::runtime::composer::ComposeCtx;

/// The window's lifecycle owner, if this composition belongs to one.
///
/// `None` outside a window: at the application root, in a test, or in a subcomposition that was given no
/// owner. See the module docs for why the root is deliberately ownerless and what to do instead.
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

/// What one `lifecycle_effect` call site remembers between passes.
#[derive(Default)]
struct EffectState {
    active: AtomicBool,
    /// Fingerprint of the keys the running body was started with; `None` while inactive.
    fingerprint: Mutex<Option<u64>>,
    /// The `on_exit` that belongs to the running body. A restart must tear down with the closure that
    /// opened the resource, not with the one for the keys it is switching to.
    on_exit: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl EffectState {
    fn fingerprint(&self) -> Option<u64> {
        *self
            .fingerprint
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn set_fingerprint(&self, value: Option<u64>) {
        *self
            .fingerprint
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = value;
    }

    fn set_on_exit(&self, value: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self
            .on_exit
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = value;
    }

    fn take_on_exit(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.on_exit
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }
}

fn fingerprint_of(keys: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    keys.hash(&mut hasher);
    hasher.finish()
}

/// Run `on_enter` when the window reaches `at_least`, and `on_exit` when it drops below it.
///
/// Both callbacks may run more than once: a window that is minimised and restored enters twice. That is
/// the same contract as Compose's `LifecycleStartEffect`, and it is what a camera or a poll wants.
/// `on_exit` also runs when the composable leaves the composition while active, so a resource opened
/// here is released on both paths.
///
/// The callbacks run after the composition commits (they are side effects, never part of composition).
///
/// **This does nothing outside a window.** At the application root there is no owner, so neither callback
/// ever runs and no error is reported; call it from the window's content instead, or from a test whose
/// composer was given an owner with `Composer::set_lifecycle_owner`.
///
/// This is the keyless form: the body keeps running across recompositions. Use
/// [`lifecycle_effect_keyed`] when a parameter changing should restart it.
pub fn lifecycle_effect(
    ctx: &mut ComposeCtx<'_>,
    at_least: LifecycleState,
    on_enter: impl Fn() + Send + Sync + 'static,
    on_exit: impl Fn() + Send + Sync + 'static,
) {
    let no_keys = ();
    lifecycle_effect_keyed(ctx, at_least, &no_keys, on_enter, on_exit);
}

/// [`lifecycle_effect`] with keys: when `keys` changes while the effect is running, the body is torn
/// down and started again with the new callbacks.
///
/// Pass a tuple for several keys, because any `Hash` type works; the fingerprint is compared, not the
/// values. While the window is below `at_least` a key change does nothing: the new key is picked up by
/// the enter that follows the next activation.
pub fn lifecycle_effect_keyed(
    ctx: &mut ComposeCtx<'_>,
    at_least: LifecycleState,
    keys: &impl Hash,
    on_enter: impl Fn() + Send + Sync + 'static,
    on_exit: impl Fn() + Send + Sync + 'static,
) {
    let Some(state) = lifecycle_state(ctx) else {
        return;
    };
    let active = state.is_at_least(at_least);
    let on_enter: Arc<dyn Fn() + Send + Sync> = Arc::new(on_enter);
    let on_exit: Arc<dyn Fn() + Send + Sync> = Arc::new(on_exit);
    let fingerprint = fingerprint_of(keys);

    // Starts inactive so a composable that appears while the window is already active enters on its
    // first pass, which is the only reading that cannot silently skip work.
    let slot: Arc<EffectState> = ctx.remember_value(|| Arc::new(EffectState::default()));

    let was_active = slot.active.load(Ordering::SeqCst);
    let restarted = was_active && slot.fingerprint() != Some(fingerprint);

    // Every edge is queued as a side effect and the flags move inside it: a pass that unwinds clears
    // its queue, and a flag flipped during composition would make the next pass believe the
    // transition had already run.
    if active && (restarted || !was_active) {
        if restarted {
            let fallback = on_exit.clone();
            let slot = slot.clone();
            ctx.side_effect(move || {
                if slot.active.swap(false, Ordering::SeqCst) {
                    slot.set_fingerprint(None);
                    let exit = slot.take_on_exit().unwrap_or(fallback);
                    exit();
                }
            });
        }
        let enter = on_enter.clone();
        let exit = on_exit.clone();
        let slot = slot.clone();
        ctx.side_effect(move || {
            if !slot.active.swap(true, Ordering::SeqCst) {
                slot.set_fingerprint(Some(fingerprint));
                slot.set_on_exit(Some(exit.clone()));
                enter();
            }
        });
    } else if !active && was_active {
        let fallback = on_exit.clone();
        let slot = slot.clone();
        ctx.side_effect(move || {
            if slot.active.swap(false, Ordering::SeqCst) {
                slot.set_fingerprint(None);
                let exit = slot.take_on_exit().unwrap_or(fallback);
                exit();
            }
        });
    }

    // Re-registered every pass on purpose: `remember_on_forget` REPLACES the callback at the same key,
    // so the slot always holds the current closures and this never stacks.
    {
        let fallback = on_exit.clone();
        let slot = slot.clone();
        ctx.remember_on_forget(move || {
            if slot.active.swap(false, Ordering::SeqCst) {
                slot.set_fingerprint(None);
                let exit = slot.take_on_exit().unwrap_or(fallback);
                exit();
            }
        });
    }
}
