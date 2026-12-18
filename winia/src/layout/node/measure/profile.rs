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
    /// Sub-splits of the three phases that remain large; each also adds into its parent.
    pub invalidation_consume: Duration,
    pub invalidation_propagate: Duration,
    pub index_clear: Duration,
    pub index_walk: Duration,
    pub deps_record: Duration,
    pub deps_apply: Duration,
    pub selection_reindex: Duration,
    pub subscription_cleanup: Duration,
    pub policy_measure: Duration,
    pub policy_place: Duration,
    /// The per-child attribute scan at the top of `measure_flex` (a subset of `measure_place`).
    pub flex_attrs: Duration,
    /// Everything in `measure_flex` except the per-child attribute scan: the phase loop, alignment
    /// lines, and placement construction (also inside `policy_measure`).
    pub flex_body: Duration,
    /// Skia paragraph layout inside the measured text leaves (also inside `policy_measure`).
    pub text_measure: Duration,
    /// `measure_node` entries and the folded subset of them, per frame.
    pub measure_calls: u64,
    pub measure_folds: u64,
    pub total: Duration,
    pub real_measures: u64,
    pub arena_slots: usize,
}

pub(crate) enum LayoutPhase {
    Transaction,
    Invalidation,
    ConsumeInvalidation,
    PropagateInvalidation,
    MeasurePlace,
    Adoption,
    Index,
    IndexClear,
    IndexWalk,
    Reconcile,
    DepsRecord,
    DepsApply,
    SelectionReindex,
    SubscriptionCleanup,
    Commit,
    Callbacks,
}

pub(crate) struct LayoutClock {
    start: Instant,
    previous: Instant,
    measure_start: u64,
    calls_start: u64,
    folds_start: u64,
    profile: LayoutPhaseProfile,
}

impl LayoutClock {
    pub(crate) fn start() -> Self {
        let _ = take_policy_profile();
        Self {
            start: Instant::now(),
            previous: Instant::now(),
            measure_start: super::engine::MEASURE_COUNT.with(Cell::get),
            calls_start: super::engine::MEASURE_CALLS.with(Cell::get),
            folds_start: super::engine::MEASURE_FOLDS.with(Cell::get),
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
            LayoutPhase::ConsumeInvalidation => &mut self.profile.invalidation_consume,
            LayoutPhase::PropagateInvalidation => &mut self.profile.invalidation_propagate,
            LayoutPhase::MeasurePlace => &mut self.profile.measure_place,
            LayoutPhase::Adoption => &mut self.profile.adoption,
            LayoutPhase::Index => &mut self.profile.index,
            LayoutPhase::IndexClear => &mut self.profile.index_clear,
            LayoutPhase::IndexWalk => &mut self.profile.index_walk,
            LayoutPhase::Reconcile => &mut self.profile.reconcile,
            LayoutPhase::DepsRecord => &mut self.profile.deps_record,
            LayoutPhase::DepsApply => &mut self.profile.deps_apply,
            LayoutPhase::SelectionReindex => &mut self.profile.selection_reindex,
            LayoutPhase::SubscriptionCleanup => &mut self.profile.subscription_cleanup,
            LayoutPhase::Commit => &mut self.profile.commit,
            LayoutPhase::Callbacks => &mut self.profile.callbacks,
        };
        *destination += elapsed;
        // The fine-grained phases are subsets of the coarse ones; keep the parent in step so the
        // table and the unattributed-time row stay meaningful.
        let parent = match phase {
            LayoutPhase::ConsumeInvalidation | LayoutPhase::PropagateInvalidation => {
                Some(&mut self.profile.invalidation)
            }
            LayoutPhase::IndexClear | LayoutPhase::IndexWalk => Some(&mut self.profile.index),
            LayoutPhase::DepsRecord
            | LayoutPhase::DepsApply
            | LayoutPhase::SelectionReindex
            | LayoutPhase::SubscriptionCleanup => Some(&mut self.profile.reconcile),
            _ => None,
        };
        if let Some(parent) = parent {
            *parent += elapsed;
        }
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
        self.profile.flex_attrs = FLEX_ATTR_TIME.with(|cell| cell.replace(Duration::ZERO));
        self.profile.flex_body = FLEX_PHASE_TIME.with(|cell| cell.replace(Duration::ZERO));
        self.profile.text_measure = TEXT_MEASURE_TIME.with(|cell| cell.replace(Duration::ZERO));
        self.profile.measure_calls = super::engine::MEASURE_CALLS
            .with(Cell::get)
            .saturating_sub(self.calls_start);
        self.profile.measure_folds = super::engine::MEASURE_FOLDS
            .with(Cell::get)
            .saturating_sub(self.folds_start);
        self.profile.arena_slots = arena_slots;
        self.profile
    }
}

thread_local! {
    static POLICY_TIMES: Cell<(Duration, Duration)> = const { Cell::new((Duration::ZERO, Duration::ZERO)) };
    static FLEX_ATTR_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static FLEX_PHASE_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static TEXT_MEASURE_TIME: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Charge the rest of `measure_flex`: the child phase loop, alignment lines and placement building.
pub(crate) fn add_flex_phases(elapsed: Duration) {
    FLEX_PHASE_TIME.with(|cell| cell.set(cell.get() + elapsed));
}

/// Charge a Skia paragraph layout, the shaping half of measuring a text leaf.
pub(crate) fn add_text_measure(elapsed: Duration) {
    TEXT_MEASURE_TIME.with(|cell| cell.set(cell.get() + elapsed));
}

/// Charge the flex attribute scan, so the benchmark can say how much of `measure_place` is the
/// per-child modifier lookups rather than measuring.
pub(crate) fn add_flex_attrs(elapsed: Duration) {
    FLEX_ATTR_TIME.with(|cell| cell.set(cell.get() + elapsed));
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
