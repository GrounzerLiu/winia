use super::*;

// ── Dependency registration bridge ──
///
/// State::get() has no explicit context, so the current recorder is still exposed through TLS.
/// DependencyFrameGuard saves the outer buffer, mode and queue at the compose/layout entry,
/// and both a normal commit and a panic Drop restore the outer frame, preventing nested calls from overwriting the caller's state.

// ── Dependency recording (two-stage: compose deps -> slot_deps recomposition; layout deps -> layout_deps re-measure only) ──
//
// The active buffers remain thread-local because State::get has no explicit context.
// DependencyFrameStack snapshots them before every compose/layout entry, so nested
// composers get an isolated recorder and a panic discards only the inner frame.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DepMode {
    None,
    Compose,
    /// Reads made while a node is measured (the engine, or a policy's `measure`).
    Measure,
    /// Reads made while a policy places its children; collected separately from measure reads.
    Place,
}

pub(crate) struct DependencyFrame {
    id: u64,
    buffer: Vec<(Arc<StateSignal>, u64)>,
    /// The `(signal, revision)` observations made by the same frame, kept for the read recheck.
    revisions: Vec<(Arc<StateSignal>, u64)>,
    /// Signals already subscribed in this frame (`signal_id -> observed_revision`).
    subscribed_in_frame: std::collections::HashMap<StateId, u64>,
    mode: DepMode,
    recorder_queue: Option<Weak<ComposerSubscription>>,
}

/// Owns one active dependency frame. A dropped, uncommitted frame restores the
/// outer recorder and removes subscriptions learned only by the failed frame.
pub(crate) struct DependencyFrameGuard {
    id: u64,
    subscription: Option<Arc<ComposerSubscription>>,
    baseline_signals: std::collections::HashSet<StateId>,
    active: bool,
    committed: bool,
}

static NEXT_DEPENDENCY_FRAME_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Current dependency recorder. The matching stack stores the outer frame.
    static DEP_BUFFER: std::cell::RefCell<Vec<(Arc<StateSignal>, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Revision observed for each read of the active frame, parallel to `DEP_BUFFER`.
    static DEP_REVISIONS: std::cell::RefCell<Vec<(Arc<StateSignal>, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    static FRAME_SUBSCRIBED: std::cell::RefCell<std::collections::HashMap<StateId, u64>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static DEP_MODE: std::cell::Cell<DepMode> = const { std::cell::Cell::new(DepMode::None) };
    /// Reads recorded under `DepMode::Place`, kept apart from the measure buffer.
    static PLACE_BUFFER: std::cell::RefCell<Vec<(Arc<StateSignal>, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    static RECORDER_QUEUE: std::cell::RefCell<Option<Weak<ComposerSubscription>>> = const { std::cell::RefCell::new(None) };
    static DEPENDENCY_FRAME_STACK: std::cell::RefCell<Vec<DependencyFrame>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn push_dependency_frame(
    mode: DepMode,
    recorder_queue: Option<Weak<ComposerSubscription>>,
) -> DependencyFrameGuard {
    let subscription = recorder_queue.as_ref().and_then(Weak::upgrade);
    let baseline_signals = subscription
        .as_ref()
        .map(|queue| queue.signal_ids())
        .unwrap_or_default();
    let frame_id = NEXT_DEPENDENCY_FRAME_ID.fetch_add(1, Ordering::Relaxed);
    let previous = DependencyFrame {
        id: frame_id,
        buffer: DEP_BUFFER.with(|b| std::mem::take(&mut *b.borrow_mut())),
        revisions: DEP_REVISIONS.with(|r| std::mem::take(&mut *r.borrow_mut())),
        subscribed_in_frame: FRAME_SUBSCRIBED.with(|s| std::mem::take(&mut *s.borrow_mut())),
        mode: DEP_MODE.with(|m| {
            let previous = m.get();
            m.set(mode);
            previous
        }),
        recorder_queue: RECORDER_QUEUE
            .with(|q| std::mem::replace(&mut *q.borrow_mut(), recorder_queue)),
    };
    DEPENDENCY_FRAME_STACK.with(|frames| frames.borrow_mut().push(previous));
    DependencyFrameGuard {
        id: frame_id,
        subscription,
        baseline_signals,
        active: true,
        committed: false,
    }
}

pub(crate) fn restore_dependency_frame(frame_id: u64) -> bool {
    let previous = DEPENDENCY_FRAME_STACK.with(|frames| {
        let mut frames = frames.borrow_mut();
        if frames.last().map(|frame| frame.id) != Some(frame_id) {
            return None;
        }
        frames.pop()
    });
    let Some(previous) = previous else {
        // Drop must never panic while unwinding. A mismatched guard is a caller
        // bug; leave the active top frame intact instead of corrupting it.
        return false;
    };

    DEP_BUFFER.with(|b| *b.borrow_mut() = previous.buffer);
    DEP_REVISIONS.with(|r| *r.borrow_mut() = previous.revisions);
    FRAME_SUBSCRIBED.with(|s| *s.borrow_mut() = previous.subscribed_in_frame);
    DEP_MODE.with(|m| m.set(previous.mode));
    RECORDER_QUEUE.with(|q| *q.borrow_mut() = previous.recorder_queue);
    true
}

impl DependencyFrameGuard {
    /// Commit the current frame and restore the outer recorder. The guard must
    /// remain alive until all State reads for this phase have been consumed.
    pub(crate) fn commit(&mut self) {
        if !self.active {
            return;
        }
        if restore_dependency_frame(self.id) {
            self.active = false;
            self.committed = true;
        }
    }
}

impl Drop for DependencyFrameGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if restore_dependency_frame(self.id)
            && !self.committed
            && let Some(subscription) = &self.subscription
        {
            subscription.retain_signals(&self.baseline_signals);
        }
        self.active = false;
    }
}

/// Composer composition entry: subscribe reads to this Composer's queue.
pub(crate) fn begin_compose_deps_with_queue(
    queue: Weak<ComposerSubscription>,
) -> DependencyFrameGuard {
    push_dependency_frame(DepMode::Compose, Some(queue))
}

/// Begin layout dependency recording for a live Composer subscription.
pub(crate) fn begin_layout_deps_with_queue(
    queue: Weak<ComposerSubscription>,
) -> DependencyFrameGuard {
    push_dependency_frame(DepMode::Measure, Some(queue))
}

/// Switches dependency recording to `DepMode::Place` for its lifetime and restores the previous
/// mode on drop. Unlike a dependency frame it swaps no buffer or recorder: the place buffer is a
/// separate list that the caller drains with [`take_place_deps`].
pub(crate) struct PlaceReadsGuard {
    previous: DepMode,
}

impl Drop for PlaceReadsGuard {
    fn drop(&mut self) {
        DEP_MODE.with(|m| m.set(self.previous));
        if std::thread::panicking() {
            // A failed place must not leave half a read set for the next layout pass.
            PLACE_BUFFER.with(|b| b.borrow_mut().clear());
        }
    }
}

pub(crate) fn begin_place_reads() -> PlaceReadsGuard {
    PlaceReadsGuard {
        previous: DEP_MODE.with(|m| m.replace(DepMode::Place)),
    }
}

/// How many placement reads have been recorded since the last take.
pub(crate) fn place_read_count() -> usize {
    PLACE_BUFFER.with(|b| b.borrow().len())
}

/// Takes the reads recorded under `DepMode::Place` since the last take.
pub(crate) fn take_place_deps() -> Vec<(Arc<StateSignal>, u64)> {
    PLACE_BUFFER.with(|b| std::mem::take(&mut *b.borrow_mut()))
}


/// Begin a read-tracking frame that subscribes nothing: reads still land in the buffer for
/// [`take_deps`], but no recorder queue is attached, so `State::get` only records.
///
/// This is what lets a stream recompute a closure and learn which states it read —
/// `snapshot_flow` (`docs/flow-design.md` layer 2) runs the closure inside one of these.
pub(crate) fn begin_tracking_frame() -> DependencyFrameGuard {
    push_dependency_frame(DepMode::Compose, None)
}

/// Run a block with dependency recording OFF, restoring whatever frame was active afterwards.
///
/// This is for user code the framework runs at a point where some *other* frame happens to be
/// active — a `side_effect` drained at the end of a compose that was itself started from a layout
/// pass has the outer Layout frame live again, and a read there would be recorded as that
/// composer's layout dependency under a slot key that does not belong to it.
pub(crate) fn begin_no_deps_frame() -> DependencyFrameGuard {
    push_dependency_frame(DepMode::None, None)
}

/// Finish recording and move the current buffer out without touching the outer frame.
pub(crate) fn take_deps() -> Vec<(Arc<StateSignal>, u64)> {
    DEP_MODE.with(|m| m.set(DepMode::None));
    DEP_REVISIONS.with(|r| r.borrow_mut().clear());
    DEP_BUFFER.with(|b| std::mem::take(&mut *b.borrow_mut()))
}

/// Checkpoint reads within one active frame. A caught user-code panic must not turn failed reads
/// into dependencies of a successful retry at the same stored slot identity.
pub(crate) struct DependencyReadCheckpoint {
    length: usize,
    subscription: Option<Arc<ComposerSubscription>>,
    baseline_signals: std::collections::HashSet<StateId>,
    committed: bool,
}

pub(crate) fn checkpoint_dependency_reads() -> DependencyReadCheckpoint {
    let subscription = RECORDER_QUEUE.with(|q| q.borrow().as_ref().and_then(Weak::upgrade));
    let baseline_signals = subscription
        .as_ref()
        .map(|queue| queue.signal_ids())
        .unwrap_or_default();
    DependencyReadCheckpoint {
        length: DEP_BUFFER.with(|b| b.borrow().len()),
        subscription,
        baseline_signals,
        committed: false,
    }
}

impl DependencyReadCheckpoint {
    pub(crate) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for DependencyReadCheckpoint {
    fn drop(&mut self) {
        if !self.committed {
            DEP_BUFFER.with(|b| b.borrow_mut().truncate(self.length));
            FRAME_SUBSCRIBED.with(|s| s.borrow_mut().retain(|id, _| self.baseline_signals.contains(id)));
            if let Some(queue) = &self.subscription {
                queue.retain_signals(&self.baseline_signals);
            }
        }
    }
}

/// State::get records only while a compose/layout dependency frame is active.
pub(crate) fn record_dep(
    signal: Arc<StateSignal>,
    slot_key: u64,
) -> Option<(Arc<ComposerSubscription>, u64)> {
    let mode = DEP_MODE.with(|m| m.get());
    if mode == DepMode::None {
        return None;
    }
    if mode == DepMode::Place {
        PLACE_BUFFER.with(|b| b.borrow_mut().push((signal.clone(), slot_key)));
    } else {
        DEP_BUFFER.with(|b| b.borrow_mut().push((signal.clone(), slot_key)));
    }

    // Do not hold a TLS RefCell borrow while tracking or subscribing. Those
    // operations may invoke code that reads State again.
    let recorder = RECORDER_QUEUE.with(|q| q.borrow().clone().and_then(|weak| weak.upgrade()));
    let Some(recorder) = recorder else {
        return None;
    };
    let sid = signal.id();
    if let Some(rev) = FRAME_SUBSCRIBED.with(|s| s.borrow().get(&sid).copied()) {
        return Some((recorder, rev));
    }
    let observed_revision = recorder.subscribe_signal(&signal);
    if let Some(rev) = observed_revision {
        FRAME_SUBSCRIBED.with(|s| {
            s.borrow_mut().insert(sid, rev);
        });
    }
    observed_revision.map(|revision| (recorder, revision))
}

/// Records the revision a tracked read observed. The read recheck uses it to tell a read that
/// crossed a write from one that saw a stable value.
pub(crate) fn note_observed_revision(signal: Arc<StateSignal>, revision: u64) {
    if DEP_MODE.with(|m| m.get()) == DepMode::None {
        return;
    }
    DEP_REVISIONS.with(|r| r.borrow_mut().push((signal, revision)));
}

/// Marks the start of a read run whose writes-after-read must be detected.
pub(crate) struct DependencyRevisionCheckpoint {
    length: usize,
    committed: bool,
}

pub(crate) fn checkpoint_dependency_revisions() -> DependencyRevisionCheckpoint {
    DependencyRevisionCheckpoint {
        length: DEP_REVISIONS.with(|r| r.borrow().len()),
        committed: false,
    }
}

impl DependencyRevisionCheckpoint {
    /// Reads made since the checkpoint that no longer see the revision they observed.
    pub(crate) fn first_signal_written_since(&self) -> Option<StateId> {
        DEP_REVISIONS.with(|r| {
            r.borrow()
                .iter()
                .skip(self.length)
                .find(|(signal, observed)| signal.revision() != *observed)
                .map(|(signal, _)| signal.id())
        })
    }

    pub(crate) fn commit(&mut self) {
        self.committed = true;
    }
}

impl Drop for DependencyRevisionCheckpoint {
    fn drop(&mut self) {
        if !self.committed {
            DEP_REVISIONS.with(|r| r.borrow_mut().truncate(self.length));
        }
    }
}

// ── Event-loop wake bridge ──

/// Global wake callback (injected into the EventLoopProxy by app::run_app; a State change inside a coroutine wakes the event loop)
static WAKE_FN: std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync + 'static>>> =
    std::sync::Mutex::new(None);

pub(crate) fn set_wake_fn(f: impl Fn() + Send + Sync + 'static) {
    *WAKE_FN.lock().unwrap() = Some(Box::new(f));
}

/// Wake the event loop once (called after animation registration).
pub(crate) fn wake_loop() {
    if let Some(ref f) = *WAKE_FN.lock().unwrap() {
        f();
    }
}

// ── Instance-scoped dependency recording (replaces the global RECORDED_DEPS + DEP_REGISTRAR) ──

// ── Dependency capture for cached derivations ──
//
// `DerivedValue` caches its result, so it has to re-subscribe each reader to exactly the sources the
// computation read. The capture records the same `(signal, revision)` pairs the dependency frame
// records, which lets a later read both validate the cache and re-register the reader.

thread_local! {
    static CAPTURE: std::cell::RefCell<Vec<Vec<(Arc<StateSignal>, u64)>>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static CAPTURE_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn note_capture(signal: &Arc<StateSignal>) {
    if CAPTURE_DEPTH.with(std::cell::Cell::get) == 0 {
        return;
    }
    // Every open frame, not just the innermost: an outer derivation depends on what an inner one
    // read, transitively.
    CAPTURE.with(|frames| {
        let mut frames = frames.borrow_mut();
        for frame in frames.iter_mut() {
            frame.push((signal.clone(), signal.revision()));
        }
    });
}

/// Run `f`, returning its value and every state it read with the revision observed at the read.
pub(crate) fn capture_deps<T>(f: impl FnOnce() -> T) -> (T, Vec<(Arc<StateSignal>, u64)>) {
    CAPTURE.with(|frames| frames.borrow_mut().push(Vec::new()));
    CAPTURE_DEPTH.with(|depth| depth.set(depth.get() + 1));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    CAPTURE_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    let reads = CAPTURE
        .with(|frames| frames.borrow_mut().pop())
        .unwrap_or_default();
    match outcome {
        Ok(value) => (value, reads),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Called from State::get: records the dependency when inside a compose context
pub(crate) fn register_dependency(
    signal: Arc<StateSignal>,
) -> Option<(Arc<ComposerSubscription>, u64)> {
    note_capture(&signal);
// Dependency registration target: when the scope stack is non-empty → the innermost scope (reads inside a composition scope but outside a component);
// otherwise → the current slot key (reads inside a component's build)
    let mut registration = None;
    crate::runtime::composer::with_active_scope(|key| {
        registration = record_dep(signal, key);
    });
    registration
}
