//! First-write pre-images for a layout transaction (design section 7).
//!
//! Four categories live here so far (geometry, child links, scroll limits, allocation). A writer
//! calls [`record_geometry_preimage`] before it changes a
//! node's geometry, [`record_child_links_preimage`] before it re-parents a subtree, and
//! [`record_scroll_limit_preimage`] before it writes a scroll limit; the first call for a node or
//! state in the active pass stores the old value, and later calls do nothing. The arena records
//! every free-list mutation as an [`AllocationOp`] so rollback can undo the allocator without cloning
//! both vectors up front. A replaced subcomposition is DEFERRED instead of freed: the node keeps its
//! content and index until the pass commits, so rollback can re-link it, and commit frees it then.
//! Outside a layout transaction all of these are no-ops, so scroll and focus routing that write
//! outside layout are left alone. Rollback replays the entries in reverse and never notifies readers.
//!
//! A frame belongs to exactly one layout transaction. Subcomposition runs its own layout on a
//! separate composer while the outer pass is still measuring, so frames form a stack: the inner
//! frame captures its own arena's indices, and the outer frame is current again once it ends.

use std::cell::RefCell;
use std::collections::HashSet;

use super::transactions::LayoutNodeTransactionState;
use crate::layout::node::LayoutNode;
use crate::runtime::state::{State, StateId};

pub(super) struct ScrollLimitPreimage {
    state: State<f32>,
    previous: f32,
}

impl ScrollLimitPreimage {
    pub(super) fn state_id(&self) -> StateId {
        self.state.state_id()
    }

    pub(super) fn previous(&self) -> f32 {
        self.previous
    }

    /// Restores the old limit without waking or enqueueing any reader.
    pub(super) fn restore(&self) {
        self.state.as_raw().set_backchannel(self.previous);
    }
}

/// One free-list mutation in the order the arena performed it. Rollback replays the inverse of
/// each op in reverse: a push is undone by a pop and a pop by a push of the same index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AllocationOp {
    NodeFreed(usize),
    NodeAllocated(usize),
    PolicyFreed(usize),
    PolicyAllocated(usize),
}

/// A parent's links before the pass re-parented a subtree: its child indices, its adopted child and
/// the flag that a subcomposition lives under it.
pub(super) struct ChildLinksPreimage {
    pub(super) parent: usize,
    pub(super) children: Vec<usize>,
    pub(super) subcomposed_child: Option<usize>,
    pub(super) subcomposed: bool,
}

/// Pre-images collected by a rollback, newest write first. `deferred_frees` is returned on both
/// commit and rollback: commit frees those nodes for real, rollback leaves them in place because
/// their links were restored.
pub(super) struct GeometryJournalEntries {
    pub(super) geometry: Vec<LayoutNodeTransactionState>,
    pub(super) scroll_limits: Vec<ScrollLimitPreimage>,
    pub(super) allocations: Vec<AllocationOp>,
    pub(super) links: Vec<ChildLinksPreimage>,
    pub(super) deferred_frees: Vec<usize>,
}

struct Frame {
    id: u64,
    composer_id: u64,
    arena_id: u64,
    /// One stamp per node index: equal to `id` when this frame already captured that node.
    stamps: Vec<u64>,
    entries: Vec<LayoutNodeTransactionState>,
    /// Scroll-limit states this frame already captured, and their pre-images in write order.
    limit_seen: HashSet<StateId>,
    limit_entries: Vec<ScrollLimitPreimage>,
    /// Arena free-list operations in the order they happened.
    allocations: Vec<AllocationOp>,
    /// Parent link pre-images, one per parent, in the order first written.
    link_entries: Vec<ChildLinksPreimage>,
    link_seen: HashSet<usize>,
    /// Nodes a pass detached but did not free, so rollback can re-link them.
    deferred_frees: Vec<usize>,
}

struct Journals {
    next_id: u64,
    frames: Vec<Frame>,
    spare: Vec<Frame>,
}

thread_local! {
    static JOURNALS: RefCell<Journals> = RefCell::new(Journals {
        next_id: 0,
        frames: Vec::new(),
        spare: Vec::new(),
    });
}

/// Opens a journal frame bound to `(composer_id, arena_id)` and returns its id.
pub(super) fn begin_geometry_journal(composer_id: u64, arena_id: u64) -> u64 {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        journals.next_id = journals.next_id.wrapping_add(1);
        if journals.next_id == 0 {
            journals.next_id = 1;
        }
        let id = journals.next_id;
        let mut frame = journals.spare.pop().unwrap_or(Frame {
            id: 0,
            composer_id: 0,
            arena_id: 0,
            stamps: Vec::new(),
            entries: Vec::new(),
            limit_seen: HashSet::new(),
            limit_entries: Vec::new(),
            allocations: Vec::new(),
            link_entries: Vec::new(),
            link_seen: HashSet::new(),
            deferred_frees: Vec::new(),
        });
        frame.id = id;
        frame.composer_id = composer_id;
        frame.arena_id = arena_id;
        frame.entries.clear();
        frame.limit_seen.clear();
        frame.limit_entries.clear();
        frame.allocations.clear();
        frame.link_entries.clear();
        frame.link_seen.clear();
        frame.deferred_frees.clear();
        // Stamps left by an earlier frame hold that frame's id, which is never this `id`.
        journals.frames.push(frame);
        id
    })
}

/// Captures `nodes[idx]` geometry for `arena_id` unless the active pass already captured it.
/// Ignores writes whose `arena_id` does not match the active journal frame (e.g. a subcomposition
/// composing into its private arena while an outer layout pass is active).
pub(crate) fn record_geometry_preimage_for(arena_id: u64, nodes: &[LayoutNode], idx: usize) {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(frame) = journals.frames.last_mut() else {
            return;
        };
        if frame.arena_id != arena_id {
            return;
        }
        let Some(node) = nodes.get(idx) else {
            return;
        };
        if frame.stamps.len() <= idx {
            frame.stamps.resize(idx + 1, 0);
        }
        if frame.stamps[idx] == frame.id {
            return;
        }
        frame.stamps[idx] = frame.id;
        frame.entries.push(LayoutNodeTransactionState::capture(idx, node));
    });
}

/// Captures `nodes[idx]` geometry using the active checked layout host arena when inside
/// `MeasurePolicy::measure` (which borrows `&mut [LayoutNode]` without a `NodeArena`).
pub(crate) fn record_geometry_preimage(nodes: &[LayoutNode], idx: usize) {
    let Some(arena_id) = crate::layout::subcompose::active_layout_arena_id() else {
        return;
    };
    record_geometry_preimage_for(arena_id, nodes, idx);
}

/// Captures a scroll limit before a layout writer changes it. No-op outside a layout
/// transaction. The first call for a state in the active pass stores its pre-image.
pub(crate) fn record_scroll_limit_preimage(state: &State<f32>) {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(frame) = journals.frames.last_mut() else {
            return;
        };
        if frame.limit_seen.insert(state.state_id()) {
            frame.limit_entries.push(ScrollLimitPreimage {
                state: state.clone(),
                previous: state.peek(),
            });
        }
    });
}

/// Captures a parent's child links for `arena_id` before a pass re-parents a subtree. No-op
/// outside a layout transaction or when `arena_id` does not match the active journal frame.
pub(crate) fn record_child_links_preimage_for(
    arena_id: u64,
    nodes: &[LayoutNode],
    parent: usize,
) {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(frame) = journals.frames.last_mut() else {
            return;
        };
        if frame.arena_id != arena_id {
            return;
        }
        let Some(node) = nodes.get(parent) else {
            return;
        };
        if !frame.link_seen.insert(parent) {
            return;
        }
        frame.link_entries.push(ChildLinksPreimage {
            parent,
            children: node.children.clone(),
            subcomposed_child: node.subcomposed_child,
            subcomposed: node.subcomposed,
        });
    });
}

/// Keeps `idx` in `arena_id` instead of freeing it during a layout pass, so rollback can re-link it.
/// Returns false when no layout transaction for `arena_id` is active: the caller must free it.
pub(crate) fn defer_node_free_for(arena_id: u64, idx: usize) -> bool {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(frame) = journals.frames.last_mut() else {
            return false;
        };
        if frame.arena_id != arena_id {
            return false;
        }
        frame.deferred_frees.push(idx);
        true
    })
}

fn note_allocation(arena_id: u64, op: AllocationOp) {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(frame) = journals.frames.last_mut() else {
            return;
        };
        if frame.arena_id != arena_id {
            return;
        }
        frame.allocations.push(op);
    });
}

/// Records that `arena_id` put `idx` back on its free list. No-op outside its layout transaction.
pub(crate) fn record_node_freed_for(arena_id: u64, idx: usize) {
    note_allocation(arena_id, AllocationOp::NodeFreed(idx));
}

/// Records that `arena_id` took `idx` off its free list. No-op outside its layout transaction.
pub(crate) fn record_node_allocated_for(arena_id: u64, idx: usize) {
    note_allocation(arena_id, AllocationOp::NodeAllocated(idx));
}

/// Records that `arena_id` put policy slot `idx` back on its free list.
pub(crate) fn record_policy_freed_for(arena_id: u64, idx: usize) {
    note_allocation(arena_id, AllocationOp::PolicyFreed(idx));
}

/// Records that `arena_id` took policy slot `idx` off its free list.
pub(crate) fn record_policy_allocated_for(arena_id: u64, idx: usize) {
    note_allocation(arena_id, AllocationOp::PolicyAllocated(idx));
}

/// Ends the frame opened by [`begin_geometry_journal`]. With `keep_entries` the pre-images are
/// returned for rollback; otherwise the frame's buffers are recycled for the next pass.
pub(super) fn end_geometry_journal(
    id: u64,
    composer_id: u64,
    arena_id: u64,
    keep_entries: bool,
) -> GeometryJournalEntries {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(mut frame) = journals.frames.pop() else {
            debug_assert!(false, "journal frame missing");
            return GeometryJournalEntries {
                geometry: Vec::new(),
                scroll_limits: Vec::new(),
                allocations: Vec::new(),
                links: Vec::new(),
                deferred_frees: Vec::new(),
            };
        };
        debug_assert_eq!(frame.id, id, "journal frames end in order");
        debug_assert_eq!(frame.composer_id, composer_id, "journal composer matches");
        debug_assert_eq!(frame.arena_id, arena_id, "journal arena matches");
        let entries = if keep_entries {
            GeometryJournalEntries {
                geometry: std::mem::take(&mut frame.entries),
                scroll_limits: std::mem::take(&mut frame.limit_entries),
                allocations: std::mem::take(&mut frame.allocations),
                links: std::mem::take(&mut frame.link_entries),
                deferred_frees: std::mem::take(&mut frame.deferred_frees),
            }
        } else {
            GeometryJournalEntries {
                geometry: Vec::new(),
                scroll_limits: Vec::new(),
                allocations: Vec::new(),
                links: Vec::new(),
                deferred_frees: std::mem::take(&mut frame.deferred_frees),
            }
        };
        frame.entries.clear();
        frame.limit_seen.clear();
        frame.limit_entries.clear();
        frame.allocations.clear();
        frame.link_entries.clear();
        frame.link_seen.clear();
        frame.deferred_frees.clear();
        journals.spare.push(frame);
        entries
    })
}
