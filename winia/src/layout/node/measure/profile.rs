//! Opt-in phase accounting for the layout benchmark.
//!
//! Policy timers charge nested work once. A parent policy's own duration excludes
//! time already charged to a descendant policy measure or place call.

use std::cell::Cell;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
#[doc(hidden)]
pub struct LayoutPhaseProfile {
    pub transaction: Duration,
    /// The node geometry capture inside `LayoutTransaction::new` (a subset of `transaction`).
    pub transaction_nodes: Duration,
    /// The map, queue and scroll-limit clones inside `LayoutTransaction::new` (also a subset).
    pub transaction_maps: Duration,
    /// Sizes the transaction snapshot had to copy, for attributing `transaction_maps`.
    pub layout_slot_reads_len: usize,
    pub layout_deps_len: usize,
    pub layout_dirty_keys_len: usize,
    pub pending_len: usize,
    pub invalidation: Duration,
    pub measure_place: Duration,
    pub adoption: Duration,
    pub index: Duration,
    pub reconcile: Duration,
    pub commit: Duration,
    pub callbacks: Duration,
    pub policy_measure: Duration,
    pub policy_place: Duration,
    pub total: Duration,
    pub real_measures: u64,
    pub arena_slots: usize,
}

pub(crate) enum LayoutPhase {
    Transaction,
    Invalidation,
    MeasurePlace,
    Adoption,
    Index,
    Reconcile,
    Commit,
    Callbacks,
}

pub(crate) struct LayoutClock {
    start: Instant,
    previous: Instant,
    measure_start: u64,
    profile: LayoutPhaseProfile,
}

impl LayoutClock {
    pub(crate) fn start() -> Self {
        let _ = take_policy_profile();
        Self {
            start: Instant::now(),
            previous: Instant::now(),
            measure_start: super::engine::MEASURE_COUNT.with(Cell::get),
            profile: LayoutPhaseProfile::default(),
        }
    }

    pub(crate) fn mark(&mut self, phase: LayoutPhase) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.previous);
        self.previous = now;
        let destination = match phase {
            LayoutPhase::Transaction => &mut self.profile.transaction,
            LayoutPhase::Invalidation => &mut self.profile.invalidation,
            LayoutPhase::MeasurePlace => &mut self.profile.measure_place,
            LayoutPhase::Adoption => &mut self.profile.adoption,
            LayoutPhase::Index => &mut self.profile.index,
            LayoutPhase::Reconcile => &mut self.profile.reconcile,
            LayoutPhase::Commit => &mut self.profile.commit,
            LayoutPhase::Callbacks => &mut self.profile.callbacks,
        };
        *destination += elapsed;
    }

    pub(crate) fn set_transaction_split(&mut self, nodes: Duration, maps: Duration) {
        self.profile.transaction_nodes = nodes;
        self.profile.transaction_maps = maps;
    }

    pub(crate) fn set_transaction_sizes(&mut self, slot_reads: usize, deps: usize, dirty: usize, pending: usize) {
        self.profile.layout_slot_reads_len = slot_reads;
        self.profile.layout_deps_len = deps;
        self.profile.layout_dirty_keys_len = dirty;
        self.profile.pending_len = pending;
    }

    pub(crate) fn finish(mut self, arena_slots: usize) -> LayoutPhaseProfile {
        self.profile.total = self.start.elapsed();
        self.profile.real_measures = super::engine::MEASURE_COUNT
            .with(Cell::get)
            .saturating_sub(self.measure_start);
        (self.profile.policy_measure, self.profile.policy_place) = take_policy_profile();
        self.profile.arena_slots = arena_slots;
        self.profile
    }
}

thread_local! {
    static POLICY_TIMES: Cell<(Duration, Duration)> = const { Cell::new((Duration::ZERO, Duration::ZERO)) };
}

pub(crate) enum PolicyPhase {
    Measure,
    Place,
}

pub(crate) struct PolicyProfileGuard {
    phase: PolicyPhase,
    start: Instant,
    saved: (Duration, Duration),
}

impl PolicyProfileGuard {
    pub(crate) fn start(phase: PolicyPhase) -> Self {
        Self {
            phase,
            start: Instant::now(),
            saved: POLICY_TIMES.with(Cell::get),
        }
    }
}

impl Drop for PolicyProfileGuard {
    fn drop(&mut self) {
        let accumulated = POLICY_TIMES.with(|times| times.replace(self.saved));
        let nested = (
            accumulated.0.saturating_sub(self.saved.0),
            accumulated.1.saturating_sub(self.saved.1),
        );
        let nested_total = nested.0.saturating_add(nested.1);
        let own = self.start.elapsed().saturating_sub(nested_total);
        POLICY_TIMES.with(|times| {
            let next = match self.phase {
                PolicyPhase::Measure => (
                    self.saved.0.saturating_add(nested.0).saturating_add(own),
                    self.saved.1.saturating_add(nested.1),
                ),
                PolicyPhase::Place => (
                    self.saved.0.saturating_add(nested.0),
                    self.saved.1.saturating_add(nested.1).saturating_add(own),
                ),
            };
            times.set(next);
        });
    }
}

fn take_policy_profile() -> (Duration, Duration) {
    POLICY_TIMES.with(|times| times.replace((Duration::ZERO, Duration::ZERO)))
}
