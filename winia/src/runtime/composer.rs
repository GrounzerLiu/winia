//! Composition engine — ComposeCtx and Composer
//!
//! ComposeCtx is the entry point for composable functions and provides:
//! - remember(): persists state across recomposition (returns the same State instance)
//! - next_key(): generates composition keys for start_node/end_node
//!
//! Composer manages the lifecycle of the composition tree:
//! - SlotTable: stores composition nodes and remembered state
//! - Recomposition scheduling: batches state changes and recomposes on the next frame
//! - Key management: a globally unique key counter

use crate::layout::constraints::Constraints;
use crate::layout::node::{LayoutNode, MeasurePolicy};
use crate::modifier::Modifier;
use crate::runtime::state::{ComposerSubscription, State, StateId, StateSignal};
use crate::transition::{ActiveFlight, FlightId, PendingSource, SharedBounds};
use std::any::Any;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hasher;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// RAII guard: automatically pops the statement when the statement scope ends (including early exits via return/break/continue/panic).
/// Zero-sized — Drop operates on the thread_local stack directly (holds no &mut ctx, so no borrow conflicts).
pub struct StmtGuard;

impl Drop for StmtGuard {
    fn drop(&mut self) {
        STMT_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// RAII composition scope guard — calls end_scope on Drop (paired with start_scope_guarded).
/// Holds a raw composer pointer: within the guard's lifetime the composer must stay alive and see no concurrent access
/// (composition is single-threaded); the `#[composable]` macro injects the guard, declared at the top of the function, and it drops
/// last on return — end_scope runs after all statement guards pop, so the pairing is correct.
pub struct ScopeGuard {
    composer: *mut Composer,
}
impl Drop for ScopeGuard {
    fn drop(&mut self) {
        unsafe {
            (*self.composer).end_scope();
        }
    }
}

thread_local! { static ACTIVE_SLOT_KEY: Cell<u64> = const { Cell::new(0) }; }
thread_local! { static GROUP_STACK: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) }; }
thread_local! { static STMT_STACK: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) }; }

/// A saved outer runtime context. The current TLS values are replaced with
/// empty values while a nested Composer compose/layout call is active.
struct RuntimeFrame {
    id: u64,
    active_slot_key: u64,
    group_stack: Vec<u64>,
    stmt_stack: Vec<(u32, u32)>,
    measured_layout_keys: Option<HashSet<u64>>,
    placed_only_keys: Option<HashSet<u64>>,
}

/// Restores the surrounding runtime context on normal return and panic.
pub(crate) struct RuntimeFrameGuard {
    id: u64,
    active: bool,
}

static NEXT_RUNTIME_FRAME_ID: AtomicU64 = AtomicU64::new(1);
/// Stable Composer identities (Phase 4 cross-composer flight matching).
static NEXT_COMPOSER_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Saved outer runtime contexts, kept in strict LIFO order.
    static RUNTIME_FRAME_STACK: RefCell<Vec<RuntimeFrame>> = const { RefCell::new(Vec::new()) };
    /// Set only while layout measurement is traversing nodes.
    static MEASURED_LAYOUT_KEYS: RefCell<Option<HashSet<u64>>> = const { RefCell::new(None) };
    /// Slot keys of nodes that replayed `place` from their cached recipe this layout pass.
    static PLACED_ONLY_KEYS: RefCell<Option<HashSet<u64>>> = const { RefCell::new(None) };
    /// Set by a `MeasurePolicy` that needs the frame to compose again after this layout.
    static COMPOSE_AFTER_LAYOUT: Cell<bool> = const { Cell::new(false) };
}

/// A measure policy asks the frame to compose again after this layout pass.
///
/// A container can discover DURING measurement that the composition it was handed cannot satisfy the
/// space it is being measured in: `LazyColumn` composes its window in `build` from the viewport the
/// previous frame measured, so the frame the viewport grows on composes too few items and shows an empty
/// bottom for one frame (`docs/lazy-column.md`). Only a compose can add them, and the only place that
/// can ask for one is the policy that noticed.
///
/// **Precision is the point.** A frame handler could instead converge whenever composition work is
/// pending after `layout`, which is simpler and costs double: a measure writes back derived values too
/// (`LazyColumn`'s anchor), and those are pending nearly every scrolling frame. Measured on a 800-row
/// list scrolling one row per frame, that loop took 2 passes on 4 of 5 frames; this request is raised
/// only by the "I am short of content" case.
pub fn request_compose_after_layout() {
    debug_assert!(
        crate::layout::node::intrinsic_probe_query().is_none(),
        "request_compose_after_layout() must not be called during an intrinsic probe"
    );
    COMPOSE_AFTER_LAYOUT.with(|c| c.set(true));
}

/// Whether a measure asked for a compose after this layout, clearing the request. The frame handler
/// loops on this — see [`request_compose_after_layout`] for why it is not a pending-state query.
pub fn take_compose_after_layout() -> bool {
    COMPOSE_AFTER_LAYOUT.with(|c| c.replace(false))
}

fn begin_runtime_frame() -> RuntimeFrameGuard {
    let id = NEXT_RUNTIME_FRAME_ID.fetch_add(1, Ordering::Relaxed);
    let previous = RuntimeFrame {
        id,
        active_slot_key: ACTIVE_SLOT_KEY.with(|slot| {
            let previous = slot.get();
            slot.set(0);
            previous
        }),
        group_stack: GROUP_STACK.with(|groups| std::mem::take(&mut *groups.borrow_mut())),
        stmt_stack: STMT_STACK.with(|stmts| std::mem::take(&mut *stmts.borrow_mut())),
        measured_layout_keys: MEASURED_LAYOUT_KEYS
            .with(|keys| std::mem::replace(&mut *keys.borrow_mut(), None)),
        placed_only_keys: PLACED_ONLY_KEYS
            .with(|keys| std::mem::replace(&mut *keys.borrow_mut(), None)),
    };
    RUNTIME_FRAME_STACK.with(|frames| frames.borrow_mut().push(previous));
    RuntimeFrameGuard { id, active: true }
}

fn restore_runtime_frame(id: u64) -> bool {
    let previous = RUNTIME_FRAME_STACK.with(|frames| {
        let mut frames = frames.borrow_mut();
        if frames.last().map(|frame| frame.id) != Some(id) {
            return None;
        }
        frames.pop()
    });
    let Some(previous) = previous else {
        // Drop must not panic while unwinding. A non-LIFO guard is a caller
        // error; leave the active frame untouched rather than corrupting it.
        return false;
    };

    ACTIVE_SLOT_KEY.with(|slot| slot.set(previous.active_slot_key));
    GROUP_STACK.with(|groups| *groups.borrow_mut() = previous.group_stack);
    STMT_STACK.with(|stmts| *stmts.borrow_mut() = previous.stmt_stack);
    MEASURED_LAYOUT_KEYS.with(|keys| *keys.borrow_mut() = previous.measured_layout_keys);
    PLACED_ONLY_KEYS.with(|keys| *keys.borrow_mut() = previous.placed_only_keys);
    true
}

impl Drop for RuntimeFrameGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = restore_runtime_frame(self.id);
            self.active = false;
        }
    }
}

/// Parameter values (for the phase-5 parameter-equality skip) — parameters staged by `ComposeCtx::changed`,
/// supporting cross-frame comparison by type (`Box<dyn Any>` cannot do generic PartialEq, so a trait object bridges it).
pub(crate) trait ParamValue: Any {
    fn eq_any(&self, other: &dyn Any) -> bool;

    /// Overwrite this value with `value` when it has this slot's type; report whether it did.
    ///
    /// This is what lets `changed` REUSE a box instead of allocating one per call: the buffer it writes
    /// into is the previous frame's parameter vector, handed back by the slot (see
    /// `Composer::commit_pending_params`), so a container that declares the same parameter types every
    /// frame — every container in a list — overwrites storage that is already the right shape. A value
    /// whose type does not match reports `false` and the caller allocates instead.
    fn set_from_any(&mut self, value: &dyn Any) -> bool;
}

impl<T: PartialEq + Clone + 'static> ParamValue for T {
    fn eq_any(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<T>() == Some(self)
    }

    fn set_from_any(&mut self, value: &dyn Any) -> bool {
        match value.downcast_ref::<T>() {
            Some(value) => {
                *self = value.clone();
                true
            }
            None => false,
        }
    }
}

/// Test-only count of parameter BOXES allocated, so a test can assert the recycling actually recycles.
/// A behavioural test cannot see it: reusing a box and allocating one produce identical state.
#[cfg(test)]
pub(crate) mod param_alloc {
    use std::cell::Cell;

    thread_local! {
        static ALLOCS: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn count() -> u64 {
        ALLOCS.with(|c| c.get())
    }

    pub(crate) fn reset() {
        ALLOCS.with(|c| c.set(0));
    }

    #[inline]
    pub(super) fn note() {
        ALLOCS.with(|c| c.set(c.get() + 1));
    }
}

/// Whether two parameter sequences are equal item by item (same count + identical types and values)
fn params_equal(a: &[Box<dyn ParamValue>], b: &[Box<dyn ParamValue>]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).all(|(x, y)| x.eq_any(&**y))
}

/// Read the dependency registration target of the current composition scope: the innermost scope (container component / function scope);
/// when the scope stack is empty (outside composition / measuring) → ACTIVE_SLOT_KEY.
pub(crate) fn with_active_scope(f: impl FnOnce(u64)) {
    // The unified dependency registration target = the innermost scope (pushed when a container component calls start_restartable_group and
    // when a `#[composable]` function calls start_scope): reads inside a component (Text build) register to the nearest
    // container scope (mirroring Compose's ReplaceGroup inline semantics); expressions inside a content closure register to
    // the container scope they run in. NODE_DEPTH no longer participates (it previously made content scopes miss dependencies —
    // inside a content closure NODE_DEPTH was always ≥1, so it always fell through to ACTIVE_SLOT_KEY).
    // when the scope stack is empty (outside composition / during measurement) → fall back to ACTIVE_SLOT_KEY (the measured node)
    GROUP_STACK.with(|s| {
        let s = s.borrow();
        if let Some(&k) = s.last() {
            f(k);
        } else {
            with_active_slot_key(f);
        }
    });
}

/// Read the slot key of the current compose position (used by state.rs for dependency tracking)
pub(crate) fn with_active_slot_key(f: impl FnOnce(u64)) {
    ACTIVE_SLOT_KEY.with(|c| f(c.get()));
}

/// key = fnv(base, ordinal) — mixes the identity and the instance ordinal across all 64 bits, losing no entropy.
/// A concatenation scheme (`(base << 32) | c` or `high 32 bits of base | c`) would truncate base to 32 bits
/// → an identity space of 2^32 (high collision odds — checkbox loop children collide immediately).
pub(crate) fn mix_key(base: u64, c: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    h ^= base;
    h = h.wrapping_mul(0x100000001b3);
    h ^= c;
    h = h.wrapping_mul(0x100000001b3);
    h
}

/// Set the current slot key (measure_node uses it to register dynamic-size dependencies against the node)
pub(crate) fn set_active_slot_key(key: u64) {
    ACTIVE_SLOT_KEY.with(|c| c.set(key));
    MEASURED_LAYOUT_KEYS.with(|keys| {
        if let Some(keys) = keys.borrow_mut().as_mut() {
            keys.insert(key);
        }
    });
}

/// The slot key measurement is currently attributing reads to.
///
/// Read by `measure_node_inner` before it arms its own key, so the key it displaced can be put back
/// when it returns — see `ActiveSlotKeyGuard` there for why a parent's post-child read needs that.
pub(crate) fn active_slot_key() -> u64 {
    ACTIVE_SLOT_KEY.with(|c| c.get())
}

/// Sets the active slot key without recording the key as measured. Used by a placement-only pass,
/// which must not replace the slot's measurement reads.
pub(crate) fn set_active_slot_key_untracked(key: u64) {
    ACTIVE_SLOT_KEY.with(|c| c.set(key));
}

pub(crate) fn begin_place_only_tracking() {
    PLACED_ONLY_KEYS.with(|keys| *keys.borrow_mut() = Some(HashSet::new()));
}

pub(crate) fn take_place_only_keys() -> HashSet<u64> {
    PLACED_ONLY_KEYS.with(|keys| keys.borrow_mut().take().unwrap_or_default())
}

pub(crate) fn note_place_only_key(key: u64) {
    PLACED_ONLY_KEYS.with(|keys| {
        if let Some(keys) = keys.borrow_mut().as_mut() {
            keys.insert(key);
        }
    });
}

fn begin_layout_measure_tracking() {
    MEASURED_LAYOUT_KEYS.with(|keys| *keys.borrow_mut() = Some(HashSet::new()));
}

fn take_layout_measure_keys() -> HashSet<u64> {
    MEASURED_LAYOUT_KEYS.with(|keys| keys.borrow_mut().take().unwrap_or_default())
}

mod ctx;
mod engine;
mod geometry_journal;
mod slot_table;
mod transactions;

pub(crate) use geometry_journal::{
    defer_node_free_for, record_child_links_preimage_for, record_geometry_preimage,
    record_geometry_preimage_for, record_node_allocated_for, record_node_freed_for,
    record_policy_allocated_for, record_policy_freed_for, record_scroll_limit_preimage,
};

#[cfg(target_os = "android")]
pub use ctx::AndroidUi;
pub use ctx::ComposeCtx;
pub use engine::Composer;
pub use slot_table::GroupStatus;
use slot_table::{NodeDesc, SlotTableRuntimeSnapshot};
pub(crate) use slot_table::{SlotStatus, SlotTable};

#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod tests;
