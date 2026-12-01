//! Application lifecycle: the five ordered states Compose exposes, the six events that move between
//! them, and the per-window owner that drives them.
//!
//! ## Why the state set is Compose's, not a desktop subset
//!
//! `androidx.lifecycle.Lifecycle.State` has five ordered states — `DESTROYED < INITIALIZED < CREATED <
//! STARTED < RESUMED` — and six events. `PAUSED` and `STOPPED` are EVENTS, not states: `ON_PAUSE` moves
//! `RESUMED` down to `STARTED`, `ON_STOP` moves `STARTED` down to `CREATED`.
//!
//! winia targets Android, so the state machine has to be Android's. A desktop host cannot distinguish
//! the same causes directly, and the mapping below is what `app` implements:
//!
//! | State | Android source | Desktop (`winit`) source |
//! | --- | --- | --- |
//! | `INITIALIZED` | owner constructed, no callback yet | window declaration composed, no native window |
//! | `CREATED` | `onCreate` | native window created, or hidden/minimised |
//! | `STARTED` | `onStart` | shown, but unfocused or occluded |
//! | `RESUMED` | `onResume` | focused and not occluded |
//! | `DESTROYED` | `onDestroy` | window closed |
//!
//! A host that cannot detect a transition must collapse it at the same instant (for example: no
//! occlusion signal, so hiding means `ON_STOP` directly). It must never invent a state it cannot justify.
//!
//! ## One owner per window
//!
//! The owner hangs off the window's composer, not off the application: a tree may declare several windows
//! on desktop, and each gets the state of its own window. The application root is therefore ownerless, and
//! `lifecycle_effect` composed there does nothing — put it inside the window content. This is the one
//! deliberate deviation from Compose, where the Activity provides `LocalLifecycleOwner` to everything.
//!
//! ## Threading
//!
//! Transitions are driven from the window event loop, i.e. the thread that composes. Observers are
//! notified after the state lock is released, so an observer that writes state (and therefore wakes a
//! composition) cannot deadlock the owner.

pub mod android;
mod effect;
mod store;
mod tests;

pub use android::{notify, target_for};
pub use effect::{
    lifecycle_effect, lifecycle_effect_keyed, lifecycle_event_effect, lifecycle_owner,
    lifecycle_resume_effect, lifecycle_start_effect, lifecycle_state,
};
pub use store::{ViewModelStore, remember_view_model};

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;

use crate::runtime::state::State;

/// Where an owner is in its life, ordered from gone to interactive.
///
/// The ordering is the API: `is_at_least` answers "is this screen at least visible / at least
/// interactive", which is what effects and observers actually ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LifecycleState {
    /// The owner was destroyed. Terminal: nothing moves out of this state.
    Destroyed,
    /// Constructed, but the underlying window or activity does not exist yet.
    Initialized,
    /// Created but not visible (hidden, minimised, or an Android `onStop`).
    Created,
    /// Visible but not interactive (unfocused, occluded, or an Android `onPause`).
    Started,
    /// Visible and interactive.
    Resumed,
}

impl LifecycleState {
    /// `true` when this state is at or above `other` in the lifecycle ordering.
    pub fn is_at_least(self, other: LifecycleState) -> bool {
        self >= other
    }

    /// This state capped by `cap`: a scoped owner may never climb past what its scope allows.
    ///
    /// The floor is [`LifecycleState::Created`], because `Initialized` is not a destination an owner can
    /// be moved to and a rendered subtree is never unresumed only. `Destroyed` never comes out of this.
    /// Nav3's `rememberLifecycleOwner(maxLifecycle)` clamps the same way.
    pub fn clamped_to(self, cap: LifecycleState) -> LifecycleState {
        let capped = if self < cap { self } else { cap };
        if capped < LifecycleState::Created {
            LifecycleState::Created
        } else {
            capped
        }
    }
}

/// The lifecycle owner visible to the composition being built, when a subtree scopes its own.
///
/// A nav entry is the motivating case: it is not a window, so it must not report the window's state
/// as its own. [`crate::runtime::composer::ComposeCtx::lifecycle_owner`] reads this local first and
/// falls back to the window owner, so an effect written against "the current owner" keeps working
/// anywhere it is placed.
///
/// `None` provided explicitly hides the owner for that subtree; nothing provided means "ask the
/// window". This is a static local on purpose: the owner's own `State<LifecycleState>` is what
/// notifies readers, and a second invalidating signal here would only duplicate it.
pub static LIFECYCLE_OWNER_LOCAL: std::sync::LazyLock<
    crate::runtime::composition_local::CompositionLocal<Option<LifecycleOwner>>,
> = std::sync::LazyLock::new(|| {
    crate::runtime::composition_local::CompositionLocal::new_static(|| None)
});

/// The six transitions between [`LifecycleState`]s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LifecycleEvent {
    Create,
    Start,
    Resume,
    Pause,
    Stop,
    Destroy,
}

impl LifecycleEvent {
    /// The state this event moves the owner to.
    pub fn target(self) -> LifecycleState {
        match self {
            LifecycleEvent::Create => LifecycleState::Created,
            LifecycleEvent::Start => LifecycleState::Started,
            LifecycleEvent::Resume => LifecycleState::Resumed,
            LifecycleEvent::Pause => LifecycleState::Started,
            LifecycleEvent::Stop => LifecycleState::Created,
            LifecycleEvent::Destroy => LifecycleState::Destroyed,
        }
    }
}

/// The state a desktop host derives from the three facts `winit` reports.
///
/// `created`: the native window exists. `visible`: shown and not hidden, minimised, or occluded — a
/// window created with `visible=false` is `CREATED`, not `STARTED`, until it is actually shown.
/// `focused`: the platform considers this the key window. A host that knows more (a suspended animation
/// loop, a detached surface) should call [`LifecycleOwner::move_to`] itself; this is the mapping for the
/// common case.
pub fn desktop_state(created: bool, visible: bool, focused: bool) -> LifecycleState {
    if !created {
        LifecycleState::Initialized
    } else if !visible {
        LifecycleState::Created
    } else if focused {
        LifecycleState::Resumed
    } else {
        LifecycleState::Started
    }
}

/// Receives lifecycle events in order.
///
/// An observer must not block: it is called on the window event loop, between transitions.
pub trait LifecycleObserver: Send + Sync {
    fn on_event(&self, event: LifecycleEvent);
}

impl<F> LifecycleObserver for F
where
    F: Fn(LifecycleEvent) + Send + Sync,
{
    fn on_event(&self, event: LifecycleEvent) {
        self(event)
    }
}

/// Identifies a registered observer, for [`LifecycleOwner::remove_observer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LifecycleObserverId(u64);

/// One owner per window (Android: one per Activity). Cloning shares the same owner.
#[derive(Clone)]
pub struct LifecycleOwner {
    inner: Arc<LifecycleOwnerInner>,
}

struct LifecycleOwnerInner {
    /// Current state, held as `State` so a composable reading it recomposes on every transition.
    state: State<LifecycleState>,
    observers: Mutex<Vec<(LifecycleObserverId, Arc<dyn LifecycleObserver>)>>,
    next_observer: AtomicU64,
    /// Values that outlive the composition; cleared when the owner is destroyed.
    store: ViewModelStore,
}

impl LifecycleOwner {
    /// A new owner in [`LifecycleState::Initialized`].
    pub fn new() -> Self {
        Self {
            inner: Arc::new(LifecycleOwnerInner {
                state: State::new(LifecycleState::Initialized),
                observers: Mutex::new(Vec::new()),
                next_observer: AtomicU64::new(1),
                store: ViewModelStore::default(),
            }),
        }
    }

    /// The current state. Reading this out of composition does not subscribe.
    pub fn current_state(&self) -> LifecycleState {
        self.inner.state.peek()
    }

    /// The state as a reactive value: reading it inside a composition recomposes on a transition.
    pub fn state(&self) -> &State<LifecycleState> {
        &self.inner.state
    }

    /// Register an observer. It is called for every event after this call.
    pub fn add_observer(&self, observer: impl LifecycleObserver + 'static) -> LifecycleObserverId {
        let id = LifecycleObserverId(self.inner.next_observer.fetch_add(1, Ordering::Relaxed));
        self.inner
            .observers
            .lock()
            .push((id, Arc::new(observer) as Arc<dyn LifecycleObserver>));
        id
    }

    /// Stop calling an observer. An unknown or already-removed id is ignored.
    pub fn remove_observer(&self, id: LifecycleObserverId) {
        self.inner
            .observers
            .lock()
            .retain(|(other, _)| *other != id);
    }

    /// Whether any observer is registered (used by tests and by hosts that drive state manually).
    pub fn observer_count(&self) -> usize {
        self.inner.observers.lock().len()
    }

    /// Move to `target`, emitting every event on the way, and return whether anything changed.
    ///
    /// Going up from `CREATED` to `RESUMED` emits `Start` then `Resume`; going down from `RESUMED` to
    /// `CREATED` emits `Pause` then `Stop`. A host therefore only has to say where the thing is, not
    /// which events to synthesize. `Destroyed` is terminal and `Initialized` is not a destination.
    pub fn move_to(&self, target: LifecycleState) -> bool {
        let from = self.current_state();
        if from == target || from == LifecycleState::Destroyed {
            return false;
        }
        if target == LifecycleState::Initialized {
            return false;
        }
        let mut events = Vec::new();
        let mut cursor = from;
        while cursor < target {
            let event = match cursor {
                LifecycleState::Initialized => LifecycleEvent::Create,
                LifecycleState::Created => LifecycleEvent::Start,
                LifecycleState::Started => LifecycleEvent::Resume,
                LifecycleState::Resumed | LifecycleState::Destroyed => break,
            };
            cursor = event.target();
            events.push(event);
        }
        while cursor > target {
            let event = match cursor {
                LifecycleState::Resumed => LifecycleEvent::Pause,
                LifecycleState::Started => LifecycleEvent::Stop,
                LifecycleState::Created => LifecycleEvent::Destroy,
                LifecycleState::Initialized | LifecycleState::Destroyed => break,
            };
            cursor = event.target();
            events.push(event);
        }
        if events.is_empty() {
            return false;
        }
        for event in &events {
            let moved = self.send(*event);
            debug_assert!(
                moved,
                "move_to produced an illegal rung: {event:?} from {from:?}"
            );
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("WINIA_LIFECYCLE_TRACE").is_some() {
            eprintln!("[lifecycle] {:?} -> {:?} via {:?}", from, target, events);
        }
        true
    }

    /// Emit exactly one event, if it is the event this state is actually at.
    ///
    /// The table is the state machine: `Create` only from `Initialized`, `Start` only from `Created`,
    /// `Resume` only from `Started`, `Pause` only from `Resumed`, `Stop` only from `Started`, and
    /// `Destroy` from anything still alive. Anything else is rejected rather than applied — a host that
    /// collapsed a transition must say where it IS, through [`Self::move_to`], instead of inventing an
    /// event that skips a rung observers might need.
    pub fn send(&self, event: LifecycleEvent) -> bool {
        let current = self.current_state();
        let legal = match event {
            LifecycleEvent::Create => current == LifecycleState::Initialized,
            LifecycleEvent::Start => current == LifecycleState::Created,
            LifecycleEvent::Resume => current == LifecycleState::Started,
            LifecycleEvent::Pause => current == LifecycleState::Resumed,
            LifecycleEvent::Stop => current == LifecycleState::Started,
            LifecycleEvent::Destroy => current != LifecycleState::Destroyed,
        };
        if !legal {
            return false;
        }
        let target = event.target();
        self.inner.state.set(target);
        let observers: Vec<Arc<dyn LifecycleObserver>> = self
            .inner
            .observers
            .lock()
            .iter()
            .map(|(_, observer)| observer.clone())
            .collect();
        for observer in &observers {
            observer.on_event(event);
        }
        if target == LifecycleState::Destroyed {
            // After the observers, so a cleanup running on ON_DESTROY still finds what it releases.
            self.inner.store.clear();
        }
        true
    }

    /// Return a destroyed owner to [`LifecycleState::Initialized`] so a recreated host can use it again.
    ///
    /// Android destroys and recreates the Activity, but the window and its composers outlive it. Without
    /// this the owner would stay in the terminal `Destroyed` state forever and every effect on that
    /// window would be dead for the rest of the process. The stored view models are dropped first,
    /// because a new Activity instance must not see the previous instance's state.
    ///
    /// Returns whether anything changed. A live owner is left alone: this is the only exit from a state
    /// that otherwise has none.
    pub fn restart(&self) -> bool {
        if self.current_state() != LifecycleState::Destroyed {
            return false;
        }
        self.inner.store.clear();
        self.inner.state.set(LifecycleState::Initialized);
        true
    }
}

impl Default for LifecycleOwner {
    fn default() -> Self {
        Self::new()
    }
}
