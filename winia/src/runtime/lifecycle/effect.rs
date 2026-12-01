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

use super::{LifecycleEvent, LifecycleOwner, LifecycleState};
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
///
/// One crossing of the `at_least` threshold, recorded by the observer and replayed by the effect.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Above,
    Below,
}

struct EffectState {
    active: AtomicBool,
    /// Fingerprint of the keys the running body was started with; `None` while inactive.
    fingerprint: Mutex<Option<u64>>,
    /// The `on_exit` that belongs to the running body. A restart must tear down with the closure that
    /// opened the resource, not with the one for the keys it is switching to.
    on_exit: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Crossings the window passed through since the last pass, oldest first.
    edges: Mutex<Vec<Edge>>,
    /// The state the observer last saw; an event is turned into an edge by comparing against it.
    watched: Mutex<LifecycleState>,
    /// Whether the first pass has already planted its initial edge.
    seeded: AtomicBool,
}

impl Default for EffectState {
    fn default() -> Self {
        Self {
            active: AtomicBool::new(false),
            fingerprint: Mutex::new(None),
            on_exit: Mutex::new(None),
            edges: Mutex::new(Vec::new()),
            watched: Mutex::new(LifecycleState::Initialized),
            seeded: AtomicBool::new(false),
        }
    }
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

    fn push_edge(&self, edge: Edge) {
        self.edges
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(edge);
    }

    fn take_edges(&self) -> Vec<Edge> {
        std::mem::take(&mut *self.edges.lock().unwrap_or_else(|error| error.into_inner()))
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
/// Crossings are recorded as they happen and replayed at the next commit, so a hide and a show that
/// both land before the next pass still run `on_exit` and then `on_enter`. Reading the current state
/// alone would collapse that pair into "still active" and never release anything.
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
    let Some(owner) = lifecycle_owner(ctx) else {
        return;
    };
    let on_enter: Arc<dyn Fn() + Send + Sync> = Arc::new(on_enter);
    let on_exit: Arc<dyn Fn() + Send + Sync> = Arc::new(on_exit);
    let fingerprint = fingerprint_of(keys);

    // Starts inactive so a composable that appears while the window is already active enters on its
    // first pass, which is the only reading that cannot silently skip work.
    let slot: Arc<EffectState> = ctx.remember_value(|| Arc::new(EffectState::default()));

    // One observer per call site records the crossings between two passes. Replaying them keeps a
    // stop/start cycle that both land before the next frame from being collapsed into "still active",
    // which is what reading the current state alone would do.
    let watching = {
        let slot = slot.clone();
        let owner = owner.clone();
        ctx.remember_value(move || {
            *slot
                .watched
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = owner.current_state();
            let slot = slot.clone();
            owner.add_observer(move |event: LifecycleEvent| {
                let now = event.target();
                let was = {
                    let watched = slot
                        .watched
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    watched.is_at_least(at_least)
                };
                let is = now.is_at_least(at_least);
                if was != is {
                    slot.push_edge(if is { Edge::Above } else { Edge::Below });
                }
                *slot
                    .watched
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = now;
            })
        })
    };

    let entering = on_enter.clone();
    let leaving = on_exit.clone();
    let planted = slot.clone();
    ctx.side_effect(move || {
        let mut edges = planted.take_edges();
        if !planted.seeded.swap(true, Ordering::SeqCst) {
            // A call site that appears while the window is already above the threshold sees no event:
            // the observer was registered after the crossing. The initial state is that first edge.
            let active = planted
                .watched
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .is_at_least(at_least);
            edges = vec![if active { Edge::Above } else { Edge::Below }];
        }

        for edge in edges {
            match edge {
                Edge::Above => {
                    if !planted.active.swap(true, Ordering::SeqCst) {
                        planted.set_fingerprint(Some(fingerprint));
                        planted.set_on_exit(Some(leaving.clone()));
                        entering();
                    }
                }
                Edge::Below => {
                    if planted.active.swap(false, Ordering::SeqCst) {
                        planted.set_fingerprint(None);
                        let exit = planted.take_on_exit().unwrap_or_else(|| leaving.clone());
                        exit();
                    }
                }
            }
        }

        // A key change while running tears the old body down and starts the new one immediately, which
        // is what Compose's remembered scope does when `key1` changes.
        if planted.active.load(Ordering::SeqCst) && planted.fingerprint() != Some(fingerprint) {
            planted.active.store(false, Ordering::SeqCst);
            planted.set_fingerprint(None);
            let previous = planted.take_on_exit().unwrap_or_else(|| leaving.clone());
            previous();
            planted.active.store(true, Ordering::SeqCst);
            planted.set_fingerprint(Some(fingerprint));
            planted.set_on_exit(Some(leaving.clone()));
            entering();
        }
    });

    // Re-registered every pass on purpose: `remember_on_forget` REPLACES the callback at the same key,
    // so this never stacks and the observer is removed exactly once.
    let removing = owner.clone();
    let final_exit = on_exit.clone();
    ctx.remember_on_forget(move || {
        removing.remove_observer(watching);
        if slot.active.swap(false, Ordering::SeqCst) {
            slot.set_fingerprint(None);
            let exit = slot.take_on_exit().unwrap_or_else(|| final_exit.clone());
            exit();
        }
    });
}
/// Run `on_event` every time the window emits `event`.
///
/// This is Compose's `LifecycleEventEffect`: one observer for the life of the composable and a single
/// callback per matching transition. The closure is re-read on every pass, so a recomposition that
/// captures new values takes effect without removing and re-adding the observer.
///
/// **`LifecycleEvent::Destroy` panics.** Compose refuses `ON_DESTROY` for the same reason here: a
/// composition is torn down before its owner reaches `Destroyed`, so the observer is already gone and the
/// callback could never run. Release the work where it was opened instead — in the dispose half of
/// [`lifecycle_start_effect`], or in `remember_on_forget`.
///
/// This does nothing outside a window, like the other helpers in this module.
pub fn lifecycle_event_effect(
    ctx: &mut ComposeCtx<'_>,
    event: LifecycleEvent,
    on_event: impl Fn() + Send + Sync + 'static,
) {
    assert!(
        event != LifecycleEvent::Destroy,
        "lifecycle_event_effect cannot observe Destroy: the composition is disposed before the owner \
 reaches Destroyed, so the callback would never run. Release the work where it was opened, for \
 example in the dispose half of lifecycle_start_effect."
    );

    let Some(owner) = lifecycle_owner(ctx) else {
        return;
    };

    // The newest closure, read by the observer when the event arrives. Storing it here rather than in the
    // registration keeps one observer while still following a recomposition's new captures.
    let callback: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> =
        ctx.remember_value(|| Arc::new(Mutex::new(None)));
    *callback.lock().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(on_event));

    let registering = owner.clone();
    let registered = {
        let callback: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> = callback.clone();
        ctx.remember_value(move || {
            let callback = callback.clone();
            registering.add_observer(move |candidate: LifecycleEvent| {
                if candidate != event {
                    return;
                }
                let current = callback
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone();
                if let Some(current) = current {
                    current();
                }
            })
        })
    };

    // Re-registered every pass on purpose, like `lifecycle_effect_keyed`: the key is replaced rather than
    // stacked, so the observer is removed exactly once.
    let removing = owner.clone();
    ctx.remember_on_forget(move || removing.remove_observer(registered));
}

/// Run `on_start` when the window reaches [`LifecycleState::Started`], and `on_stop_or_dispose` when it
/// drops below that or this composable leaves the composition.
///
/// This is Compose's `LifecycleStartEffect`. The Kotlin version returns a scope whose mandatory final
/// statement is `onStopOrDispose { }`; here the two halves are the two closures, so the cleanup half
/// cannot be left out.
///
/// Reuse a resource across a minimise/restore with it; `keys` restarts the pair when the parameters of
/// that resource change.
pub fn lifecycle_start_effect(
    ctx: &mut ComposeCtx<'_>,
    keys: &impl Hash,
    on_start: impl Fn() + Send + Sync + 'static,
    on_stop_or_dispose: impl Fn() + Send + Sync + 'static,
) {
    lifecycle_effect_keyed(
        ctx,
        LifecycleState::Started,
        keys,
        on_start,
        on_stop_or_dispose,
    );
}

/// Run `on_resume` when the window reaches [`LifecycleState::Resumed`], and `on_pause_or_dispose` when it
/// drops below that or this composable leaves the composition.
///
/// This is Compose's `LifecycleResumeEffect`: the pair for work that must stop whenever the window loses
/// focus, such as a camera preview or a cursor blink.
pub fn lifecycle_resume_effect(
    ctx: &mut ComposeCtx<'_>,
    keys: &impl Hash,
    on_resume: impl Fn() + Send + Sync + 'static,
    on_pause_or_dispose: impl Fn() + Send + Sync + 'static,
) {
    lifecycle_effect_keyed(
        ctx,
        LifecycleState::Resumed,
        keys,
        on_resume,
        on_pause_or_dispose,
    );
}
