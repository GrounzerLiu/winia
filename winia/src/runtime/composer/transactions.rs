use super::engine::PendingLabel;
use super::*;
#[cfg(feature = "bench-internals")]
use std::time::{Duration, Instant};

pub(super) struct ComposeRuntimeSnapshot {
    pub(super) slot_table: SlotTableRuntimeSnapshot,
    pub(super) current_group_key: u32,
    pub(super) path_counters: crate::layout::node::SlotKeyMap<u32>,
    pub(super) remember_path_counters: crate::layout::node::SlotKeyMap<u32>,
    pub(super) provider_path_counters: crate::layout::node::SlotKeyMap<u32>,
    pub(super) scope_source_stack: Vec<Option<u64>>,
    pub(super) key_override_stack: Vec<(u64, usize)>,
    pub(super) pending_recomposition: VecDeque<u64>,
    pub(super) needs_recomposition: bool,
    pub(super) node_stack: Vec<usize>,
    pub(super) group_skip_stack: Vec<bool>,
    pub(super) overlay_active: HashMap<u64, bool>,
    pub(super) entered_compose_keys: crate::layout::node::SlotKeySet,
    pub(super) reused_nodes: crate::layout::node::NodeMarks,
    pub(super) pending_labels: Vec<PendingLabel>,
}

/// Restores the small, non-owning compose runtime context on panic. The full
/// SlotTable/arena transaction remains deliberately separate because it owns
/// `Box<dyn Any>` and user callbacks.
pub(super) struct ComposeRuntimeTransaction {
    pub(super) composer: *mut Composer,
    pub(super) committed: bool,
}

impl ComposeRuntimeTransaction {
    pub(super) fn new(composer: &mut Composer) -> Self {
        composer.compose_transaction = Some(composer.capture_compose_runtime());
        composer.slot_table.begin_tx();
        Self {
            composer,
            committed: false,
        }
    }

    pub(super) fn commit(&mut self) {
        self.committed = true;
        unsafe {
            (*self.composer).slot_table.commit_tx();
            (*self.composer).compose_transaction = None;
        }
    }
}

impl Drop for ComposeRuntimeTransaction {
    fn drop(&mut self) {
        if !self.committed {
            unsafe {
                (*self.composer).rollback_compose_runtime();
            }
        }
    }
}

/// Snapshot of mutable Composer state touched by layout. A measurement policy
/// can execute user code, so panic must preserve the last committed graph and
/// the invalidation batch for a retry.
pub(super) struct LayoutTransactionSnapshot {
    pub(super) pending: Vec<StateId>,
    pub(super) layout_dirty_keys: crate::layout::node::SlotKeySet,
    pub(super) place_dirty_keys: crate::layout::node::SlotKeySet,
    /// The reuse index this pass is about to rebuild, taken so a rollback can put it back.
    ///
    /// `None` means the pass kept the index (its structure and dirty epochs did not move, so the walk
    /// would have reproduced the same map): the composer still owns its map, and a rollback has
    /// nothing to restore.
    pub(super) prev_node_by_key: Option<crate::layout::node::NodeIndex>,
    /// The deep clone the transaction used to keep. `None` means the frame logged pre-images
    /// into `layout_slot_reads_undo` instead; `Some` is the benchmark comparison arm.
    pub(super) layout_slot_reads: Option<crate::layout::node::SlotKeyMap<HashSet<StateId>>>,
    /// Captured only when this pass actually rebuilds the reverse table; a pass that leaves the
    /// dependency graph alone never pays the copy.
    pub(super) layout_deps: Option<HashMap<StateId, HashSet<u64>>>,
    /// Captured only when this pass rebuilds the placement reverse table.
    pub(super) place_deps: Option<HashMap<StateId, HashSet<u64>>>,
    pub(super) layout_signal_handles: HashMap<StateId, Arc<StateSignal>>,
    pub(super) removed_slot_keys: HashSet<u64>,
    pub(super) pending_labels: Vec<PendingLabel>,
    pub(super) root: Option<usize>,
    pub(super) nodes_len: usize,
    pub(super) policies_len: usize,
    pub(super) index_structure_epoch: u64,
    pub(super) index_dirty_epoch: u64,
    pub(super) free_nodes: Vec<usize>,
    pub(super) free_policies: Vec<usize>,
    /// Pass-start geometry for every node, filled only in the test oracle mode. Production rollback
    /// restores geometry from the first-write journal and leaves this empty.
    pub(super) node_state: Vec<LayoutNodeTransactionState>,
    pub(super) geometry_oracle: bool,
    pub(super) scroll_limits: Vec<(crate::runtime::state::State<f32>, f32)>,
}

/// The state a layout frame can change on a node that already existed.
///
/// Deliberately NOT the whole node. `LayoutTransaction` exists so a panic mid-layout leaves the
/// composer recoverable, and what it keeps is the set of fields layout actually writes: measure writes
/// the size, the flags and the scroll metrics, and placement writes the position. What is left out is
/// out because layout cannot touch it — the modifier chain, the child list, the measure policy and the
/// content flags are all composition products, written by `materialize::materialize` while COMPOSING,
/// and the transaction's whole lifetime sits inside `layout()`.
///
/// Cloning them cost a `Vec` per node plus — through a `TextContent`'s `String` — a string per text
/// node, every frame. Measured at 4001 nodes, that clone was the single largest item in layout, larger
/// than measurement itself; removing it cut an idle 800-row frame by 40% (`docs/benchmarks.md`).
///
/// Rollback already forces a complete retry (`dirty = true`, cached constraints and paragraph cleared),
/// so nothing here has to preserve a partially rebuilt measurement either.
#[derive(Clone)]
pub(super) struct LayoutNodeTransactionState {
    pub(super) idx: usize,
    pub(super) focused: bool,
    pub(super) measured_size: crate::unit::Size,
    pub(super) position: crate::unit::Offset,
    pub(super) scroll_viewport_height: f32,
    pub(super) scroll_viewport_width: f32,
    pub(super) scroll_content_height: f32,
    pub(super) scroll_content_width: f32,
    pub(super) scroll_reverse: bool,
    pub(super) subcomposed: bool,
}

impl LayoutNodeTransactionState {
    pub(super) fn capture(idx: usize, node: &crate::layout::node::LayoutNode) -> Self {
        Self {
            idx,
            focused: node.focused,
            measured_size: node.measured_size,
            position: node.position,
            scroll_viewport_height: node.scroll_viewport_height,
            scroll_viewport_width: node.scroll_viewport_width,
            scroll_content_height: node.scroll_content_height,
            scroll_content_width: node.scroll_content_width,
            scroll_reverse: node.scroll_reverse,
            subcomposed: node.subcomposed,
        }
    }

    pub(super) fn restore(&self, node: &mut crate::layout::node::LayoutNode) {
        node.focused = self.focused;
        node.measured_size = self.measured_size;
        node.position = self.position;
        node.scroll_viewport_height = self.scroll_viewport_height;
        node.scroll_viewport_width = self.scroll_viewport_width;
        node.scroll_content_height = self.scroll_content_height;
        node.scroll_content_width = self.scroll_content_width;
        node.scroll_reverse = self.scroll_reverse;
        node.subcomposed = self.subcomposed;
        node.probe_cache = None;
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static PREP_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) struct LayoutTransaction {
    pub(super) composer: *mut Composer,
    pub(super) snapshot: Option<LayoutTransactionSnapshot>,
    pub(super) committed: bool,
    /// Frame id of this pass in `geometry_journal`; the frame records first-write geometry
    /// pre-images while the snapshot above stays the rollback oracle.
    pub(super) geometry_journal: u64,
    /// Split of this transaction's own cost, for the benchmark only.
    #[cfg(feature = "bench-internals")]
    pub(super) bench_split: (Duration, Duration),
    /// Sizes of the structures the snapshot copied, for the benchmark only.
    #[cfg(feature = "bench-internals")]
    pub(super) bench_sizes: (usize, usize, usize, usize),
}

impl LayoutTransaction {
    /// Takes the whole-tree reuse index layout is about to rebuild, and keeps it for rollback.
    ///
    /// `prev_node_by_key` is cleared and rebuilt from the arena by `layout()`
    /// (`collect_layout_index`), so the snapshot needs its old content only because a panic has to
    /// leave the composer exactly as it was — and that content is genuinely needed. It does not follow
    /// that it must be COPIED: the rebuild begins by clearing, so while the new content is being built
    /// nothing reads what the composer had. Moving the map into the snapshot is therefore equivalent,
    /// and it removed a deep clone of every node's cached entry — a `Modifier` (`Vec` + any strings)
    /// and a `RefCell` per node. Measured: 149 µs of an idle 800-row layout (4001 nodes), on a frame
    /// whose actual measurement folded in 0.04 µs (`docs/benchmarks.md`).
    ///
    /// What remains is the drop of the snapshot's map at commit (which the clone paid too) plus one
    /// allocation for the map being rebuilt — which is why `collect_layout_index` reserves up front
    /// rather than letting a `HashMap` grow into 4000 entries. Rollback is unchanged: it restores the
    /// map it took.
    pub(super) fn new(composer: &mut Composer) -> Self {
        // Capture geometry and both scroll axes before measurement. Reset only old marks;
        // the composer applies pending layout invalidations after this snapshot.
        #[cfg(feature = "bench-internals")]
        let capture_start = Instant::now();
        let reset_marks = composer.arena.root.is_some();
        #[cfg(any(test, feature = "bench-internals"))]
        let geometry_oracle = composer.geometry_snapshot_oracle;
        #[cfg(not(any(test, feature = "bench-internals")))]
        let geometry_oracle = false;
        let mut node_state = if geometry_oracle {
            Vec::with_capacity(composer.arena.nodes.len())
        } else {
            Vec::new()
        };
        let mut scroll_limits = Vec::new();
        if geometry_oracle {
            for (idx, node) in composer.arena.nodes.iter_mut().enumerate() {
                #[cfg(test)]
                PREP_VISITS.set(PREP_VISITS.get() + 1);
                node_state.push(LayoutNodeTransactionState::capture(idx, node));
                // The oracle arm keeps the old whole-tree scan; production collects only the
                // limits a writer actually touches, through `record_scroll_limit_preimage`.
                if let Some(scroll) = node.modifier.vertical_scroll_state() {
                    scroll_limits.push((scroll.fling_limit.clone(), scroll.fling_limit.peek()));
                }
                if let Some(scroll) = node.modifier.horizontal_scroll_state() {
                    scroll_limits.push((scroll.fling_limit.clone(), scroll.fling_limit.peek()));
                }
                if reset_marks {
                    node.layout_dirty = false;
                }
            }
            composer.arena.layout_dirty_nodes.clear();
            composer.arena.layout_dirty_full = false;
        } else if reset_marks {
            if composer.arena.layout_dirty_full {
                for node in composer.arena.nodes.iter_mut() {
                    #[cfg(test)]
                    PREP_VISITS.set(PREP_VISITS.get() + 1);
                    node.layout_dirty = false;
                }
                composer.arena.layout_dirty_nodes.clear();
                composer.arena.layout_dirty_full = false;
            } else {
                let dirty = std::mem::take(&mut composer.arena.layout_dirty_nodes);
                for idx in dirty {
                    if let Some(node) = composer.arena.nodes.get_mut(idx) {
                        #[cfg(test)]
                        PREP_VISITS.set(PREP_VISITS.get() + 1);
                        node.layout_dirty = false;
                    }
                }
            }
        } else {
            composer.arena.layout_dirty_nodes.clear();
            composer.arena.layout_dirty_full = false;
        }
        #[cfg(feature = "bench-internals")]
        let nodes_elapsed = capture_start.elapsed();
        #[cfg(feature = "bench-internals")]
        let maps_start = Instant::now();

        // Production keeps pre-images of the entries the frame rewrites. The deep clone stays
        // reachable under `bench-internals` so one release binary can compare both arms.
        let layout_slot_reads = {
            #[cfg(any(test, feature = "bench-internals"))]
            {
                if composer.bench_layout_snapshot_clone {
                    Some(composer.layout_slot_reads.clone())
                } else {
                    None
                }
            }
            #[cfg(not(any(test, feature = "bench-internals")))]
            {
                None
            }
        };
        #[cfg(feature = "bench-internals")]
        let snapshot_sizes = (
            composer.layout_slot_reads.len(),
            composer.layout_deps.len(),
            composer.layout_dirty_keys.len(),
            composer.pending_states.pending_ids().len(),
        );

        let composer_id = composer.composer_id;
        let arena_id = composer.arena.arena_id;
        let geometry_journal = super::geometry_journal::begin_geometry_journal(composer_id, arena_id);
        let mut transaction = Self {
            composer: composer as *mut Composer,
            snapshot: Some(LayoutTransactionSnapshot {
                pending: composer.pending_states.pending_ids(),
                layout_dirty_keys: composer.layout_dirty_keys.clone(),
                place_dirty_keys: composer.place_dirty_keys.clone(),
                prev_node_by_key: None,
                layout_slot_reads,
                layout_deps: {
                    #[cfg(any(test, feature = "bench-internals"))]
                    {
                        if composer.bench_clone_layout_deps {
                            Some(composer.layout_deps.clone())
                        } else {
                            None
                        }
                    }
                    #[cfg(not(any(test, feature = "bench-internals")))]
                    {
                        None
                    }
                },
                place_deps: None,
                layout_signal_handles: composer.layout_signal_handles.clone(),
                removed_slot_keys: composer.removed_slot_keys.clone(),
                pending_labels: composer.pending_labels.clone(),
                root: composer.arena.root,
                nodes_len: composer.arena.nodes.len(),
                policies_len: composer.arena.policies.len(),
                index_structure_epoch: composer.index_structure_epoch,
                index_dirty_epoch: composer.index_dirty_epoch,
                // The allocation journal restores these in production; the capture below is the
                // rollback oracle that proves the journal reproduced it.
                free_nodes: if geometry_oracle {
                    composer.arena.free.clone()
                } else {
                    Vec::new()
                },
                free_policies: if geometry_oracle {
                    composer.arena.free_policies.clone()
                } else {
                    Vec::new()
                },
                node_state,
                geometry_oracle,
                scroll_limits,
            }),
            committed: false,
            geometry_journal,
            #[cfg(feature = "bench-internals")]
            bench_split: (Duration::ZERO, Duration::ZERO),
            #[cfg(feature = "bench-internals")]
            bench_sizes: (0, 0, 0, 0),
        };
        #[cfg(feature = "bench-internals")]
        {
            transaction.bench_split = (nodes_elapsed, maps_start.elapsed());
            transaction.bench_sizes = snapshot_sizes;
        }
        transaction
    }

    #[cfg(feature = "bench-internals")]
    pub(super) fn bench_transaction_split(&self) -> (Duration, Duration) {
        self.bench_split
    }

    #[cfg(feature = "bench-internals")]
    pub(super) fn bench_transaction_sizes(&self) -> (usize, usize, usize, usize) {
        self.bench_sizes
    }

    /// Test-only entry point: production reaches `rollback` through the transaction guards.
    #[cfg(test)]
    pub(super) unsafe fn rollback_for_test(&mut self) {
        unsafe { self.rollback() };
    }

    /// Hand the reuse index to the snapshot before this pass rebuilds it.
    ///
    /// A pass that keeps the index calls nothing: the map stays with the composer, which is also why
    /// the snapshot starts empty instead of taking the map on every frame.
    pub(super) fn capture_reuse_index(&mut self, index: crate::layout::node::NodeIndex) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.prev_node_by_key = Some(index);
        }
    }

    /// Captures the reverse layout table before this pass rebuilds it. Called immediately before
    /// the one write that replaces the table (or its wholesale clear), so a pass whose dependency
    /// graph does not move keeps the snapshot empty and rollback leaves the table alone.
    pub(super) fn capture_layout_deps(&mut self, deps: &HashMap<StateId, HashSet<u64>>) {
        if let Some(snapshot) = &mut self.snapshot {
            if snapshot.layout_deps.is_none() {
                snapshot.layout_deps = Some(deps.clone());
            }
        }
    }

    pub(super) fn capture_place_deps(&mut self, deps: &HashMap<StateId, HashSet<u64>>) {
        if let Some(snapshot) = &mut self.snapshot {
            if snapshot.place_deps.is_none() {
                snapshot.place_deps = Some(deps.clone());
            }
        }
    }

    pub(super) fn commit(&mut self) {
        self.committed = true;
        self.snapshot = None;
        let composer = unsafe { &mut *self.composer };
        let entries = super::geometry_journal::end_geometry_journal(
            self.geometry_journal,
            composer.composer_id,
            composer.arena.arena_id,
            false,
        );
        // Clear pre-image logs before invoking any user `on_remove` callback so a panic during
        // teardown cannot leave stale undo records for the next pass to replay.
        composer.layout_slot_reads_undo.clear();
        composer.place_slot_reads_undo.clear();
        composer.subcomposition_removed.clear();
        // Nodes a replacement detached were kept intact for a possible rollback; the pass
        // committed, so this is where they actually go away. Keep freeing every entry even if an
        // earlier `on_remove` panics, then rethrow the first panic.
        let mut first_panic = None;
        for idx in entries.deferred_frees {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                composer.arena.free_node(idx);
            }));
            if let Err(payload) = result && first_panic.is_none() {
                first_panic = Some(payload);
            }
        }
        if let Some(payload) = first_panic {
            std::panic::resume_unwind(payload);
        }
    }

    unsafe fn rollback(&mut self) {
        let Some(snapshot) = self.snapshot.take() else {
            return;
        };
        let composer = unsafe { &mut *self.composer };
        let journal_entries =
            super::geometry_journal::end_geometry_journal(
                self.geometry_journal,
                composer.composer_id,
                composer.arena.arena_id,
                true,
            );
        for (owner, inner) in composer.subcomposition_removed.drain(..).rev() {
            composer.subcomposition_cache.insert(owner, inner);
        }
        for (owner, entry) in composer.subcompositions.drain(..) {
            composer
                .subcomposition_cache
                .insert(owner, Box::new(entry.into_composer()));
        }

        composer.pending_states.restore_pending(&snapshot.pending);
        composer.layout_dirty_keys = snapshot.layout_dirty_keys;
        composer.place_dirty_keys = snapshot.place_dirty_keys;
        if let Some(index) = snapshot.prev_node_by_key {
            composer.prev_node_by_key = index;
        }
        match snapshot.layout_slot_reads {
            Some(reads) => {
                composer.layout_slot_reads = reads;
            }
            None => {
                // Replay in reverse so the earliest pre-image of a key is applied last and wins.
                let undo = std::mem::take(&mut composer.layout_slot_reads_undo);
                for (slot_key, previous) in undo.into_iter().rev() {
                    match previous {
                        Some(reads) => {
                            composer.layout_slot_reads.insert(slot_key, reads);
                        }
                        None => {
                            composer.layout_slot_reads.remove(&slot_key);
                        }
                    }
                }
            }
        }
        composer.layout_slot_reads_undo.clear();
        let place_undo = std::mem::take(&mut composer.place_slot_reads_undo);
        for (slot_key, previous) in place_undo.into_iter().rev() {
            match previous {
                Some(reads) => {
                    composer.place_slot_reads.insert(slot_key, reads);
                }
                None => {
                    composer.place_slot_reads.remove(&slot_key);
                }
            }
        }
        composer.layout_signal_handles = snapshot.layout_signal_handles;
        composer.removed_slot_keys = snapshot.removed_slot_keys;
        // A failed pass has no committed geometry (§5 "do not present a partial tree"). The frame
        // boundary skips the picture; this flag keeps the next frame from early-returning on the
        // half-applied pass and forces it to measure again.
        composer.layout_valid = false;
        composer.pending_labels = snapshot.pending_labels;
        if let Some(layout_deps) = snapshot.layout_deps {
            composer.layout_deps = layout_deps;
        }
        if let Some(place_deps) = snapshot.place_deps {
            composer.place_deps = place_deps;
        }
        composer.arena.root = snapshot.root;
        composer.arena.nodes.truncate(snapshot.nodes_len);
        composer.arena.policies.truncate(snapshot.policies_len);
        composer.arena.truncate_tracking(snapshot.nodes_len);
        composer.arena.layout_dirty_full = false;
        composer.index_structure_epoch = snapshot.index_structure_epoch;
        composer.index_dirty_epoch = snapshot.index_dirty_epoch;
        // Re-link every parent the pass re-parented. The replaced node was deferred, not freed, so
        // its index and content are still valid here.
        for links in journal_entries.links.into_iter().rev() {
            debug_assert!(
                links.children.iter().all(|&c| c < snapshot.nodes_len),
                "a child-link pre-image must only name nodes that existed before the pass"
            );
            if let Some(node) = composer.arena.nodes.get_mut(links.parent) {
                node.children = links.children;
                node.subcomposed_child = links.subcomposed_child;
                node.subcomposed = links.subcomposed;
            }
        }
        // Undo the allocator from the journal: each freed slot is taken back off the list, each
        // slot the pass allocated is put back on. Reversing the write order is what makes an index
        // allocated and freed again within one pass end in its original position.
        for op in journal_entries.allocations.into_iter().rev() {
            match op {
                super::geometry_journal::AllocationOp::NodeFreed(idx) => {
                    let popped = composer.arena.free.pop();
                    debug_assert_eq!(popped, Some(idx), "the journal must undo the free list in order");
                }
                super::geometry_journal::AllocationOp::NodeAllocated(idx) => {
                    composer.arena.free.push(idx);
                }
                super::geometry_journal::AllocationOp::PolicyFreed(idx) => {
                    let popped = composer.arena.free_policies.pop();
                    debug_assert_eq!(popped, Some(idx), "the journal must undo the policy free list in order");
                }
                super::geometry_journal::AllocationOp::PolicyAllocated(idx) => {
                    composer.arena.free_policies.push(idx);
                }
            }
        }
        if snapshot.geometry_oracle {
            debug_assert_eq!(
                composer.arena.free, snapshot.free_nodes,
                "the allocation journal must reproduce the node free list"
            );
            debug_assert_eq!(
                composer.arena.free_policies, snapshot.free_policies,
                "the allocation journal must reproduce the policy free list"
            );
            composer.arena.free = snapshot.free_nodes;
            composer.arena.free_policies = snapshot.free_policies;
        }

        if snapshot.geometry_oracle {
            // Test oracle: compare every journal entry with the pass-start capture, then restore
            // from that capture. A journal entry that differs means a writer changed geometry
            // before recording its pre-image.
            #[cfg(debug_assertions)]
            {
                let same = |pre: &LayoutNodeTransactionState, original: &LayoutNodeTransactionState| {
                    pre.measured_size == original.measured_size
                        && pre.position == original.position
                        && pre.focused == original.focused
                        && pre.scroll_viewport_height == original.scroll_viewport_height
                        && pre.scroll_viewport_width == original.scroll_viewport_width
                        && pre.scroll_content_height == original.scroll_content_height
                        && pre.scroll_content_width == original.scroll_content_width
                        && pre.scroll_reverse == original.scroll_reverse
                        && pre.subcomposed == original.subcomposed
                };
                for pre in &journal_entries.geometry {
                    if let Some(original) = snapshot.node_state.get(pre.idx) {
                        debug_assert!(same(pre, original), "geometry journal pre-image out of date");
                    }
                }
                for pre in &journal_entries.scroll_limits {
                    if let Some((_, value)) = snapshot
                        .scroll_limits
                        .iter()
                        .find(|(state, _)| state.state_id() == pre.state_id())
                    {
                        debug_assert_eq!(
                            pre.previous(),
                            *value,
                            "scroll-limit journal pre-image out of date"
                        );
                    }
                }
            }
            for state in &snapshot.node_state {
                if let Some(node) = composer.arena.nodes.get_mut(state.idx) {
                    state.restore(node);
                }
            }
        } else {
            // Production rollback: the first-write journal alone restores geometry, with no
            // per-node capture at pass start.
            for pre in journal_entries.geometry.into_iter().rev() {
                if let Some(node) = composer.arena.nodes.get_mut(pre.idx) {
                    pre.restore(node);
                }
            }
        }
        // Every node still in the arena existed before the pass (new nodes were truncated above).
        // Force a complete retry. This is safer than restoring a partially rebuilt paragraph or
        // measurement cache.
        composer.arena.mark_node_dirtied();
        composer.arena.dirty_nodes.clear();
        composer.arena.dirty_bubble_full = true;
        for node in composer.arena.nodes.iter_mut() {
            node.dirty = true;
            node.layout_dirty = false;
            node.place_dirty = false;
            node.cached_constraints = None;
            node.cached_layout_direction = None;
            if let Ok(mut paragraph) = node.cached_paragraph.try_borrow_mut() {
                *paragraph = None;
            }
        }
        if snapshot.geometry_oracle {
            for (state, value) in snapshot.scroll_limits {
                state.as_raw().set_backchannel(value);
            }
        } else {
            // Scroll limits are restored silently: a rollback must not enqueue a reader for the
            // value the failed pass replaced. Production captured only the limits actually written.
            for pre in journal_entries.scroll_limits.into_iter().rev() {
                pre.restore();
            }
        }
    }
}

impl Drop for LayoutTransaction {
    fn drop(&mut self) {
        if !self.committed {
            // Rollback must not panic while an application panic is unwinding.
            unsafe {
                self.rollback();
            }
        }
    }
}

/// Snapshot of the dependency graph committed by the last successful compose.
/// This is intentionally narrower than a SlotTable/arena transaction: it restores
/// only graph state and subscriptions after a late compose panic using a fine-grained undo log.
pub(super) struct ComposeDependencySnapshot {
    /// Pre-images for `compose_slot_reads` entries mutated during `reconcile_compose_deps`.
    pub(super) compose_slot_reads_undo: Vec<(u64, Option<HashSet<StateId>>)>,
    /// Captured lazily only when `changed == true` right before `rebuild_compose_reverse_deps()`.
    pub(super) slot_deps_prev: Option<HashMap<StateId, HashSet<u64>>>,
    /// Handles removed during `cleanup_signal_subscriptions`, restored and re-subscribed on rollback.
    pub(super) signal_handles_removed: Vec<(StateId, Arc<StateSignal>)>,
    pub(super) layout_signal_handles_removed: Vec<(StateId, Arc<StateSignal>)>,
    /// Signal IDs newly inserted into `signal_handles` during this pass.
    pub(super) signal_handles_added: Vec<StateId>,
    /// Keys newly inserted into `layout_dirty_keys` and `removed_slot_keys` during this pass.
    pub(super) layout_dirty_added: Vec<u64>,
    pub(super) place_dirty_added: Vec<u64>,
    pub(super) removed_slot_keys_added: Vec<u64>,
    pub(super) pending: Vec<StateId>,
    /// Exact set of baseline signal IDs subscribed before this compose pass began (no Arc clones).
    pub(super) baseline_signal_ids: crate::runtime::state::StateIdSet,
}

/// Restores dependency maps and live signal subscriptions if compose panics
/// after reconciliation but before its cleanup completes.
pub(super) struct ComposeDependencyTransaction {
    pub(super) composer: *mut Composer,
    pub(super) snapshot: Option<ComposeDependencySnapshot>,
    pub(super) committed: bool,
}

impl ComposeDependencyTransaction {
    pub(super) fn new(composer: &Composer) -> Self {
        #[cfg(any(test, feature = "bench-internals"))]
        let skip = composer.bench_skip_compose_deps_snapshot;
        #[cfg(not(any(test, feature = "bench-internals")))]
        let skip = false;
        let snapshot = if skip {
            None
        } else {
            let mut baseline_signal_ids = crate::runtime::state::StateIdSet::with_capacity_and_hasher(
                composer.signal_handles.len() + composer.layout_signal_handles.len(),
                Default::default(),
            );
            baseline_signal_ids.extend(composer.signal_handles.keys().copied());
            baseline_signal_ids.extend(composer.layout_signal_handles.keys().copied());
            Some(ComposeDependencySnapshot {
                compose_slot_reads_undo: Vec::new(),
                slot_deps_prev: None,
                signal_handles_removed: Vec::new(),
                layout_signal_handles_removed: Vec::new(),
                signal_handles_added: Vec::new(),
                layout_dirty_added: Vec::new(),
                place_dirty_added: Vec::new(),
                removed_slot_keys_added: Vec::new(),
                pending: composer.pending_states.pending_ids(),
                baseline_signal_ids,
            })
        };
        Self {
            composer: composer as *const Composer as *mut Composer,
            snapshot,
            committed: false,
        }
    }

    pub(super) fn commit(&mut self) {
        self.snapshot = None;
        self.committed = true;
    }

    pub(super) fn record_compose_slot_read_prev(
        &mut self,
        slot_key: u64,
        previous: Option<HashSet<StateId>>,
    ) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.compose_slot_reads_undo.push((slot_key, previous));
        }
    }

    pub(super) fn capture_slot_deps(&mut self, slot_deps: &HashMap<StateId, HashSet<u64>>) {
        if let Some(snapshot) = &mut self.snapshot
            && snapshot.slot_deps_prev.is_none()
        {
            snapshot.slot_deps_prev = Some(slot_deps.clone());
        }
    }

    pub(super) fn record_signal_handle_removed(&mut self, id: StateId, signal: Arc<StateSignal>) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.signal_handles_removed.push((id, signal));
        }
    }

    pub(super) fn record_layout_signal_handle_removed(
        &mut self,
        id: StateId,
        signal: Arc<StateSignal>,
    ) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.layout_signal_handles_removed.push((id, signal));
        }
    }

    pub(super) fn record_signal_handle_added(&mut self, id: StateId) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.signal_handles_added.push(id);
        }
    }

    pub(super) fn record_layout_dirty_added(&mut self, slot_key: u64) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.layout_dirty_added.push(slot_key);
        }
    }

    pub(super) fn record_place_dirty_added(&mut self, slot_key: u64) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.place_dirty_added.push(slot_key);
        }
    }

    pub(super) fn record_removed_slot_key_added(&mut self, slot_key: u64) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.removed_slot_keys_added.push(slot_key);
        }
    }

    unsafe fn rollback(&mut self) {
        let Some(snapshot) = self.snapshot.take() else {
            return;
        };
        let composer = unsafe { &mut *self.composer };
        for (slot_key, previous) in snapshot.compose_slot_reads_undo.into_iter().rev() {
            match previous {
                Some(reads) => {
                    composer.compose_slot_reads.insert(slot_key, reads);
                }
                None => {
                    composer.compose_slot_reads.remove(&slot_key);
                }
            }
        }
        if let Some(slot_deps) = snapshot.slot_deps_prev {
            composer.slot_deps = slot_deps;
        }
        for id in snapshot.signal_handles_added {
            composer.signal_handles.remove(&id);
        }
        for (id, signal) in &snapshot.signal_handles_removed {
            composer.signal_handles.insert(*id, signal.clone());
            composer.pending_states.subscribe_signal(signal);
        }
        for (id, signal) in &snapshot.layout_signal_handles_removed {
            composer.layout_signal_handles.insert(*id, signal.clone());
            composer.pending_states.subscribe_signal(signal);
        }
        for key in snapshot.layout_dirty_added {
            composer.layout_dirty_keys.remove(&key);
        }
        for key in snapshot.place_dirty_added {
            composer.place_dirty_keys.remove(&key);
        }
        for key in snapshot.removed_slot_keys_added {
            composer.removed_slot_keys.remove(&key);
        }

        // Remove only subscriptions added during the failed frame; keep baseline subscriptions
        // intact so external notifications arriving concurrently are never dropped.
        composer
            .pending_states
            .retain_signals_where(|id| snapshot.baseline_signal_ids.contains(id));

        // Restore the pre-pass pending batch without calling `drain()`: concurrent writes from
        // other threads to committed signals must survive a failed compose pass.
        composer
            .pending_states
            .drain_matching(|id| !snapshot.baseline_signal_ids.contains(&id));
        composer.pending_states.restore_pending(&snapshot.pending);

        composer.debug_assert_dependency_graphs();
    }
}

impl Drop for ComposeDependencyTransaction {
    fn drop(&mut self) {
        if !self.committed {
            // Rollback must not panic while another application panic unwinds.
            unsafe {
                self.rollback();
            }
        }
    }
}

/// Keeps compose-triggering invalidations queued until the compose transaction
/// reaches its final cleanup. A panic restores only the consumed batch; other
/// Composer mutations remain governed by the existing self-healing path.
///
/// # Invariants (formalized, 2026-08-26)
///
/// 1. **New notifications within a frame only enter the next batch**: `drain_matching` (state.rs:159) atomically consumes the matching IDs
///    under the queue lock; unmatched IDs stay in the queue. `State::set` → `enqueue` within a frame
///    (state.rs:126) appends the new ID under the lock → a new notification always waits in the queue for the next frame and is never
///    consumed in the current frame. Do not modify the pending queue outside the `drain_matching` lock.
///
/// 2. **Panic recovery does not duplicate**: when `Drop` runs without a commit it calls `restore_pending`
///    (state.rs:147), appending **deduplicated** under the lock — new notifications that already arrived within the frame are not added twice.
///
/// 3. **No rollback after commit**: after commit `ids` is emptied and `committed=true`, so `Drop` does
///    nothing — a consumed batch is treated as committed.
///
/// 4. **Layout pending is not consumed by compose by mistake**: `drain_matching` takes only the IDs present in `slot_deps`
///    (composeIds); layout-only IDs stay in the queue and are consumed atomically by `layout()`
///    via `drain_non_compose_collect_layout` (state.rs:175).
pub(super) struct PendingBatchGuard {
    pub(super) queue: Arc<ComposerSubscription>,
    pub(super) ids: Vec<StateId>,
    pub(super) committed: bool,
}

impl PendingBatchGuard {
    pub(super) fn new(queue: Arc<ComposerSubscription>, ids: Vec<StateId>) -> Self {
        Self {
            queue,
            ids,
            committed: false,
        }
    }

    pub(super) fn ids(&self) -> &[StateId] {
        &self.ids
    }

    pub(super) fn commit(&mut self) {
        self.ids.clear();
        self.committed = true;
    }
}

impl Drop for PendingBatchGuard {
    fn drop(&mut self) {
        if !self.committed {
            self.queue.restore_pending(&self.ids);
        }
    }
}
