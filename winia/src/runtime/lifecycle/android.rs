//! The Android side of the lifecycle bridge.
//!
//! Android owns the truth: the Activity's `onStart`/`onResume`/`onPause`/`onStop`/`onDestroy` callbacks
//! are what the states mean there. The host forwards them to [`notify`], which only queues; the event
//! loop applies them, so a JNI callback never touches a composition.
//!
//! The host is the app that owns the Activity (the generated Android template). It needs one line per
//! callback:
//!
//! ```java
//! @Override protected void onResume() { super.onResume(); nativeOnLifecycle(2); }
//! @Override protected void onPause() { nativeOnLifecycle(6); super.onPause(); }
//! private static native void nativeOnLifecycle(int event);
//! ```
//!
//! with `1..6` = Create, Start, Resume, Pause, Stop, Destroy. The Rust side of that native method is a
//! one-line call to [`notify`](crate::runtime::lifecycle::notify) with the matching
//! [`LifecycleEvent`](crate::runtime::lifecycle::LifecycleEvent). `winit`'s own `resumed`/`suspended`
//! application callbacks are already wired to the coarse part of this (`Started` / `Created`), so a
//! host that forwards nothing still gets foreground and background handled.

use std::sync::Mutex;

use super::{LifecycleEvent, LifecycleOwner, LifecycleState};

static QUEUE: Mutex<Vec<LifecycleEvent>> = Mutex::new(Vec::new());

/// Queue an Activity lifecycle callback for the event loop.
///
/// Safe to call from the JNI thread: it takes a mutex, appends, and wakes the loop. Duplicate events
/// are harmless — the state machine ignores a move that would not change anything.
pub fn notify(event: LifecycleEvent) {
    QUEUE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(event);
    crate::runtime::state::wake_loop();
}

/// Take everything queued since the last call, oldest first.
pub(crate) fn take_pending() -> Vec<LifecycleEvent> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|error| error.into_inner()))
}

/// Decode the integer a Java callback sends.
///
/// The codes are the protocol between `com.winia.WiniaActivity` and this crate; they are fixed rather
/// than an enum on the Java side so the class stays a single file with no dependencies.
pub fn event_from_code(code: i32) -> Option<LifecycleEvent> {
    Some(match code {
        1 => LifecycleEvent::Create,
        2 => LifecycleEvent::Start,
        3 => LifecycleEvent::Resume,
        4 => LifecycleEvent::Pause,
        5 => LifecycleEvent::Stop,
        6 => LifecycleEvent::Destroy,
        _ => return None,
    })
}

/// Where an Activity callback puts an owner.
///
/// `Create` and `Stop` both mean "created but not visible" on Android, and `Start`/`Pause` both mean
/// "visible"; the state machine fills in the events in between.
pub fn target_for(event: LifecycleEvent) -> LifecycleState {
    match event {
        LifecycleEvent::Create => LifecycleState::Created,
        LifecycleEvent::Start => LifecycleState::Started,
        LifecycleEvent::Resume => LifecycleState::Resumed,
        LifecycleEvent::Pause => LifecycleState::Started,
        LifecycleEvent::Stop => LifecycleState::Created,
        LifecycleEvent::Destroy => LifecycleState::Destroyed,
    }
}

/// Apply one Activity callback to an owner.
pub fn apply(owner: &LifecycleOwner, event: LifecycleEvent) {
    owner.move_to(target_for(event));
}
