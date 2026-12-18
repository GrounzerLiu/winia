//! First-write geometry pre-images for a layout transaction (design section 7).
//!
//! The whole-arena snapshot in `transactions.rs` is still the rollback oracle while writers are
//! converted. A writer calls [`record_geometry_preimage`] before it changes a field the snapshot
//! covers; the first call for a node in the active pass stores that node's geometry, and later
//! calls for the same node do nothing. Outside a layout transaction the call is a no-op, so
//! scroll and focus routing that write node geometry outside layout are left alone.
//!
//! A frame belongs to exactly one layout transaction. Subcomposition runs its own layout on a
//! separate composer while the outer pass is still measuring, so frames form a stack: the inner
//! frame captures its own arena's indices, and the outer frame is current again once it ends.

use std::cell::RefCell;

use super::transactions::LayoutNodeTransactionState;
use crate::layout::node::LayoutNode;

struct Frame {
    id: u64,
    /// One stamp per node index: equal to `id` when this frame already captured that node.
    stamps: Vec<u64>,
    entries: Vec<LayoutNodeTransactionState>,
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

/// Opens a journal frame for a layout transaction and returns its id.
pub(super) fn begin_geometry_journal() -> u64 {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        journals.next_id = journals.next_id.wrapping_add(1);
        if journals.next_id == 0 {
            journals.next_id = 1;
        }
        let id = journals.next_id;
        let mut frame = journals.spare.pop().unwrap_or(Frame {
            id: 0,
            stamps: Vec::new(),
            entries: Vec::new(),
        });
        frame.id = id;
        frame.entries.clear();
        // Stamps left by an earlier frame hold that frame's id, which is never this `id`.
        journals.frames.push(frame);
        id
    })
}

/// Captures `nodes[idx]` geometry unless the active pass already captured it. No-op when no
/// layout transaction is active.
pub(crate) fn record_geometry_preimage(nodes: &[LayoutNode], idx: usize) {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(frame) = journals.frames.last_mut() else {
            return;
        };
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

/// Ends the frame opened by [`begin_geometry_journal`]. With `keep_entries` the pre-images are
/// returned for rollback; otherwise the frame's buffers are recycled for the next pass.
pub(super) fn end_geometry_journal(
    id: u64,
    keep_entries: bool,
) -> Vec<LayoutNodeTransactionState> {
    JOURNALS.with(|cell| {
        let mut journals = cell.borrow_mut();
        let Some(mut frame) = journals.frames.pop() else {
            debug_assert!(false, "geometry journal frame missing");
            return Vec::new();
        };
        debug_assert_eq!(frame.id, id, "geometry journal frames end in order");
        if keep_entries {
            std::mem::take(&mut frame.entries)
        } else {
            frame.entries.clear();
            journals.spare.push(frame);
            Vec::new()
        }
    })
}
