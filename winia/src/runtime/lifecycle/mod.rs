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
//! ## Threading
//!
//! Transitions are driven from the window event loop, i.e. the thread that composes. Observers are
//! notified after the state lock is released, so an observer that writes state (and therefore wakes a
//! composition) cannot deadlock the owner.

mod effect;
mod store;
mod tests;

pub use effect::{lifecycle_effect, lifecycle_owner, lifecycle_state};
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
}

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
/// `created`: the native window exists. `occluded`: hidden behind another window, minimised, or on
/// another virtual desktop. `focused`: the platform considers this the key window. A host that knows
/// more (an explicit hide, a suspended animation loop) should call [`LifecycleOwner::move_to`] itself;
/// this is the mapping for the common case.
pub fn desktop_state(created: bool, occluded: bool, focused: bool) -> LifecycleState {
    if !created {
        LifecycleState::Initialized
    } else if occluded {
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
    /// which events to synthesize. `Destroyed` is terminal: any request to leave it is ignored.
    pub fn move_to(&self, target: LifecycleState) -> bool {
        let events = {
            let mut current = self.inner.state.peek();
            let before = current;
            if current == target || current == LifecycleState::Destroyed {
                return false;
            }
            // `Initialized` describes "not created yet"; nothing moves back into it, and claiming to
            // would emit events in the wrong direction.
            if target == LifecycleState::Initialized {
                return false;
            }
            let mut events = Vec::new();
            // One rung at a time. Walking the whole ladder while comparing only the TARGET emits
            // events the owner already passed (Started -> Resumed must be `Resume` alone, not
            // `Create, Start, Resume`).
            while current < target {
                let event = match current {
                    LifecycleState::Initialized => LifecycleEvent::Create,
                    LifecycleState::Created => LifecycleEvent::Start,
                    LifecycleState::Started => LifecycleEvent::Resume,
                    LifecycleState::Resumed | LifecycleState::Destroyed => break,
                };
                current = event.target();
                events.push(event);
            }
            while current > target {
                let event = match current {
                    LifecycleState::Resumed => LifecycleEvent::Pause,
                    LifecycleState::Started => LifecycleEvent::Stop,
                    LifecycleState::Created => LifecycleEvent::Destroy,
                    LifecycleState::Initialized | LifecycleState::Destroyed => break,
                };
                current = event.target();
                events.push(event);
            }
            if events.is_empty() {
                return false;
            }
            self.inner.state.set(target);
            #[cfg(debug_assertions)]
            if std::env::var_os("WINIA_LIFECYCLE_TRACE").is_some() {
                eprintln!("[lifecycle] {:?} -> {:?} via {:?}", before, target, events);
            }
            events
        };
        // Notified outside the state write: an observer may write state, which would otherwise
        // re-enter this owner while it is publishing.
        let observers: Vec<Arc<dyn LifecycleObserver>> = self
            .inner
            .observers
            .lock()
            .iter()
            .map(|(_, observer)| observer.clone())
            .collect();
        for event in events {
            for observer in &observers {
                observer.on_event(event);
            }
        }

        if self.current_state() == LifecycleState::Destroyed {
            // After the observers, so a cleanup that reads a stored value still finds it.
            self.inner.store.clear();
        }
        true
    }

    /// Emit exactly one event, without filling in the intermediate states.
    ///
    /// For hosts that already collapsed a transition themselves, and for tests. The event is ignored
    /// when it would move the state the wrong way or out of `Destroyed`.
    pub fn send(&self, event: LifecycleEvent) -> bool {
        let current = self.current_state();
        if current == LifecycleState::Destroyed {
            return false;
        }
        let target = event.target();
        if target == current {
            return false;
        }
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
            self.inner.store.clear();
        }
        true
    }
}

impl Default for LifecycleOwner {
    fn default() -> Self {
        Self::new()
    }
}
