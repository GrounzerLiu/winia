use super::transactions::*;
use super::*;
use crate::layout::node::NodeHandle;

/// A label staged by `ComposeCtx::independent_label` in the current pass. It is committed into
/// `Composer::independent_labels` only when the pass succeeds, so a rolled-back pass keeps the
/// previously published set.
#[derive(Clone)]
pub(super) struct PendingLabel {
    pub(super) scope_key: u64,
    pub(super) node_key: u64,
    pub(super) value: String,
    pub(super) read: Arc<dyn Fn() -> String + Send + Sync>,
}

/// A label whose reader owns its inputs, so a change to what it read can re-run that reader alone.
pub(super) struct IndependentLabel {
    pub(super) node_key: u64,
    pub(super) value: String,
    pub(super) read: Arc<dyn Fn() -> String + Send + Sync>,
}

/// How many passes kept the reuse index instead of rebuilding it. Test-only: the skip is otherwise
/// invisible, and a test that claims to exercise it has to be able to see that it did.
#[cfg(test)]
thread_local! {
    pub(crate) static INDEX_SKIPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static INDEX_BUBBLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
// ── Composer ──

/// The composition engine.
///
/// Each window / composition root owns one Composer instance.
/// Responsibilities:
/// - Manages the SlotTable (persistent storage for composition nodes)
/// - Schedules recomposition (state change → mark dirty → batched recomposition next frame)
/// - Holds the global key counter
pub struct Composer {
    pub(crate) slot_table: SlotTable,
    /// Where this window's saveable values come from and go to. Provided to every compose pass, so
    /// `remember_saveable` sees it on every frame rather than only the first.
    pub(crate) saveable: Option<std::sync::Arc<crate::runtime::saveable::SaveableStateRegistry>>,
    pub(crate) current_group_key: u32,
    pub(super) compose_transaction: Option<ComposeRuntimeSnapshot>,
    /// Per-path independent counter (used by `next_group_key`) — the same composition position keeps
    /// a constant counter across frames, so keys do not shift with the Skip/Enter next_key call order
    /// (a global counter would slide when Skip's content does not run → key drift → node reuse misalignment + constant-folding freeze)
    pub(super) path_counters: crate::layout::node::SlotKeyMap<u32>,
    /// Per-path independent counter (for `next_remember_key` — same as above, prevents remember key drift)
    pub(super) remember_path_counters: crate::layout::node::SlotKeyMap<u32>,
    /// Per-path counter for `next_provider_key`: lets a tracked `CompositionLocal` provider tell its
    /// several calls INSIDE one group apart. A table of its own is load-bearing — providers are
    /// commonly written in conditional branches (`alert_dialog.rs`'s `if let`), and sharing
    /// `remember`'s counters would make a branch flipping shift the ordinal of every `remember`
    /// after it, so those states would change key and lose their value.
    pub(super) provider_path_counters: crate::layout::node::SlotKeyMap<u32>,

    /// Stack of source hashes for composition scopes (passed in by the macro — the basis for function-level keys)
    pub(super) scope_source_stack: Vec<Option<u64>>,
    /// Invocation context restored when a movable placement finishes, including explicit keys and
    /// dependency targets. Neither identities nor readers inside a placement belong to its caller.
    pub(super) movable_saved_scopes: Vec<Option<u64>>,
    pub(super) movable_saved_stmts: Vec<(u32, u32)>,
    pub(super) movable_saved_keys: Vec<(u64, usize)>,
    pub(super) movable_saved_groups: Vec<u64>,
    pub(super) movable_saved_active: u64,
    pub(super) movable_saved_skip_depth: usize,
    pub(super) movable_saved_group_key: u32,
    pub(super) movable_saved_path_counters: crate::layout::node::SlotKeyMap<u32>,
    pub(super) movable_saved_remember_counters: crate::layout::node::SlotKeyMap<u32>,
    pub(super) movable_saved_provider_counters: crate::layout::node::SlotKeyMap<u32>,
    pub(super) movable_saved_params: Vec<Box<dyn ParamValue>>,
    pub(super) movable_saved_pending_next: usize,
    /// Stack of explicit `ctx.key()` keys and their `child_counters` entry depth (highest priority)
    pub(super) key_override_stack: Vec<(u64, usize)>,
    pub(super) pending_recomposition: VecDeque<u64>,
    pub(super) needs_recomposition: bool,
    pub(crate) arena: crate::layout::node::NodeArena,
    pub(super) node_stack: Vec<usize>,
    /// Records each start_restartable_group's skip state (used by end_restartable_group to decide)
    pub(super) group_skip_stack: Vec<bool>,
    /// Top-level overlays (Popup/Dialog/DropdownMenu — registered during composition, taken away after compose;
    /// their content is an independent composition unit — materialized/laid out/rendered by its own Composer, not part of the main tree's layout)
    pub(crate) overlays: Vec<crate::overlay::OverlayDesc>,
    /// Post-commit lifecycle phases. Compose runs all forgotten observers, then all remembered
    /// observers, then SideEffects; keeping three queues preserves that ordering across siblings.
    pub(super) post_cleanup: Vec<Box<dyn FnOnce() + Send>>,
    pub(super) post_setup: Vec<Box<dyn FnOnce() + Send>>,
    /// Compose's `SideEffect`: publishing outside composition, with no cleanup and no rollback.
    pub(super) post_compose: Vec<Box<dyn FnOnce() + Send>>,
    /// Each overlay's active state during this frame's composition (recorded whenever Popup/Dialog build actually runs —
    /// a Skipped frame records nothing → sync keeps last frame's; an explicit close with visible=false → records false →
    /// sync removes it). Distinguishes "registrar Skipped" (keep) from "explicitly closed" (remove) —
    /// the slot layer cannot tell them apart, so this explicit composition-time record is required.
    pub(crate) overlay_active: HashMap<u64, bool>,
    /// state_id -> slot_keys dependency map
    pub(super) slot_deps: HashMap<StateId, HashSet<u64>>,
    /// The full per-slot read set during compose; replaced on Enter, kept on Skip.
    ///
    /// `SlotKeyMap` for the same reason as `entered_compose_keys` beside it: keyed by `slot_key`, and
    /// the convergence pass looks a key up here up to three times per ENTERING group — 800 groups in a
    /// list loop is 2400 lookups a frame, and they were paying the std hasher on keys the composer had
    /// already mixed. Measured on the row loop (800 rows, the container re-running, every row
    /// skipping): 889 → 840 µs, best of four interleaved runs each way, with the unchanged idle arm as
    /// the control — the cost is proportional to the ENTERED set, which is what the idle frame does not
    /// have (`docs/benchmarks.md`).
    pub(super) compose_slot_reads: crate::layout::node::SlotKeyMap<HashSet<StateId>>,
    /// Signal handles for compose dependencies, used to remove stale Composer subscriptions.
    pub(super) signal_handles: HashMap<StateId, Arc<StateSignal>>,
    /// Signal handles for layout dependencies; compose and layout share one queue but converge independently.
    pub(super) layout_signal_handles: HashMap<StateId, Arc<StateSignal>>,
    /// Compose slots that actually executed within the frame; used to converge the read set by Enter/Skip semantics.
    ///
    /// `SlotKeySet` rather than a plain `HashSet`: this is keyed by `slot_key` and takes one insert per
    /// ENTERING group — 4000 of them on a cold frame, with the std hasher on keys the composer had
    /// already mixed (`docs/benchmarks.md`).
    pub(super) entered_compose_keys: crate::layout::node::SlotKeySet,
    /// Per-slot read sets during layout; replaced when measurement hits, kept on constant folding.
    /// Uses `SlotKeyMap` for the same reason as `compose_slot_reads` (see above).
    pub(super) layout_slot_reads: crate::layout::node::SlotKeyMap<HashSet<StateId>>,
    /// Reverse table of layout dependencies (state_id → slot_key; rebuilt from layout_slot_reads)
    pub(super) layout_deps: HashMap<StateId, HashSet<u64>>,
    /// Reverse table of placement-only dependencies (state_id → slot_key; rebuilt from place_slot_reads)
    pub(super) place_deps: HashMap<StateId, HashSet<u64>>,
    /// Pre-images of `layout_slot_reads` entries this frame overwrote. Replayed in reverse on a
    /// panic instead of deep-cloning the whole map when layout starts.
    pub(super) layout_slot_reads_undo: Vec<(u64, Option<HashSet<StateId>>)>,
    /// Forward read graph for reads made only while a policy placed its children. Kept beside the
    /// merged layout graph so a future pass can invalidate placement without re-measuring.
    pub(super) place_slot_reads: crate::layout::node::SlotKeyMap<HashSet<StateId>>,
    /// Pre-images of `place_slot_reads` entries this frame overwrote, replayed on rollback.
    pub(super) place_slot_reads_undo: Vec<(u64, Option<HashSet<StateId>>)>,
    /// Layout invalidation keys collected by this frame's pending consumption (cleared once `layout()` applies them).
    /// The coordinator (shared_transition's flight writer) seeds the flight endpoints'
    /// slot_keys here every frame: `layout()` clears layout_dirty across the whole tree first, then re-marks ancestors by this set;
    /// without seeding, a folded parent would never be descended into (per-frame re-measurement could never happen).
    pub(crate) layout_dirty_keys: crate::layout::node::SlotKeySet,
    /// Slots whose invalidation came only from reads made during placement. Classification only for
    /// now: the layout pass folds them into `layout_dirty_keys` and they take the ordinary path.
    pub(super) place_dirty_keys: crate::layout::node::SlotKeySet,
    /// Whether the last layout pass still describes the tree: composition and any layout
    /// invalidation clear it, and `layout()` returns early while it holds. A frame that only
    /// repaints (the caret blink, a hover colour) must not pay the measure walk.
    pub(super) layout_valid: bool,
    /// The constraints the last layout pass ran with: a resize invalidates the early return.
    pub(super) last_layout_constraints: Option<Constraints>,
    /// The window origin the last pass reported to position callbacks (an overlay move re-fires them).
    pub(super) last_layout_origin: Option<(f32, f32)>,
    #[cfg(feature = "bench-internals")]
    last_layout_profile: crate::layout::node::LayoutPhaseProfile,
    #[cfg(feature = "bench-internals")]
    bench_relocation_clone_children: bool,
    /// Selects the deep-clone snapshot. Kept for the design document's rollback oracle in tests
    /// and for the same-build benchmark while the other snapshot categories stay unconverted.
    #[cfg(any(test, feature = "bench-internals"))]
    pub(super) bench_layout_snapshot_clone: bool,
    /// Benchmark arm: deep-clone the reverse layout table up front instead of capturing it only
    /// when this pass rebuilds it.
    #[cfg(any(test, feature = "bench-internals"))]
    pub(super) bench_clone_layout_deps: bool,
    /// Benchmark arm: skip the compose dependency snapshot, to price its clones in one binary.
    #[cfg(any(test, feature = "bench-internals"))]
    pub(super) bench_skip_compose_deps_snapshot: bool,
    /// Time the last compose pass spent building the dependency snapshot.
    #[cfg(feature = "bench-internals")]
    bench_compose_snapshot: std::time::Duration,
    /// Oracle arm: keep the pass-start geometry capture and let rollback compare journal entries
    /// with it and restore from it. Off by default: production rollback restores geometry from the
    /// first-write journal alone, without the per-node capture. Bench builds toggle it for a
    /// same-binary comparison of the capture cost.
    #[cfg(any(test, feature = "bench-internals"))]
    pub(super) geometry_snapshot_oracle: bool,
    /// Forces the per-frame subscription prune for a same-build benchmark comparison.
    #[cfg(any(test, feature = "bench-internals"))]
    pub(super) bench_cleanup_every_frame: bool,
    /// Runs the dirty-key walk against a std-hashed set for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    pub(super) bench_dirty_std_hasher: bool,
    /// Rebuilds the reuse index on every pass, for the same-build comparison against the skip.
    #[cfg(feature = "bench-internals")]
    pub(super) bench_force_index_rebuild: bool,
    /// Set by the shared-element writers when a flight attaches its layout override for the
    /// FIRST time (the node had none). The override can only be attached after layout —
    /// resolving a flight needs the target's measured rect — so the pass that just ran told
    /// the entering end's parent the target's NATURAL size; without this the frame renders
    /// with the parent stale and the rows below the hero dip and snap back. The app loop
    /// consumes it once per frame and re-lays-out, so at most one extra pass per composer per
    /// frame happens, and only on frames where a flight starts.
    pub(crate) layout_override_fresh: bool,
    /// slot_keys confirmed removed this frame (collected at the end of compose when unreused nodes are reclaimed — for cleaning dead keys out of layout_deps)
    pub(super) removed_slot_keys: HashSet<u64>,
    /// This Composer instance's queue of pending state notifications
    pub(super) pending_states: Arc<crate::runtime::state::ComposerSubscription>,
    /// Labels staged by this pass, published into `independent_labels` at the end of it.
    pub(super) pending_labels: Vec<PendingLabel>,
    /// Restartable labels keyed by the composition scope that owns their read.
    pub(super) independent_labels: crate::layout::node::SlotKeyMap<IndependentLabel>,
    /// Parameters staged by `ComposeCtx::changed` (written into the new slot's params at start_slot)
    ///
    /// Doubles as a RECYCLING buffer: `commit_pending_params` swaps it with the slot's previous vector,
    /// so the boxes (and the `Vec`'s capacity) come back here to be overwritten next frame instead of
    /// being dropped and re-allocated. Only the first `pending_next` entries are this frame's.
    pub(super) pending_params: Vec<Box<dyn ParamValue>>,
    /// Write cursor into `pending_params` — the position the next `changed` writes, and the count of
    /// declarations made for the group being built. A cursor rather than `pending_params.len()`, because
    /// that vector now arrives carrying the previous frame's (longer or shorter) parameter list.
    pub(super) pending_next: usize,
    /// Reuse candidates captured from the last tree. Validate before accessing an arena slot.
    pub(crate) prev_node_by_key: crate::layout::node::NodeIndex,
    /// Structure epoch at the moment `prev_node_by_key` was last rebuilt. Equality means the walk
    /// would reproduce the same map, so the pass keeps the one it holds.
    pub(super) index_structure_epoch: u64,
    /// Dirty epoch at the moment the last bubble ran. Equality means no node became dirty since, so
    /// the parent chain is already refreshed.
    pub(super) index_dirty_epoch: u64,
    /// Node indices already reused this frame (skipped when freeing — avoids recursing into this frame's tree and forming a cycle)
    pub(crate) reused_nodes: crate::layout::node::NodeMarks,
    /// Subcompositions parked during the current layout pass, waiting for adoption
    /// (`layout::subcompose`). Cleared at the start of every `layout()`; emptied by the adoption pass.
    pub(crate) subcompositions: Vec<(NodeHandle, crate::layout::subcompose::Subcomposition)>,
    /// Slot tables belong to this host and to a specific allocation, never a bare index.
    pub(crate) subcomposition_cache: HashMap<NodeHandle, Box<Composer>>,
    /// Cached inner composers temporarily removed during the active layout pass; restored on
    /// panic rollback and discarded only when the layout transaction commits.
    pub(crate) subcomposition_removed: Vec<(NodeHandle, Box<Composer>)>,
    /// How many skipped subtrees the last `materialize` claimed in place, instead of re-encoding them
    /// into descriptors (`SlotTable::try_claim_skipped_subtree`). Test-visible so the tests can tell
    /// "the fast path ran" from "it bailed" — the two are deliberately indistinguishable in the tree.
    /// The newest request epoch a successful compose pass covered. A request that lands while the
    /// pass runs is strictly newer and stays outstanding for the next pass.
    pub(crate) acknowledged_request_epoch: u64,
    #[cfg(test)]
    pub(crate) skip_claims: usize,
    /// Subtrees whose in-place claim was rejected this frame (see `skip_claims`).
    #[cfg(test)]
    pub(crate) skip_claim_bails: usize,
    /// Slots the last compose found still in the tree but not composed (and not inside a skipped
    /// subtree) — the slots `collect_live_keys` exists to exclude. Test-visible because the number
    /// only exists at that moment: materialize consumes the frame's markers (`desc`, `skip_modifier`),
    /// so counting the same tree after a frame reports slots that were live all along.
    #[cfg(test)]
    pub(crate) live_residue: usize,
    /// The current selection registrar (injected when SelectionContainer composes, for event handling to access)
    pub(crate) selection_registrar: Option<crate::text::selection::SelectionRegistrar>,
    /// The registrars THIS composer saw in its last walk. It is what makes both sweeps scoped:
    /// a lookup that went through a thread-wide list cleared the selection of every other window on
    /// the thread (measured: a press in window B turned window A's selection from Some to None, and
    /// a second window merely laying out took A's table from 11 runs to 0).
    pub(crate) known_registrars: Vec<crate::text::selection::SelectionRegistrar>,
    /// Window lifecycle flags are scoped to this Composer, not the thread.
    pub(crate) lifecycle: crate::runtime::window_declarations::LifecycleState,
    /// The window this Composer composes for, when the host has one. `LocalLifecycle` reads it; a bare
    /// `Composer` (tests, subcompositions) has none, and effects that need a lifecycle do nothing.
    pub(crate) lifecycle_owner: Option<crate::runtime::lifecycle::LifecycleOwner>,
    /// The winit window this composer belongs to; 0 when unwired (a test, an overlay composer).
    /// `ComposeCtx::frame_clock` hands out this window's clock.
    pub(crate) window_id: u64,
    /// Declaration-side window identity: 0 when this composer was not created by a `Window`.
    pub(crate) created_id: u64,
    /// Android activity handle for UI code; set when a window is created on Android.
    #[cfg(target_os = "android")]
    pub(crate) android_app: Option<winit::platform::android::activity::AndroidApp>,
    /// Insets controller owned by the window this composer belongs to.
    pub(crate) window_insets: crate::window::insets::WindowInsetsController,
    /// The back handler table shared by this window's composers (the main tree and every overlay).
    pub(crate) back: crate::back::BackDispatcher,
    /// Adaptive window size context owned by this Composer.
    pub(crate) adaptive: crate::layout::adaptive::AdaptiveContext,
    /// State IDs used by this Composer's animation registrations.
    pub(crate) animation_state_ids: HashSet<StateId>,

    #[cfg(test)]
    pub(crate) compose_clean_count: usize,
    #[cfg(test)]
    pub(crate) compose_dirty_count: usize,
    /// Test-only: how many RESTARTABLE GROUPS actually re-entered this pass (dirty OR parameter
    /// change). Unlike `compose_dirty_count`, this counts a parameter-driven Enter of a Clean slot -
    /// the probe a "no recomposition" test needs.
    #[cfg(test)]
    pub(crate) compose_entered_count: usize,
    /// Total recomposition count (vsync research — observing multiple composes within one render)
    pub(crate) compose_count: u64,
    /// Shared-element flights (Phase 2): active flights by id (Tier-0
    /// coordinator lives in components::shared_transition as `impl Composer`).
    pub(crate) shared_flights: HashMap<FlightId, ActiveFlight>,
    pub(crate) next_flight_id: u64,
    /// Last frame's (scope, key) → slot map for switch detection.
    pub(crate) prev_shared_endpoints: HashMap<(u64, String), u64>,
    /// Detached retained source roots (absolute coords, rendered after main tree).
    pub(crate) transition_layer: Vec<usize>,
    /// Per-frame render order for the transition layer: detached sources plus
    /// every elevated (in-tree) flight endpoint, z-sorted back-to-front.
    /// Rebuilt by `rebuild_layer_order` after each flight poll — render and
    /// hit testing both read it, so paint order and hit order can never drift.
    pub(crate) layer_order: Vec<usize>,
    /// In-tree endpoints that fly in this composer's layer (elevated visuals),
    /// recorded by the visual writers themselves. Rebuilt every poll: the
    /// writers are the only place that knows both the arena index and whether
    /// that end is elevated, and a Tier1 peer's flight lives in the MAIN
    /// composer's map, so the peer could not discover it by scanning its own.
    pub(crate) elevated_roots: Vec<usize>,
    /// Non-shared subtrees elevated for the duration of a flight (Compose
    /// `renderInSharedTransitionScopeOverlay`). Recomputed each poll by
    /// `refresh_scope_overlay_roots`; also drives their `LayoutNode` flag so
    /// the tree walk skips them and the layer re-draws them untransformed.
    pub(crate) scope_overlay_roots: Vec<usize>,
    /// True while any node carries a paint disposition other than `InTree` (a placeholder, or chrome in
    /// the layer). `refresh_paint_dispositions` can then skip its whole-arena walk on the frames where
    /// nothing is shared and the previous frame left nothing to clear — and it MUST run once more after
    /// the last non-`InTree` assignment, which is what this flag guarantees.
    pub(crate) paint_dirty: bool,
    /// Last-frame absolute bounds per live marked endpoint (Phase 3
    /// same-screen size-morph detection). Keyed by endpoint identity
    /// (scope, key) — never by slot: slots are positional identities a new
    /// key can reuse, which would seed a spurious morph from stale rects.
    pub(crate) shared_last_bounds: HashMap<(u64, String), SharedBounds>,
    /// Stable per-Composer identity for cross-composer flight matching
    /// (Phase 4 Tier1: main tree ↔ overlays share (scope, key) but never slots).
    pub(crate) composer_id: u64,
    /// Retired-detached sources awaiting cross-composer counterparts (Phase 4
    /// Tier1). Drained by cross-poll same frame — freed when unmatched.
    pub(crate) pending_cross: Vec<PendingSource>,
    /// Fresh (scope, key) → slot appearances THIS frame (Phase 4 Tier1 cross
    /// matching reads these). Overwritten every retain — peer prev maps absorb
    /// appearances before cross-poll runs, so this is the only freshness source.
    pub(crate) fresh_shared: Vec<((u64, String), u64)>,
    /// This composer's canvas-frame origin in window-logical units (Phase 4):
    /// main tree renders untranslated (0,0); overlays render translated by
    /// their screen_pos. Flight bounds are canonicalized to window coords.
    pub(crate) screen_origin: (f32, f32),
}

/// Run cleanup callbacks, then rethrow the first panic.
///
/// One panicking cleanup must not strand the rest: they were already taken out of their queues, so a
/// plain `for` loop would drop them unrun. Compose surfaces an apply-phase exception too; this just
/// gives every other cleanup its turn first.
fn run_cleanups(cleanups: Vec<Box<dyn FnOnce() + Send>>) {
    let mut first_panic = None;
    for cleanup in cleanups {
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(cleanup))
            && first_panic.is_none()
        {
            first_panic = Some(payload);
        }
    }
    if let Some(payload) = first_panic {
        std::panic::resume_unwind(payload);
    }
}

impl Composer {
    pub(crate) fn take_layout_override_fresh(&mut self) -> bool {
        std::mem::take(&mut self.layout_override_fresh)
    }

    pub fn new() -> Self {
        let pending_states = crate::runtime::state::ComposerSubscription::new();
        Self {
            saveable: None,
            slot_table: SlotTable::new(),
            current_group_key: 0,
            compose_transaction: None,
            layout_override_fresh: false,
            path_counters: crate::layout::node::SlotKeyMap::default(),
            remember_path_counters: crate::layout::node::SlotKeyMap::default(),
            provider_path_counters: crate::layout::node::SlotKeyMap::default(),
            scope_source_stack: Vec::new(),
            key_override_stack: Vec::new(),
            movable_saved_scopes: Vec::new(),
            movable_saved_stmts: Vec::new(),
            movable_saved_keys: Vec::new(),
            movable_saved_groups: Vec::new(),
            movable_saved_active: 0,
            movable_saved_skip_depth: 0,
            movable_saved_group_key: 0,
            movable_saved_path_counters: crate::layout::node::SlotKeyMap::default(),
            movable_saved_remember_counters: crate::layout::node::SlotKeyMap::default(),
            movable_saved_provider_counters: crate::layout::node::SlotKeyMap::default(),
            movable_saved_params: Vec::new(),
            movable_saved_pending_next: 0,
            pending_recomposition: VecDeque::new(),
            pending_labels: Vec::new(),
            independent_labels: crate::layout::node::SlotKeyMap::default(),
            needs_recomposition: true,
            arena: crate::layout::node::NodeArena::new(),
            node_stack: Vec::new(),
            group_skip_stack: Vec::new(),
            overlays: Vec::new(),
            post_cleanup: Vec::new(),
            post_setup: Vec::new(),
            post_compose: Vec::new(),
            overlay_active: HashMap::new(),
            slot_deps: HashMap::new(),
            compose_slot_reads: crate::layout::node::SlotKeyMap::default(),
            signal_handles: HashMap::new(),
            layout_signal_handles: HashMap::new(),
            entered_compose_keys: crate::layout::node::SlotKeySet::default(),
            layout_slot_reads: crate::layout::node::SlotKeyMap::default(),
            layout_slot_reads_undo: Vec::new(),
            place_slot_reads: crate::layout::node::SlotKeyMap::default(),
            place_slot_reads_undo: Vec::new(),
            layout_deps: HashMap::new(),
            place_deps: HashMap::new(),
            layout_dirty_keys: crate::layout::node::SlotKeySet::default(),
            place_dirty_keys: crate::layout::node::SlotKeySet::default(),
            layout_valid: false,
            last_layout_constraints: None,
            last_layout_origin: None,
            #[cfg(feature = "bench-internals")]
            last_layout_profile: crate::layout::node::LayoutPhaseProfile::default(),
            #[cfg(feature = "bench-internals")]
            bench_relocation_clone_children: false,
            #[cfg(any(test, feature = "bench-internals"))]
            bench_layout_snapshot_clone: false,
            #[cfg(any(test, feature = "bench-internals"))]
            bench_clone_layout_deps: false,
            #[cfg(any(test, feature = "bench-internals"))]
            bench_skip_compose_deps_snapshot: false,
            #[cfg(feature = "bench-internals")]
            bench_compose_snapshot: std::time::Duration::ZERO,
            #[cfg(any(test, feature = "bench-internals"))]
            geometry_snapshot_oracle: false,
            #[cfg(any(test, feature = "bench-internals"))]
            bench_cleanup_every_frame: false,
            #[cfg(feature = "bench-internals")]
            bench_dirty_std_hasher: false,
            #[cfg(feature = "bench-internals")]
            bench_force_index_rebuild: false,
            removed_slot_keys: HashSet::new(),
            pending_states,
            pending_params: Vec::new(),
            pending_next: 0,
            prev_node_by_key: crate::layout::node::SlotKeyMap::default(),
            index_structure_epoch: 0,
            index_dirty_epoch: 0,
            reused_nodes: crate::layout::node::NodeMarks::default(),
            subcompositions: Vec::new(),
            subcomposition_cache: HashMap::new(),
            subcomposition_removed: Vec::new(),
            acknowledged_request_epoch: 0,
            #[cfg(test)]
            skip_claims: 0,
            #[cfg(test)]
            skip_claim_bails: 0,
            #[cfg(test)]
            live_residue: 0,
            selection_registrar: None,
            known_registrars: Vec::new(),
            lifecycle: crate::runtime::window_declarations::LifecycleState::default(),
            lifecycle_owner: None,
            window_id: 0,
            created_id: 0,
            #[cfg(target_os = "android")]
            android_app: None,
            window_insets: crate::window::insets::WindowInsetsController::new(),
            back: crate::back::BackDispatcher::new(),
            adaptive: crate::layout::adaptive::AdaptiveContext::new(),
            animation_state_ids: HashSet::new(),
            shared_flights: HashMap::new(),
            next_flight_id: 1,
            prev_shared_endpoints: HashMap::new(),
            transition_layer: Vec::new(),
            layer_order: Vec::new(),
            elevated_roots: Vec::new(),
            scope_overlay_roots: Vec::new(),
            paint_dirty: false,
            shared_last_bounds: HashMap::new(),
            composer_id: NEXT_COMPOSER_ID.fetch_add(1, Ordering::Relaxed),
            pending_cross: Vec::new(),
            fresh_shared: Vec::new(),
            screen_origin: (0.0, 0.0),
            #[cfg(test)]
            compose_clean_count: 0,
            #[cfg(test)]
            compose_dirty_count: 0,
            #[cfg(test)]
            compose_entered_count: 0,
            compose_count: 0,
        }
    }

    /// Gets the ID of the node currently being built (top of node_stack)
    pub fn current_node_id(&self) -> Option<u64> {
        self.node_stack.last().map(|&idx| self.arena.nodes[idx].id)
    }

    /// Bind this composer to the window whose frames should drive `ComposeCtx::frame_clock`.
    pub(crate) fn set_window_id(&mut self, window: u64) {
        self.window_id = window;
    }

    /// Bind the declaration-side identity of this window.
    ///
    /// `window_id` is the platform handle (an HWND on Windows, used for frame clocks and focus);
    /// `created_id` is the id the `Window` declaration minted, which is what `WindowId` exposes. They
    /// are two id spaces and conflating them made `ctx.window_id()` miss its own state table.
    pub(crate) fn set_created_id(&mut self, created: u64) {
        self.created_id = created;
    }

    pub fn created_id(&self) -> u64 {
        self.created_id
    }

    pub fn window_id(&self) -> u64 {
        self.window_id
    }

    pub(crate) fn pending_window_close_ids(&self) -> Vec<u64> {
        self.lifecycle.pending_close_ids()
    }

    pub(crate) fn active_window_ids(&self) -> std::collections::HashSet<u64> {
        self.lifecycle.active_ids()
    }

    pub(crate) fn reset_pending_window_remove(&self) {
        self.lifecycle.reset_pending_remove();
    }

    pub(crate) fn set_adaptive_window_size(&self, width: f32, height: f32) {
        self.adaptive.set_size(width, height);
    }

    pub(crate) fn focus_window(&self, window_id: u64) -> crate::modifier::FocusWindowGuard {
        crate::modifier::focus_window(window_id)
    }

    /// Share the window-owned insets controller with this composer.
    pub(crate) fn set_window_insets(
        &mut self,
        insets: crate::window::insets::WindowInsetsController,
    ) {
        self.window_insets = insets;
    }

    /// The window-owned insets controller.
    pub(crate) fn window_insets(&self) -> crate::window::insets::WindowInsetsController {
        self.window_insets.clone()
    }

    /// Share the window-owned back dispatcher with this composer.
    ///
    /// The main tree and every overlay composer of one window must talk to the same table; an
    /// overlay that created its own would make a dialog's handler invisible to the page's window.
    pub(crate) fn set_back_dispatcher(&mut self, dispatcher: crate::back::BackDispatcher) {
        self.back = dispatcher;
    }

    /// The window-owned back dispatcher.
    pub(crate) fn back_dispatcher(&self) -> crate::back::BackDispatcher {
        self.back.clone()
    }

    /// Attach the Android activity handle to this window's composition context.
    #[cfg(target_os = "android")]
    pub(crate) fn set_android_app(
        &mut self,
        android_app: Option<winit::platform::android::activity::AndroidApp>,
    ) {
        self.android_app = android_app;
    }

    pub(crate) fn take_focus_commands(&self) -> Vec<crate::focus::FocusCommand> {
        crate::modifier::take_focus_commands()
    }

    /// Allocates the next group key.
    ///
    /// Based on slot path encoding: structurally stable — Enter/Skip execution order does not affect keys,
    /// so the same composition position gets the same slot across recompositions (otherwise the slot tree is truncated and rebuilt,
    /// and all remembered State is lost and rebuilt).
    /// Whether a stable key base is obtainable (the core decision of the new key system):
    /// - Inside an explicit ctx.key(id, f) scope → stable (the user guarantees uniqueness)
    /// - STMT_STACK holds a macro-injected statement (`#[composable]`/keyed_stmt! expansion) → stable
    ///   (base = fnv(scope_src, statement id, iteration seq) — fixed at compile time)
    /// - Neither → None (the caller's panic is the fallback — fail-fast, no silent degradation)
    /// Namespace compiler-derived and explicit identities by their movable placement.
    pub(super) fn namespace_key_base(&self, base: u64) -> u64 {
        match self.slot_table.movable_composing {
            Some(id) => mix_key(base, mix_key(0x6d6f_7661_626c_6500, id)),
            None => base,
        }
    }

    /// Per-SITE key for a `CompositionLocal` provider — what
    /// [`crate::runtime::composition_local::CompositionLocal::provide`] remembers its last
    /// value under.
    ///
    /// Same scheme as `next_remember_key` (statement id mixed with a per-base ordinal) but under its
    /// OWN counter table: a provider written inside a conditional branch (`alert_dialog.rs` has
    /// several) would otherwise shift the ordinal of every `remember` after it, and those states
    /// would change key and lose their value the first time the branch flipped.
    ///
    /// The namespace mix is not decoration: providers and `remember` share the slot table's
    /// `remembered` map, so a colliding key would fail its downcast, rebuild the handle on every
    /// frame, and read each frame's value as "changed" — an endless `mark_subtree_dirty`.
    pub(crate) fn next_provider_key(&mut self) -> u64 {
        const PROVIDER_NAMESPACE: u64 = 0x7769_6e69_7072_6f76; // "winia prov"
        let base = match self.try_stable_base() {
            Some(b) => b,
            None => {
                // No compiler statement to key off — a bare scene in a test, or a wrapper with no
                // `#[composable]` of its own. NOT a panic: `provides` never required a statement id,
                // and turning that into an abort would break every wrapper that legitimately has
                // none. Fall back to the slot path, the same source `position_key` uses.
                //
                // Be honest about the cost: this key only remembers "what did I provide last frame",
                // so a path that DRIFTS with the structure loses that memory — the new key seeds a
                // fresh backchannel with the CURRENT value, no change is seen, and readers keep what
                // they composed with. That is the stale value this whole API exists to prevent, so
                // the statement-id path above is the one that must hold; this branch only keeps a
                // keyless caller from panicking.
                let path = self.slot_table.current_path().to_vec();
                let mut h: u64 = 0xcbf29ce484222325;
                for &idx in &path {
                    h ^= idx as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                h
            }
        };
        let base = mix_key(base, PROVIDER_NAMESPACE);
        let counter = self.provider_path_counters.entry(base).or_insert(0);
        let c = *counter;
        *counter += 1;
        mix_key(base, c as u64)
    }

    pub(crate) fn try_stable_base(&self) -> Option<u64> {
        if let Some(&(_, entry_depth)) = self.key_override_stack.last() {
            // ctx.key(id) semantics: explicit ids replace positional keys so reordering stays
            // stable, while hashing the full key_override_stack isolates nested scopes that reuse
            // identical inner ids (e.g. row g -> cell i with overlapping integer ranges). Mixing
            // the outer call chain (scope_src+sid, no outer seq) isolates distinct call sites
            // sharing a role (e.g. TextFieldSlotRole::Label), and mixing the relative counter path
            // below the innermost `entry_depth` isolates sibling containers inside that keyed
            // subtree without reintroducing outer-reorder instability.
            let chain = self.chain_hash_no_seq().unwrap_or(0);
            let mut h: u64 = 0xcbf29ce484222325;
            for &(k, _) in &self.key_override_stack {
                h ^= k;
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= self.key_override_stack.len() as u64;
            h = h.wrapping_mul(0x100000001b3);
            h ^= chain;
            h = h.wrapping_mul(0x100000001b3);
            if let Some(rel) = self.slot_table.relative_position(entry_depth) {
                h ^= rel;
                h = h.wrapping_mul(0x100000001b3);
            }
            return Some(self.namespace_key_base(h));
        }
        self.chain_hash()
            .map(|base| self.namespace_key_base(base))
            .or_else(|| {
                // Raw payload closures have no compiler statement on entry. The placement itself is a
                // stable key source; repeated children are distinguished by its local counters.
                self.slot_table
                    .movable_composing
                    .map(|_| self.namespace_key_base(0))
            })
    }

    /// Call-chain hash (without the iteration seq): fnv(scope_src, top-of-STMT_STACK statement id) — a
    /// composition-position identity fixed at compile time. Mixed in by ctx.key(id) — the same id across positions
    /// (list reorders) keeps its base (stable fallback), while different call sites (16 fields) are isolated by scope_src/sid.
    fn chain_hash_no_seq(&self) -> Option<u64> {
        STMT_STACK.with(|s| {
            let s = s.borrow();
            s.last().map(|&(sid, _seq)| {
                let scope_src = self.scope_source_stack.last().and_then(|s| *s).unwrap_or(0);
                let mut h: u64 = 0xcbf29ce484222325;
                h ^= scope_src;
                h = h.wrapping_mul(0x100000001b3);
                h ^= sid as u64;
                h = h.wrapping_mul(0x100000001b3);
                h
            })
        })
    }

    /// Call-chain hash: fnv(scope_src, top-of-STMT_STACK statement id, iteration seq) — the composition position
    /// fixed at compile time (the statement injected by `#[composable]`/keyed_stmt!)
    fn chain_hash(&self) -> Option<u64> {
        STMT_STACK.with(|s| {
            let s = s.borrow();
            s.last().map(|&(sid, seq)| {
                let scope_src = self.scope_source_stack.last().and_then(|s| *s).unwrap_or(0);
                let mut h: u64 = 0xcbf29ce484222325;
                h ^= scope_src;
                h = h.wrapping_mul(0x100000001b3);
                h ^= sid as u64;
                h = h.wrapping_mul(0x100000001b3);
                h ^= (seq as u64).wrapping_mul(0x9E3779B97F4A7C15);
                h
            })
        })
    }

    /// Panic when no stable key source exists (fail-fast — never silently degrades to a path hash)
    pub(crate) fn panic_no_stable_key(&self, api: &str) -> ! {
        panic!(
            "无法获得稳定 key（{}）：调用点不在 `#[composable]`/keyed_stmt! 注入内，\
             也无 ctx.key() 包裹——key 会在结构变化时漂移。修复：①将调用点放入 \
             `#[composable]` 函数内 ②用 ctx.key() 包裹 ③content 闭包参数名与 \
             #[composable(x)] 指定的标识符一致",
            api
        )
    }

    pub fn next_group_key(&mut self) -> u64 {
        // Key base priority: explicit ctx.key() > the `#[composable]` statement id (source position).
        // Statement ids are injected by the macro (numbered at compile time from source structure) — structural changes
        // (inserting/removing sibling nodes before) do not affect the statement id → keys do not drift → remember/reuse stays
        // stable (mirrors the Compose compiler's call-site keys). No stable source → panic (fail-fast).
        let base = match self.try_stable_base() {
            Some(b) => b,
            None if cfg!(test) => {
                // Test path: without a statement-level key, fall back to a path hash (tests control their own structure —
                // drift is the test's own responsibility; forbidden in production code — see the panic below)
                let path = self.slot_table.current_path().to_vec();
                let mut h: u64 = 0xcbf29ce484222325;
                for &idx in &path {
                    h ^= idx as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                h
            }
            None => self.panic_no_stable_key("next_key"),
        };
        // Per-path independent counter: the Nth call on the same key base stays constant across frames (Skip's content
        // not running does not shift it — protection against node reuse misalignment + constant-folding freeze)
        let counter = self.path_counters.entry(base).or_insert(1);
        let c = *counter;
        *counter += 1;
        // key = fnv(base, ordinal) — full 64-bit mixing, no identity entropy lost (the concatenation scheme truncated
        // the identity to 32 bits, a 2^32 collision space — the root cause of the dup-key bug)
        crate::runtime::composer::mix_key(base, c as u64)
    }

    /// Starts a composition scope (a scope node without a LayoutNode — the invalidation unit for rerunning composition code).
    /// Returns the scope key; `State::get()` inside the scope (outside components) registers dependencies on it.
    ///
    /// ⚠ Manual call (no source hash): scope_source_stack pushes None, distinguished from start_scope_keyed's
    /// Some — end_scope pairs strictly and does not disturb the outer macro-injected source.
    /// ⚠ In release, calling from outside the macro triggers the stable-key panic (next_group_key fails fast) —
    /// production code should use the start_scope_keyed injected by `#[composable]`/`app_root!`.
    /// Attach (or clear) the window's lifecycle owner for the next composition.
    pub fn set_lifecycle_owner(
        &mut self,
        owner: Option<crate::runtime::lifecycle::LifecycleOwner>,
    ) {
        self.lifecycle_owner = owner;
    }

    /// The attached lifecycle owner, if this Composer belongs to a host window.
    pub fn lifecycle_owner(&self) -> Option<&crate::runtime::lifecycle::LifecycleOwner> {
        self.lifecycle_owner.as_ref()
    }

    pub fn start_scope(&mut self) -> u64 {
        self.scope_source_stack.push(None);
        let key = self.next_group_key();
        self.slot_table.start_scope(key);
        self.entered_compose_keys.insert(key);
        GROUP_STACK.with(|s| s.borrow_mut().push(key));
        key
    }

    /// Ends the composition scope
    pub fn end_scope(&mut self) {
        self.slot_table.end_scope();
        // Defensive pairing: pop only when non-empty (avoids panics/polluting other scopes when start_scope/end_scope are unpaired)
        GROUP_STACK.with(|s| {
            let mut s = s.borrow_mut();
            if !s.is_empty() {
                s.pop();
            }
        });
        if !self.scope_source_stack.is_empty() {
            self.scope_source_stack.pop();
        }
    }

    /// Materialization: composition tree (Slot desc) → layout tree (arena LayoutNode) — the core of the full separation.
    /// Called at the end of compose (layout only measures). Implementation split out into core/materialize.rs (SRP).
    pub fn materialize(&mut self) {
        if let Some(index) = crate::runtime::materialize::materialize(self) {
            self.prev_node_by_key = index;
        }
    }

    /// Hands this frame's declared parameters to the slot being started, and takes the slot's previous
    /// parameters back as the buffer for the next declarations.
    ///
    /// A no-op when nothing was declared (`pending_next == 0`): the slot keeps its parameters, which is
    /// what stops a replayed stub from clearing them — a Skipped parent's children must not be forced to
    /// Enter just because their params were not re-declared.
    ///
    /// The exchange is the whole point. Before it, `changed` pushed a fresh `Box` per parameter per
    /// frame and `set_current_params` dropped the slot's previous vector — so a 800-row list allocated
    /// 800 boxes a frame (~503 µs of a cold frame's content closure, `docs/benchmarks.md`). Now the
    /// previous vector comes back and the next `changed` overwrites its boxes in place, which in a list
    /// means the same few allocations circulate down the rows.
    fn commit_pending_params(&mut self) {
        if self.pending_next == 0 {
            return;
        }
        // Hand over exactly this frame's declarations; any tail is last frame's leftovers (a group that
        // declared more parameters than this one does now). Dropping them here is what keeps the count
        // honest for a group whose parameter list shrank.
        self.pending_params.truncate(self.pending_next);
        let incoming = std::mem::take(&mut self.pending_params);
        self.pending_params = self.slot_table.replace_current_params(incoming);
        self.pending_next = 0;
    }

    /// Starts a node in the composition tree (called from a component's build method)
    pub fn start_node(
        &mut self,
        key: u64,
        modifier: Modifier,
        policy: Option<Box<dyn MeasurePolicy>>,
        on_remove: Option<Box<dyn FnOnce() + Send>>,
    ) {
        self.current_group_key = key as u32;
        self.entered_compose_keys.insert(key);
        let slot_status = self.slot_table.start_slot(key);
        // Ordinary node: reset to ordinary when a scope slot is reused (same-path type-switch scenario)
        self.slot_table.set_current_scope(false);
        // Writes the parameters staged by `ComposeCtx::changed` (for next-frame comparison) —
        // only when this frame declared changed params; otherwise last frame's params are kept:
        // a replayed stub start_node (empty pending) does not clear child slot params,
        // so children are not forced to Enter after a parent Skip even when their params did not change
        self.commit_pending_params();
        #[cfg(test)]
        {
            match slot_status {
                SlotStatus::Clean => self.compose_clean_count += 1,
                _ => self.compose_dirty_count += 1,
            }
        }

        // Composition output is written into the Slot (consumed by the materialization phase — full separation: arena node building moved out of the composition phase)
        // ⚠ direction must be captured here (inside the composition-time provides scope) — by the
        // materialization phase the theme provider has left scope and is unreadable (root cause of the RTL global-switch failure)
        let direction = modifier
            .get_layout_direction()
            .unwrap_or(crate::layout::direction::current());
        // A Clean slot still has to re-measure when this node's own modifier changed: the modifier is
        // where a container's or leaf's layout inputs live (`max_width`, `size`, `padding`), and a value
        // computed from a state read in an ANCESTOR's scope changes them without dirtying this slot.
        // See `node_modifier_changed`.
        let dirty = slot_status != SlotStatus::Clean || self.node_modifier_changed(key, &modifier);
        self.slot_table.set_current_desc(Some(NodeDesc {
            key,
            modifier,
            policy,
            on_remove,
            dirty, // re-measure flag (slot.dirty already consumed)
            registrar: None,
            clear_registrar: false,
            focus_color: None,
            selection_color: None,
            composing_color: None,
            cursor_index: None,
            cursor_visible: None,
            cursor_visible_visual: None,
            cursor_callback: None,
            display_focused: None,
            ime_callback: None,
            ime_edit_callback: None,
            composing_range: None,
            direction,
        }));
        // Unified dependency stack: the node pushes (State reads during a component's build register to the innermost Group —
        // reads inside the component target this node as the invalidation target (mirrors Compose's innermost Group semantics))
        GROUP_STACK.with(|s| s.borrow_mut().push(key));
    }

    /// Ends the current node: pops the composition side (tree building during materialization is handled uniformly by materialize)
    pub fn end_node(&mut self) {
        self.slot_table.sweep_current_slot();
        self.slot_table.end_slot();
        GROUP_STACK.with(|s| {
            s.borrow_mut().pop();
        }); // pairs with start_node's push
    }

    /// Starts a restartable group (calls start_node internally + returns the skip/enter status)
    pub(super) fn start_restartable_group(
        &mut self,
        key: u64,
        modifier: Modifier,
        policy: Option<Box<dyn MeasurePolicy>>,
        on_remove: Option<Box<dyn FnOnce() + Send>>,
    ) -> GroupStatus {
        self.current_group_key = key as u32;
        // Maintained while the container builds (the scope stack is managed by start_restartable_group)
        let slot_status = self.slot_table.start_slot(key);
        self.slot_table.set_current_scope(false);
        // Container component = scope (mirrors Compose's RestartGroup): push the component scope —
        // reads inside the component / content closure register to this component (the innermost scope)
        GROUP_STACK.with(|s| s.borrow_mut().push(key));
        #[cfg(test)]
        {
            match slot_status {
                SlotStatus::Clean => self.compose_clean_count += 1,
                _ => self.compose_dirty_count += 1,
            }
        }

        // Clean slot: restore from cache (Phase 5: added the parameter-equality condition — Skip only when the slot is
        // clean AND all parameters are equal; on parameter change (changed comparison) the slot Enters even when clean)
        let is_skip = if slot_status == SlotStatus::Clean {
            // Compared against last frame's slot.params (the first pending_next entries of pending_params = this frame's changed staging;
            // slot.params still holds last frame's values at this point — this frame's write comes after. Only the first pending_next entries are compared:
            // that vector now carries last frame's (longer or shorter) parameter list — it is the recycling buffer, not this frame's declarations)
            let params_unchanged = params_equal(
                &self.pending_params[..self.pending_next],
                &self.slot_table.current_slot().params,
            ) && self.container_modifier_unchanged(key, &modifier);
            #[cfg(debug_assertions)]
            {
                if std::env::var("WINIA_SKIP_TRACE").is_ok() {
                    eprintln!(
                        "[skip] key={} clean={} params_u={} prev={} pending_len={}",
                        key >> 32,
                        slot_status == SlotStatus::Clean,
                        params_unchanged,
                        self.previous_node(key).is_some(),
                        self.pending_next
                    );
                }
            }
            // Nothing else to ask: `container_modifier_unchanged` already failed for a key that is not
            // in the reuse index, and a key with no node is one materialize could not restore — the
            // same condition the old cache map was consulted for here.
            params_unchanged
        } else {
            false
        };
        // Enter re-runs the content; Skip keeps last frame's subtree read set.
        if !is_skip {
            self.entered_compose_keys.insert(key);
            #[cfg(test)]
            {
                self.compose_entered_count += 1;
            }
        }
        // Writes this frame's parameters (after the is_skip comparison — the comparison uses last frame's slot.params)
        // only when pending is non-empty (changed declarations were made); when empty, last frame's params are kept (replay stub scenario)
        self.commit_pending_params();

        // Composition output written into the Slot: Enter writes the full descriptor (consumed by materialization); Skip writes None —
        // the content did not run (no new descriptor), so materialization restores the cached node by key (the skip marker)
        if is_skip {
            // Compute the direction first (the modifier is then moved into set_skip_modifier)
            let direction = modifier
                .get_layout_direction()
                .unwrap_or(crate::layout::direction::current());
            self.slot_table.set_current_desc(None);
            // Keep this frame's composed modifier (the new offset/background passed in by the re-run parent — applied by materialization)
            self.slot_table.set_skip_modifier(modifier);
            // Keep the policy (passed in from outside — on Skip the content did not run but the policy is available;
            // avoids measuring 0 size from a missing policy when materialization's restore degrades)
            self.slot_table.set_skip_policy(policy);
            // A Skip container's direction must also be captured at composition time (same as Enter — the theme is unreadable at materialization time)
            self.slot_table.set_skip_direction(direction);
        } else {
            // Enter: capture the direction at composition time (inside the provides scope) — compute first, then move
            let direction = modifier
                .get_layout_direction()
                .unwrap_or(crate::layout::direction::current());
            self.slot_table.set_current_desc(Some(NodeDesc {
                key,
                modifier,
                policy,
                on_remove,
                dirty: true, // re-measure right away on Enter (the content re-ran — params/content may have changed; Skip restore is unaffected)
                registrar: None,
                clear_registrar: false,
                focus_color: None,
                selection_color: None,
                composing_color: None,
                cursor_index: None,
                cursor_visible: None,
                cursor_visible_visual: None,
                cursor_callback: None,
                display_focused: None,
                ime_callback: None,
                ime_edit_callback: None,
                composing_range: None,
                direction,
            }));
        }
        self.group_skip_stack.push(is_skip);

        if is_skip {
            GroupStatus::Skip
        } else {
            GroupStatus::Enter
        }
    }

    /// Ends a restartable group:
    /// - Skip mode: replays the child slot structure and creates a stub LayoutNode
    /// - Enter mode: equivalent to end_node()
    pub(super) fn end_restartable_group(&mut self) {
        let was_skip = self.group_skip_stack.pop().unwrap_or(false);
        // Enter (content re-ran): clean up unvisited child slots — stale slots left over after the content structure changed
        // (e.g. AnimatedContent B(3 texts) → A(2 texts)'s third slot); if kept, the structural signature
        // (desc children vs cached children) will not match at next frame's Skip collection → materialization
        // degrades to 0x0 → the subtree collapses. Skip slots are kept (their content did not run — the structure must survive for restore).
        //
        // The same pruning applies inside a movable placement. Moving a surviving subtree preserves
        // its state; omitting a conditional/list child removes it, and reinsertion initializes anew.
        if !was_skip {
            // Pruning is a DROP, so it has to collect lifecycle callbacks the same way the other
            // removal sites do. `retain` alone silently discarded them: a `LaunchedEffect` inside a
            // branch that stopped composing kept its task running (caught by
            // `animation::test_infinite_transition_auto_dispose`).
            self.slot_table.finish_entered_slot();
            self.slot_table.end_slot();
            GROUP_STACK.with(|s| {
                s.borrow_mut().pop();
            });
            return;
        }
        // Skip: the content did not run — the slot tree is kept (last frame's children structure); at materialization
        // the whole subtree is restored by key from prev_node_by_key (the stub mechanism has been superseded by materialization)
        // The GROUP_STACK pop is handled uniformly by end_node (paired with start_restartable_group's
        // push — an extra pop here used to give container components two pops for one push →
        // stack disorder → later dependencies registered to the wrong Group → State changes did not mark the container dirty)
        self.slot_table.end_slot();
        GROUP_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }

    /// Whether this container's modifier matches the one the frame is running against — the second half
    /// of the Skip decision (`params_equal` is the first).
    ///
    /// The comparison target is the ARENA NODE's modifier, which during compose still holds what
    /// materialize applied last frame. That is the same value the slot used to keep a copy of
    /// (`Slot::prev_modifier`), and reading it instead removes a `Modifier` clone per Entering container
    /// per frame — the largest single item the content-closure probe found (~297 µs on a cold frame,
    /// ~93 ns per container, and a `Modifier` owns a `Vec` plus any strings its elements carry;
    /// `docs/benchmarks.md`).
    ///
    /// It is the same value, not an approximation, which is why this is preferred over storing a digest:
    /// a digest can only ever answer "unchanged" wrongly, and "unchanged" here means the container Skips
    /// with a stale modifier — the one failure direction this code must not have.
    ///
    /// A missing node means "no basis for comparison" and the container Enters, which is what a missing
    /// `prev_modifier` used to do. `compose` refills the index when it is empty (a second compose in the
    /// same frame drains it), so the node is found in every case where a Skip was possible before.
    fn container_modifier_unchanged(&self, key: u64, modifier: &Modifier) -> bool {
        self.previous_node(key)
            .is_some_and(|idx| modifier.param_eq(&self.arena.nodes[idx].modifier))
    }

    pub(crate) fn previous_node(&self, key: u64) -> Option<usize> {
        self.prev_node_by_key.get(&key)?.resolve_slot(&self.arena.nodes, key)
    }

    pub(crate) fn take_previous_node(&mut self, key: u64) -> Option<usize> {
        self.prev_node_by_key.remove(&key)?.resolve_slot(&self.arena.nodes, key)
    }

    /// Whether this frame's `modifier` differs from the one the node at `key` was last materialized with
    /// — i.e. the node's own LAYOUT INPUTS changed, so its measurement cannot be reused.
    ///
    /// A container or leaf created by `start_node` has no parameter list of its own; its modifier IS its
    /// parameter list. A value computed from a state read in an ANCESTOR's scope (`max_width(cap.get())`
    /// inside a parent's content closure) dirties that ancestor's slot and leaves this node's slot Clean,
    /// so `slot_status != SlotStatus::Clean` alone answers "nothing changed here" while this node's own
    /// constraints did change — and a folded measurement then keeps the old size and, for a subcomposing
    /// node, the content it composed with the old constraints (measured: the `bwc` UI fixture's click
    /// stopped reaching its `BoxWithConstraints` content). Compose compares the modifier chain for the
    /// same reason.
    ///
    /// `false` when there is no node to compare against: that is not "changed", it is "no basis" —
    /// materialize rebuilds a node it cannot find and starts it dirty on its own.
    fn node_modifier_changed(&self, key: u64, modifier: &Modifier) -> bool {
        self.previous_node(key)
            .is_some_and(|idx| !modifier.param_eq(&self.arena.nodes[idx].modifier))
    }

    /// Rebuild reverse compose dependencies from the forward per-slot read graph.
    /// Keeping one canonical source prevents stale reverse edges after slot removal.
    pub(super) fn rebuild_compose_reverse_deps(&mut self) {
        self.slot_deps.clear();
        for (&slot_key, state_ids) in &self.compose_slot_reads {
            for &state_id in state_ids {
                self.slot_deps.entry(state_id).or_default().insert(slot_key);
            }
        }
    }

    /// Rebuild reverse layout dependencies from the forward per-slot read graph.
    pub(super) fn rebuild_layout_reverse_deps(&mut self) {
        self.layout_deps.clear();
        for (&slot_key, state_ids) in &self.layout_slot_reads {
            for &state_id in state_ids {
                self.layout_deps
                    .entry(state_id)
                    .or_default()
                    .insert(slot_key);
            }
        }
    }

    /// Rebuild reverse placement dependencies from `place_slot_reads`.
    pub(super) fn rebuild_place_reverse_deps(&mut self) {
        self.place_deps.clear();
        for (&slot_key, state_ids) in &self.place_slot_reads {
            for &state_id in state_ids {
                self.place_deps
                    .entry(state_id)
                    .or_default()
                    .insert(slot_key);
            }
        }
    }

    /// Apply one change to the forward layout-read map, keeping the entry's pre-image for rollback.
    ///
    /// Every layout pass opens a transaction, and that transaction used to deep-clone this map: at
    /// 800 rows it holds ~1600 entries, of which a one-row frame rewrites one or two. The clone
    /// measured ~46 µs of a 442 µs layout; the pre-image costs one small set clone instead.
    ///
    /// Replay runs in reverse, so a key written more than once in a frame needs no dedup set: the
    /// earliest pre-image is applied last and wins.
    pub(super) fn set_layout_slot_read(
        &mut self,
        slot_key: u64,
        reads: Option<HashSet<StateId>>,
    ) -> bool {
        let previous = self.layout_slot_reads.get(&slot_key).cloned();
        let existed = previous.is_some();
        self.layout_slot_reads_undo.push((slot_key, previous));
        match reads {
            Some(set) => {
                self.layout_slot_reads.insert(slot_key, set);
            }
            None => {
                self.layout_slot_reads.remove(&slot_key);
            }
        }
        existed
    }

    /// Applies one change to the placement read graph with the same pre-image undo as
    /// [`set_layout_slot_read`](Self::set_layout_slot_read).
    pub(super) fn set_place_slot_read(
        &mut self,
        slot_key: u64,
        reads: Option<HashSet<StateId>>,
    ) {
        let previous = self.place_slot_reads.get(&slot_key).cloned();
        self.place_slot_reads_undo.push((slot_key, previous));
        match reads {
            Some(set) => {
                self.place_slot_reads.insert(slot_key, set);
            }
            None => {
                self.place_slot_reads.remove(&slot_key);
            }
        }
    }

    #[cfg(debug_assertions)]
    pub(super) fn debug_assert_dependency_graphs(&self) {
        let mut expected_compose = HashMap::<StateId, HashSet<u64>>::new();
        for (&slot_key, state_ids) in &self.compose_slot_reads {
            for &state_id in state_ids {
                expected_compose
                    .entry(state_id)
                    .or_default()
                    .insert(slot_key);
            }
        }
        debug_assert_eq!(
            self.slot_deps, expected_compose,
            "compose dependency reverse graph drifted"
        );

        let mut expected_layout = HashMap::<StateId, HashSet<u64>>::new();
        for (&slot_key, state_ids) in &self.layout_slot_reads {
            for &state_id in state_ids {
                expected_layout
                    .entry(state_id)
                    .or_default()
                    .insert(slot_key);
            }
        }
        let mut expected_place = HashMap::<StateId, HashSet<u64>>::new();
        for (&slot_key, state_ids) in &self.place_slot_reads {
            for &state_id in state_ids {
                expected_place
                    .entry(state_id)
                    .or_default()
                    .insert(slot_key);
            }
        }
        debug_assert_eq!(
            self.layout_deps, expected_layout,
            "layout dependency reverse graph drifted"
        );
        debug_assert_eq!(
            self.place_deps, expected_place,
            "placement dependency reverse graph drifted"
        );
    }

    #[cfg(not(debug_assertions))]
    #[inline]
    pub(super) fn debug_assert_dependency_graphs(&self) {}

    fn reconcile_compose_deps(
        &mut self,
        recorded: Vec<(Arc<StateSignal>, u64)>,
        live_keys: &crate::layout::node::SlotKeySet,
        entered: &crate::layout::node::SlotKeySet,
        mut dep_tx: Option<&mut ComposeDependencyTransaction>,
    ) {
        let mut reads_by_slot: crate::layout::node::SlotKeyMap<HashSet<StateId>> =
            crate::layout::node::SlotKeyMap::default();
        let mut current_signals: HashMap<StateId, Arc<StateSignal>> = HashMap::new();
        // Reads recorded against a slot that is not live: dropped from the graph, but the signal was
        // already subscribed to (the read happened), so the subscription is dirty even when the graph
        // is not — see `changed` below.
        let mut dropped_reads = 0usize;
        for (signal, slot_key) in recorded {
            if live_keys.contains(&slot_key) {
                current_signals
                    .entry(signal.id())
                    .or_insert_with(|| signal.clone());
                reads_by_slot
                    .entry(slot_key)
                    .or_default()
                    .insert(signal.id());
            } else {
                dropped_reads += 1;
            }
        }

        // A skipped subtree keeps its previous read set; an Entered slot gets
        // the exact set observed in this frame, including an empty set.
        //
        // `changed` records whether that actually moved anything, because the reverse graph below is a
        // pure function of the forward one and rebuilding it is the expensive half: a whole-tree walk
        // that clears and re-creates a set per state. It ran every frame — including the frames where
        // every read set is exactly what it already was, which is the common case (measured at 800
        // rows: 110 µs of an idle frame's compose, and the same figure on the frame where one row's
        // state moved, since the container re-records the same 800 reads).
        let mut changed = false;
        let mut dead_keys = Vec::new();
        for &key in self.compose_slot_reads.keys() {
            if !live_keys.contains(&key) {
                dead_keys.push(key);
            }
        }
        for key in dead_keys {
            if let Some(old) = self.compose_slot_reads.remove(&key) {
                changed = true;
                if let Some(tx) = dep_tx.as_deref_mut() {
                    tx.record_compose_slot_read_prev(key, Some(old));
                }
            }
        }
        for &key in entered {
            let new_set = match reads_by_slot.remove(&key) {
                Some(reads) if !reads.is_empty() => Some(reads),
                _ => None,
            };
            let same = match (self.compose_slot_reads.get(&key), new_set.as_ref()) {
                (None, None) => true,
                (Some(old), Some(new)) => old == new,
                _ => false,
            };
            if !same {
                changed = true;
                let previous = self.compose_slot_reads.remove(&key);
                if let Some(tx) = dep_tx.as_deref_mut() {
                    tx.record_compose_slot_read_prev(key, previous);
                }
                if let Some(reads) = new_set {
                    self.compose_slot_reads.insert(key, reads);
                }
            }
        }
        // Be tolerant of a read recorded by a node whose entry marker was not
        // reached (for example, a modifier callback during materialization).
        if !reads_by_slot.is_empty() {
            for (key, reads) in reads_by_slot {
                let will_add = match self.compose_slot_reads.get(&key) {
                    Some(existing) => reads.iter().any(|id| !existing.contains(id)),
                    None => !reads.is_empty(),
                };
                if will_add {
                    changed = true;
                    if let Some(tx) = dep_tx.as_deref_mut() {
                        let previous = self.compose_slot_reads.get(&key).cloned();
                        tx.record_compose_slot_read_prev(key, previous);
                    }
                    let slot_reads = self.compose_slot_reads.entry(key).or_default();
                    slot_reads.extend(reads);
                }
            }
        }
        // A read against a dead slot means the subscription may hold a signal the graph does not, so
        // the cleanup has to run even though the graph is unchanged.
        changed |= dropped_reads > 0;

        if changed {
            if let Some(tx) = dep_tx.as_deref_mut() {
                tx.capture_slot_deps(&self.slot_deps);
            }
            self.rebuild_compose_reverse_deps();
            self.cleanup_signal_subscriptions(dep_tx.as_deref_mut());
        }
        for (id, signal) in current_signals {
            if self.signal_handles.insert(id, signal).is_none() {
                if let Some(tx) = dep_tx.as_deref_mut() {
                    tx.record_signal_handle_added(id);
                }
            }
        }
        if changed {
            self.debug_assert_dependency_graphs();
        }
    }

    /// Prove that a skipped index rebuild would have produced the map this composer already holds.
    ///
    /// The skip trades a walk for a claim about the tree; this is the claim's witness. It runs in
    /// tests and benchmark builds only, where the extra walk is affordable.
    #[cfg(test)]
    fn debug_assert_reuse_index(&mut self, root_idx: usize) {
        let mut scratch = crate::layout::node::NodeIndex::default();
        crate::runtime::materialize::collect_layout_index(&mut self.arena, root_idx, &mut scratch);
        assert_eq!(
            scratch.len(),
            self.prev_node_by_key.len(),
            "a skipped index rebuild must keep the same key count"
        );
        for (key, handle) in &scratch {
            assert_eq!(
                self.prev_node_by_key.get(key),
                Some(handle),
                "a skipped index rebuild lost slot {key:#x}"
            );
        }
    }

    fn cleanup_signal_subscriptions(&mut self, mut dep_tx: Option<&mut ComposeDependencyTransaction>) {
        let mut live_ids = crate::runtime::state::StateIdSet::default();
        for state_ids in self.compose_slot_reads.values() {
            live_ids.extend(state_ids.iter().copied());
        }
        live_ids.extend(self.layout_deps.keys().copied());
        live_ids.extend(self.place_deps.keys().copied());

        let mut removed = HashMap::<StateId, Arc<StateSignal>>::new();
        let mut compose_handles = std::mem::take(&mut self.signal_handles);
        compose_handles.retain(|id, signal| {
            if live_ids.contains(id) {
                true
            } else {
                if let Some(tx) = dep_tx.as_deref_mut() {
                    tx.record_signal_handle_removed(*id, signal.clone());
                }
                removed.insert(*id, signal.clone());
                false
            }
        });
        self.signal_handles = compose_handles;

        let mut layout_handles = std::mem::take(&mut self.layout_signal_handles);
        layout_handles.retain(|id, signal| {
            if live_ids.contains(id) {
                true
            } else {
                if let Some(tx) = dep_tx.as_deref_mut() {
                    tx.record_layout_signal_handle_removed(*id, signal.clone());
                }
                removed.entry(*id).or_insert_with(|| signal.clone());
                false
            }
        });
        self.layout_signal_handles = layout_handles;

        for signal in removed.values() {
            signal.unsubscribe(self.pending_states.id());
        }
        self.pending_states.retain_signals_where(|id| live_ids.contains(id));
    }

    pub(super) fn capture_compose_runtime(&self) -> ComposeRuntimeSnapshot {
        ComposeRuntimeSnapshot {
            slot_table: self.slot_table.runtime_snapshot(),
            current_group_key: self.current_group_key,
            path_counters: self.path_counters.clone(),
            remember_path_counters: self.remember_path_counters.clone(),
            provider_path_counters: self.provider_path_counters.clone(),
            scope_source_stack: self.scope_source_stack.clone(),
            key_override_stack: self.key_override_stack.clone(),
            pending_recomposition: self.pending_recomposition.clone(),
            needs_recomposition: self.needs_recomposition,
            node_stack: self.node_stack.clone(),
            group_skip_stack: self.group_skip_stack.clone(),
            overlay_active: self.overlay_active.clone(),
            entered_compose_keys: self.entered_compose_keys.clone(),
            reused_nodes: self.reused_nodes.clone(),
            pending_labels: self.pending_labels.clone(),
        }
    }

    pub(super) fn rollback_compose_runtime(&mut self) {
        let Some(snapshot) = self.compose_transaction.take() else {
            return;
        };
        self.slot_table.rollback_tx();
        self.slot_table.restore_runtime(snapshot.slot_table);
        self.current_group_key = snapshot.current_group_key;
        self.path_counters = snapshot.path_counters;
        self.remember_path_counters = snapshot.remember_path_counters;
        self.provider_path_counters = snapshot.provider_path_counters;
        self.scope_source_stack = snapshot.scope_source_stack;
        self.key_override_stack = snapshot.key_override_stack;
        self.pending_recomposition = snapshot.pending_recomposition;
        self.needs_recomposition = snapshot.needs_recomposition;
        self.node_stack = snapshot.node_stack;
        self.group_skip_stack = snapshot.group_skip_stack;
        self.overlay_active = snapshot.overlay_active;
        self.entered_compose_keys = snapshot.entered_compose_keys;
        self.reused_nodes = snapshot.reused_nodes;
        self.pending_labels = snapshot.pending_labels;
    }

    /// Runs a composition: executes the content closure, building/updating the composition tree and layout tree.
    pub fn compose(&mut self, content: impl FnOnce(&mut ComposeCtx)) {
        // The window's saveable registry is provided for EVERY pass, not just the first: a slot that
        // is re-entered has to be able to register again.
        match self.saveable.clone() {
            Some(registry) => crate::runtime::saveable::with_registry_of(&registry, || {
                self.compose_inner(content)
            }),
            None => self.compose_inner(content),
        }
    }

    /// The registry this composer's window saves into, if it has one.
    pub(crate) fn saveable_registry(
        &self,
    ) -> Option<std::sync::Arc<crate::runtime::saveable::SaveableStateRegistry>> {
        self.saveable.clone()
    }

    /// Attach the registry this composer's window saves into and restores from.
    pub(crate) fn set_saveable_registry(
        &mut self,
        registry: std::sync::Arc<crate::runtime::saveable::SaveableStateRegistry>,
    ) {
        self.saveable = Some(registry);
    }

    /// Weak subscription handle used by subcompositions to forward inner invalidations to this
    /// host composer.
    pub(crate) fn subscription_weak(&self) -> std::sync::Weak<crate::runtime::state::ComposerSubscription> {
        std::sync::Arc::downgrade(&self.pending_states)
    }

    /// Attach this subcomposition's queue to its host owner so inner-only State writes mark the
    /// host node dirty in layout.
    pub(crate) fn attach_subcomposition_bridge(
        &self,
        host: std::sync::Weak<crate::runtime::state::ComposerSubscription>,
        owner_slot_key: u64,
    ) {
        self.pending_states.set_parent_bridge(host, owner_slot_key);
    }

    /// Record every StateId currently subscribed inside this subcomposition into the active host
    /// measure frame under `owner_slot_key`, so subsequent writes invalidate the owner cleanly.
    pub(crate) fn export_subcomposition_reads_to_host(&self, owner_slot_key: u64) {
        for signal in self.signal_handles.values() {
            crate::runtime::state::record_dep(signal.clone(), owner_slot_key);
        }
        for signal in self.layout_signal_handles.values() {
            crate::runtime::state::record_dep(signal.clone(), owner_slot_key);
        }
    }

    fn compose_inner(&mut self, content: impl FnOnce(&mut ComposeCtx)) {
        // Tag this pass for the torn-read instrument: a read that observes another thread's write
        // from after this point is a pass split across two worlds.
        let _pass = crate::runtime::state::begin_pass();
        // Isolate shared TLS so a nested Composer can compose without replacing
        // the caller's active slot/group/statement context.
        let _runtime_frame = begin_runtime_frame();
        let mut compose_runtime_transaction = ComposeRuntimeTransaction::new(self);
        let _adaptive_context = crate::layout::adaptive::enter_context(self.adaptive.clone());
        #[cfg(feature = "bench-internals")]
        let compose_snapshot_started = std::time::Instant::now();
        let mut dependency_transaction = ComposeDependencyTransaction::new(self);
        #[cfg(feature = "bench-internals")]
        {
            self.bench_compose_snapshot = compose_snapshot_started.elapsed();
        }
        #[cfg(test)]
        {
            self.compose_clean_count = 0;
            self.compose_dirty_count = 0;
            self.compose_entered_count = 0;
        }
        self.compose_count += 1;
        // Movable content is composed once per composition, so the table needs to know which
        // composition this is.
        self.slot_table.frame_no = self.compose_count;
        self.slot_table.reset();
        self.overlay_active.clear(); // re-recorded during each frame's composition (Skipped frames record nothing)
        // A pass that panicked before its drain leaves its callbacks behind; they belong to a
        // composition that never committed, so they must not run in this one.
        self.post_cleanup.clear();
        self.post_setup.clear();
        self.post_compose.clear();
        self.current_group_key = 0;
        self.lifecycle.reset_for_compose();
        self.path_counters.clear();
        self.remember_path_counters.clear();
        self.provider_path_counters.clear();
        STMT_STACK.with(|s| s.borrow_mut().clear());
        // The runtime frame starts empty; these clears also self-heal any state
        // left by an older caller that entered before frame isolation was added.
        GROUP_STACK.with(|s| s.borrow_mut().clear());
        ACTIVE_SLOT_KEY.with(|c| c.set(0));
        self.scope_source_stack.clear();
        self.key_override_stack.clear();
        // Note: arena.root is NOT cleared at the start of compose — materialize owns root
        // (clears at the start, sets at the end). Clearing it here would break the materialize guard of
        // a second compose in the same frame (empty prev + root present) → rebuild from empty prev → tree collapse.
        // Reset only this Composer's Window lifecycle state before old node
        // cleanup; its on_remove callbacks may set a pending close request.
        // Phase D: keep last frame's tree (prev_node_by_key was built by last frame's layout) —
        // start_node reuses node slots by slot_key; old nodes not reused this frame are
        // freed uniformly at the end of compose (see the drain below)
        self.node_stack.clear();
        self.group_skip_stack.clear();
        // The parameter buffer is NOT cleared: it arrives holding a slot's previous parameters, which is
        // exactly the storage the next `changed` wants to overwrite in place. Only the write cursor
        // resets (`commit_pending_params` is what hands the buffer over, and it counts from the cursor).
        self.pending_next = 0;
        self.entered_compose_keys.clear();
        // Slot key 0 is the fallback target for top-level State::get().
        self.entered_compose_keys.insert(0);
        self.pending_labels.clear();

        // Consume only invalidations that currently have compose dependencies.
        // Layout-only IDs stay queued for layout() to consume.
        let request_epoch_at_start = self.pending_states.request_epoch();
        let mut pending_batch = PendingBatchGuard::new(
            self.pending_states.clone(),
            self.pending_states
                .drain_matching(|id| self.slot_deps.contains_key(&id)),
        );
        #[cfg(debug_assertions)]
        if std::env::var("WINIA_RECOMPOSE_TRACE").is_ok() {
            // The list of State ids that triggered this recomposition (the corresponding State::set/update calls)
            eprintln!("[recompose] 触发 State: {:?}", pending_batch.ids());
        }
        for state_id in pending_batch.ids() {
            if let Some(keys) = self.slot_deps.get(state_id) {
                for &k in keys {
                    self.slot_table.mark_dirty(k);
                }
            }
            // Two-phase dependencies: dependencies registered during the layout phase → mark layout invalidation only (re-measure without recomposing)
            if let Some(keys) = self.layout_deps.get(state_id) {
                for &k in keys {
                    if self.layout_dirty_keys.insert(k) {
                        dependency_transaction.record_layout_dirty_added(k);
                    }
                }
            }
            if let Some(keys) = self.place_deps.get(state_id) {
                for &k in keys {
                    if !self.layout_dirty_keys.contains(&k)
                        && !self.layout_slot_reads.get(&k).is_some_and(|r| r.contains(state_id))
                        && self.place_dirty_keys.insert(k)
                    {
                        dependency_transaction.record_place_dirty_added(k);
                    }
                }
            }
        }
        // The `slot_key` → arena-index map is valid for the whole content closure: it is filled by
        // `layout` and consumed by materialize at the END of compose, so during content it still names
        // the nodes the previous frame built — which is where a container's Skip decision reads the
        // modifier it is comparing against (`container_modifier_unchanged`).
        //
        // It can be EMPTY here: a second compose in the same frame follows a materialize that drained
        // it. Refilling costs one tree walk, and only on those frames — materialize's own repair
        // (`materialize`) does exactly this walk and would do it anyway, so this moves the same work
        // earlier rather than adding it.
        if self.prev_node_by_key.is_empty()
            && let Some(root_idx) = self.arena.root
        {
            crate::runtime::materialize::collect_node_keys(
                &self.arena,
                root_idx,
                &mut self.prev_node_by_key,
            );
        }

        // Begin an isolated dependency frame. State::get() writes to its active
        // buffer, while nested Composer calls temporarily own their own frame.
        // The frame remains open through materialization and modifier reads.
        let mut dependency_frame = crate::runtime::state::begin_compose_deps_with_queue(
            std::sync::Arc::downgrade(&self.pending_states),
        );

        {
            let ctx = &mut ComposeCtx::new(self);
            content(ctx);
        }

        // Modifier dependency registration (scroll etc.) moved to after layout's materialize —
        // full separation: the compose phase builds no arena (the arena is empty here)

        // Note: the recording target is NOT cleared here — State::get() inside layout()'s (measure phase)
        // SizeDynamic closures must also record dependencies (kf/dp size animations);
        // layout()'s end does the unified clear + drain (see layout()).
        self.slot_table.truncate();
        // Skipped hosts still place their referenced content. Sweep only after composition is done,
        // allowing a subtree removed from an earlier host to be claimed by a later host in this pass.
        self.slot_table.dispose_unplaced_movable();
        let mut live_compose_keys = crate::layout::node::SlotKeySet::default();
        let skipped_slots = self.slot_table.collect_live_keys(&mut live_compose_keys);
        #[cfg(test)]
        {
            self.live_residue = skipped_slots;
        }
        let _ = skipped_slots;
        live_compose_keys.insert(0);
        // Defense: scope pairing integrity (a missing end_scope would leave SCOPE_STACK residue across frames,
        // making next frame's outside-component reads register to a stale scope → invalidations silently lost)
        debug_assert_eq!(
            GROUP_STACK.with(|s| s.borrow().len()),
            0,
            "compose 结束时 GROUP_STACK 应清空（scope/节点配对不完整）"
        );
        GROUP_STACK.with(|s| s.borrow_mut().clear());

        // Full separation: materialize the layout tree once composition completes (tests/callers can use layout_root_idx directly)
        let retained_index = crate::runtime::materialize::materialize(self);
        // The tree may have nodes added, removed or re-parameterized: the next frame must measure.
        self.layout_valid = false;
        // A subcomposing node the composition touched has to be re-measured, and the LAYOUT path is
        // what does that: `layout()` clears every node's `dirty`/`layout_dirty` and re-derives them
        // from `layout_dirty_keys`, then uses that set to decide which parents descend at all. A node
        // whose slot status was Clean (its parent entered, so its body re-ran without its slot being
        // marked) arrives here with `dirty=false`, so the only place left to say "measure me" is this
        // set. Asked of the POLICY as well as of the node's `subcomposed` flag, because the flag is set
        // by a parking measurement and is therefore false on a node that was just rebuilt.
        //
        // The `dirty` guard is load-bearing and the flag has to be precise, or this seeding is what
        // makes a subcomposing tree re-measure everything: `subcomposed` used to be inferred from a
        // "how many subcompositions were parked while this node measured" counter, which is true for
        // every ANCESTOR of a subcomposing node, so the root of an 800-row tree was seeded on every
        // frame that changed anything and the whole tree re-measured — 800 subcompositions for one
        // row's update (74915 µs against ≈1600 µs; `docs/benchmarks.md`).
        for idx in 0..self.arena.nodes.len() {
            let declares = self.arena.nodes[idx].dirty
                && (self.arena.nodes[idx]
                    .measure_policy
                    .and_then(|p| self.arena.policies.get(p))
                    .map(|p| p.subcomposes())
                    .unwrap_or(false)
                    || self.arena.nodes[idx].subcomposed);
            #[cfg(debug_assertions)]
            if declares && std::env::var("WINIA_SUBCOMPOSE_TRACE").is_ok() {
                eprintln!(
                    "[compose-end] idx={idx} key={} sub={} dirty={} declares={}",
                    self.arena.nodes[idx].slot_key,
                    self.arena.nodes[idx].subcomposed,
                    self.arena.nodes[idx].dirty,
                    declares
                );
            }
            if declares {
                let slot_key = self.arena.nodes[idx].slot_key;
                if self.layout_dirty_keys.insert(slot_key) {
                    dependency_transaction.record_layout_dirty_added(slot_key);
                }
            }
        }
        // Shared-element flights (Phase 2): detect switches + retain/detach
        // sources BEFORE the prev drain below frees them.
        self.retain_shared_sources();
        // Repair the arena listing invariant for EVERY compose — this must not live inside
        // `retain_shared_sources`, which returns early when the composer has no shared content:
        // that took the repair off the default path, and a stale listing then walked straight
        // into the `[dup-key]` guard during layout (measured: a composer with no shared content
        // kept `mid.children = [2, 2]` and panicked, while the same state with one shared
        // endpoint present was pruned to `[2]`). Order is load-bearing: after the retention
        // above (a flight ghost is a legitimate root and must keep its subtree) and before the
        // prev drain below (a stale listing's node still has to be reclaimed by it).
        if retained_index.is_none() || !self.transition_layer.is_empty() {
            crate::runtime::materialize::prune_stale_child_links(self);
        }
        // Dependency registration (State dependencies collected during composition + the modifier phase → converged per slot).
        let recorded = crate::runtime::state::take_deps();
        let entered = std::mem::take(&mut self.entered_compose_keys);
        self.reconcile_compose_deps(recorded, &live_compose_keys, &entered, Some(&mut dependency_transaction));
        // Commit only after the read graph is reconciled. If content/materialize
        // panics first, the guard restores the outer dependency frame and rolls
        // back subscriptions learned by this failed compose.
        dependency_frame.commit();
        // Reclaim last frame's nodes not reused this frame (subtrees removed by structural change — triggers on_remove);
        // skip nodes already reused (they are attached to this frame's tree; freeing would recurse into it and form a cycle)
        let mut visited = crate::layout::node::NodeMarks::default();
        let mut pending_on_remove = Vec::new();
        let drained_prev = std::mem::take(&mut self.prev_node_by_key);
        for (key, handle) in drained_prev {
            let idx = handle.index;
            // A node marked reused is part of THIS frame's tree — either claimed in place
            // (`try_claim_skipped_subtree`) or reached through a refilled index. It was not removed,
            // so neither its layout dependencies nor its `on_remove` are due: reporting it as removed
            // pruned a live slot's layout dependency and froze its animation (measured:
            // `test_layout_dep_survives_const_fold` fired exactly that way).
            if self.reused_nodes.contains(idx) {
                continue;
            }
            // Collect removed slot_keys (for cleaning dead keys out of layout_deps)
            if self.removed_slot_keys.insert(key) {
                dependency_transaction.record_removed_slot_key_added(key);
            }
            // A parent may already have released this child during the same drain.
            // Keep the dependency removal above even if its allocation is gone.
            if handle.resolve_slot(&self.arena.nodes, key).is_none() {
                continue;
            }
            self.arena
                .free_node_skip_collect(idx, &self.reused_nodes, &mut visited, &mut pending_on_remove);
        }
        self.prev_node_by_key.clear();
        self.reused_nodes.clear();
        if !pending_on_remove.is_empty() {
            // Run collected removals only after every unreferenced node has been reset and returned
            // to `arena.free`, and before committing the transactions so a panic still rolls back.
            run_cleanups(pending_on_remove);
        }
        // A notification that arrived after the batch was drained may belong to
        // a read removed by this frame. Drop only IDs with no live channel.
        self.pending_states.drain_matching(|id| {
            !self.slot_deps.contains_key(&id)
                && !self.layout_deps.contains_key(&id)
                && !self.place_deps.contains_key(&id)
        });
        pending_batch.commit();
        // Acknowledge exactly the requests this pass drained: a write that landed while the pass ran
        // bumped the epoch past this snapshot and stays outstanding for the next one.
        self.acknowledged_request_epoch = request_epoch_at_start;
        dependency_transaction.commit();
        compose_runtime_transaction.commit();
        // Publish only after shared-source detachment and reclamation are complete.
        if let Some(index) = retained_index {
            self.prev_node_by_key = index;
        }
        self.prune_subcomposition_cache();
        self.publish_composed_labels(&live_compose_keys, &entered);
        // The composition has committed: the slot tree is materialized, the read graph is reconciled
        // and every transaction is closed, so user callbacks that publish to the outside world can
        // run. Deliberately LAST — a `State` written here notifies with the dependency frame closed,
        // so it becomes the NEXT PASS's input rather than an edge this one has to account for.
        //
        // Recording is forced OFF for the duration: when this compose() was started from a layout
        // pass (a subcomposition), committing the inner frame restores the outer LAYOUT frame, and a
        // read in a side effect would be filed as that composer's layout dependency.
        let _no_deps = crate::runtime::state::begin_no_deps_frame();
        // Forgets first: a slot that went away this pass is cleaned up before anything set up this
        // pass starts. Then the effect cleanups, which land in the same phase in Compose.
        let mut cleanups = self.slot_table.take_forgets();
        cleanups.extend(std::mem::take(&mut self.post_cleanup));
        run_cleanups(cleanups);
        for effect in std::mem::take(&mut self.post_setup) {
            effect();
        }
        for effect in std::mem::take(&mut self.post_compose) {
            effect();
        }
    }

    /// Returns a reference to the root of the LayoutNode tree
    /// How many times this composer has composed. A subcomposing policy compares it to tell "the same
    /// frame measured me twice" (report the first result) from "a later frame measured me again"
    /// (compose the content again, because its parameters may have changed).
    pub fn compose_generation(&self) -> u64 {
        self.compose_count
    }

    /// Make a KEPT subcomposition ready for the next frame's composition.
    ///
    /// Adoption moves a subcomposition's arena into the outer one, which leaves this composer with an
    /// empty arena and the per-node bookkeeping `layout()` built from the OLD one. `prev_node_by_key` is
    /// the reuse index materialize consults before building nodes (`Some(idx)` into an arena that no
    /// longer has that index — measured as `index out of bounds: the len is 0 but the index is 0`); the
    /// per-frame reuse marks belong to the same dead frame. The SLOT TABLE is deliberately untouched:
    /// that is the half this reuse exists for.
    pub(crate) fn prepare_subcomposition_for_recompose(&mut self) {
        self.prev_node_by_key.clear();
        self.reused_nodes.clear();
        // The arena index the drained tree used. It is read by `layout()` to decide where to start the
        // reuse walk, and it names a node that is no longer in this arena — the second crash this
        // preparation had to clear (`index out of bounds` in `insert_reuse_key`, reached from
        // `collect_layout_index`).
        self.arena.root = None;
    }

    fn prune_subcomposition_cache(&mut self) {
        self.subcomposition_cache
            .retain(|owner, _| owner.resolve(&self.arena.nodes).is_some());
    }

    pub fn layout_root(&self) -> Option<&LayoutNode> {
        self.arena.root()
    }

    /// Returns a mutable reference to the root of the LayoutNode tree
    pub fn layout_root_mut(&mut self) -> Option<&mut LayoutNode> {
        self.arena.root_mut()
    }

    /// Read-only access to the arena node pool (for arena-based traversal)
    /// The committed layout root, for benchmark walks that replay the index pass.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_layout_root(&self) -> Option<usize> {
        self.arena.root
    }

    pub fn arena_nodes(&self) -> &[LayoutNode] {
        &self.arena.nodes
    }

    /// Mutable access to the arena node pool (for arena-based traversal)
    pub fn arena_nodes_mut(&mut self) -> &mut Vec<LayoutNode> {
        &mut self.arena.nodes
    }

    /// The root node's arena index
    pub fn layout_root_idx(&self) -> Option<usize> {
        self.arena.root
    }

    /// Set the overlay origin for the internal layout benchmark.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_screen_origin(&mut self, origin: (f32, f32)) {
        self.screen_origin = origin;
    }

    /// Take the most recent full layout's phase timings for the internal benchmark.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_take_layout_profile(&mut self) -> crate::layout::node::LayoutPhaseProfile {
        std::mem::take(&mut self.last_layout_profile)
    }

    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_relocation_clone_children(&mut self, enabled: bool) {
        self.bench_relocation_clone_children = enabled;
    }

    /// Run flex phase 2 even without weighted children, for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_flex_weighted_pass(&mut self, enabled: bool) {
        crate::layout::flex::bench_set_always_runs_weighted_passes(enabled);
    }

    /// Keep the per-node geometry capture for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_geometry_snapshot_oracle(&mut self, enabled: bool) {
        self.geometry_snapshot_oracle = enabled;
    }

    /// Select the old deep-clone layout snapshot for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_layout_snapshot_clone(&mut self, enabled: bool) {
        self.bench_layout_snapshot_clone = enabled;
    }

    /// Select the up-front reverse-table clone for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_clone_layout_deps(&mut self, enabled: bool) {
        self.bench_clone_layout_deps = enabled;
    }

    /// Skip the compose dependency snapshot for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_skip_compose_deps_snapshot(&mut self, enabled: bool) {
        self.bench_skip_compose_deps_snapshot = enabled;
    }

    /// Duration the last compose pass spent building its dependency snapshot.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_compose_snapshot_duration(&self) -> std::time::Duration {
        self.bench_compose_snapshot
    }

    /// Force the per-frame subscription prune for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_cleanup_every_frame(&mut self, enabled: bool) {
        self.bench_cleanup_every_frame = enabled;
    }

    /// Price the std hasher on the dirty-key walk for a same-build benchmark comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_dirty_std_hasher(&mut self, enabled: bool) {
        self.bench_dirty_std_hasher = enabled;
    }

    /// Force the reuse index to rebuild on every pass, for the same-build comparison.
    #[cfg(feature = "bench-internals")]
    #[doc(hidden)]
    pub fn bench_set_force_index_rebuild(&mut self, enabled: bool) {
        self.bench_force_index_rebuild = enabled;
    }

    /// Read-only access to the measure policy pool (used by measure_node)
    pub fn arena_policies(&self) -> &[Box<dyn MeasurePolicy>] {
        &self.arena.policies
    }

    /// Runs measure + place over the whole layout tree, caching the measurements for reuse next frame
    pub fn layout(&mut self, root_constraints: Constraints) {
        #[cfg(feature = "bench-internals")]
        let mut profile = crate::layout::node::LayoutClock::start();
        // Measure callbacks can read State and invoke another Composer. Keep
        // their active slot/group/statement context isolated as well.
        let _runtime_frame = begin_runtime_frame();
        let _adaptive_context = crate::layout::adaptive::enter_context(self.adaptive.clone());
        // Layout can be called without a preceding compose; consume layout-only
        // invalidations here so measure sees the dirty path directly.
        // Nothing has changed since the last pass: the tree already carries its measured geometry,
        // so a paint-only frame skips the walk entirely (measured: the measure walk was the whole
        // cost of a caret-blink frame).
        //
        // The check runs BEFORE the layout transaction and before `consume_layout_pending`: pending
        // invalidations are the transaction's to roll back, and a panic after consuming them would
        // otherwise lose the retry.
        let pending_ids = self.pending_states.pending_ids();
        let pending_layout = pending_ids
            .iter()
            .any(|id| self.layout_deps.contains_key(id) || self.place_deps.contains_key(id));
        let rootless_with_stale_reads = self.arena.root.is_none()
            && (!self.layout_slot_reads.is_empty()
                || !self.place_slot_reads.is_empty()
                || !self.layout_deps.is_empty()
                || !self.place_deps.is_empty());
        // A root whose cached measurement was produced under another layout direction is not a
        // cache hit even when nothing else changed.
        let root_direction_is_current = self.arena.root.is_none_or(|root| {
            self.arena
                .nodes
                .get(root)
                .is_some_and(|node| node.cached_layout_direction == Some(node.layout_direction))
        });
        if self.layout_valid
            && !rootless_with_stale_reads
            && root_direction_is_current
            && !pending_layout
            && self.layout_dirty_keys.is_empty()
            && self.place_dirty_keys.is_empty()
            && self.last_layout_constraints == Some(root_constraints)
        {
            if self.last_layout_origin == Some(self.screen_origin) {
                return;
            }
            // An overlay can move in window coordinates without changing its measured tree.
            // Reuse geometry only when the root would fold and no bookkeeping remains to publish.
            // Pending size reads, invalid constraints, or a dirty root keep the ordinary layout.
            let root_is_clean = self.arena.root.is_none_or(|root| {
                self.arena.nodes.get(root).is_some_and(|node| {
                    !node.dirty
                        && !node.layout_dirty
                        && node.cached_constraints == Some(root_constraints)
                        && node.cached_layout_direction == Some(node.layout_direction)
                })
            });
            if root_is_clean
                && self.pending_labels.is_empty()
                && self.removed_slot_keys.is_empty()
                // A subscribed bring-into-view request can be waiting on composition.
                && !pending_ids.iter().any(|id| self.slot_deps.contains_key(id))
            {
                self.dispatch_layout_callbacks();
                self.last_layout_origin = Some(self.screen_origin);
                return;
            }
        }
        let mut layout_transaction = LayoutTransaction::new(self);
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::Transaction);
        #[cfg(feature = "bench-internals")]
        {
            let (nodes, maps) = layout_transaction.bench_transaction_split();
            profile.set_transaction_split(nodes, maps);
            let (slot_reads, deps, dirty, pending) = layout_transaction.bench_transaction_sizes();
            profile.set_transaction_sizes(slot_reads, deps, dirty, pending);
        }
        // Layout can be called without a preceding compose; consume layout-only
        // invalidations here so measure sees the dirty path directly.
        self.consume_layout_pending();
        // A placement-only invalidation marks the node itself: its size is unchanged, so no
        // ancestor is dirtied. A key the reuse index cannot resolve falls back to the ordinary
        // measurement path.
        let mut direct_place_targets: Option<Vec<usize>> = None;
        let mut place_dirty_fell_back = false;
        if !self.place_dirty_keys.is_empty() {
            let can_try_direct_place = self.layout_valid
                && root_direction_is_current
                && self.last_layout_constraints == Some(root_constraints)
                && self.layout_dirty_keys.is_empty()
                && !self.arena.layout_dirty_full
                && self.arena.layout_dirty_nodes.is_empty()
                && !self.arena.dirty_bubble_full
                && self.arena.dirty_nodes.is_empty()
                && self.arena.root.is_some_and(|root| {
                    !self.arena.nodes[root].dirty && !self.arena.nodes[root].layout_dirty
                });
            let mut direct_ok = can_try_direct_place;
            let mut resolved_targets = Vec::new();
            let place_keys: Vec<u64> = self.place_dirty_keys.iter().copied().collect();
            for key in place_keys {
                match self
                    .prev_node_by_key
                    .get(&key)
                    .and_then(|handle| handle.resolve_slot(&self.arena.nodes, key))
                {
                    Some(idx) => {
                        self.arena.nodes[idx].place_dirty = true;
                        let Some(root_idx) = self.arena.root else {
                            self.layout_dirty_keys.insert(key);
                            direct_ok = false;
                            continue;
                        };
                        if direct_ok
                            && crate::layout::node::can_replay_place_only(&self.arena.nodes[idx])
                            && (idx == root_idx || self.is_linked_under_root(root_idx, idx))
                        {
                            resolved_targets.push(idx);
                        } else {
                            direct_ok = false;
                            place_dirty_fell_back = true;
                            if idx != root_idx
                                && !self.mark_place_dirty_ancestors(root_idx, idx)
                            {
                                self.layout_dirty_keys.insert(key);
                            }
                        }
                    }
                    None => {
                        direct_ok = false;
                        place_dirty_fell_back = true;
                        self.layout_dirty_keys.insert(key);
                    }
                }
            }
            if !direct_ok && !resolved_targets.is_empty() {
                if let Some(root_idx) = self.arena.root {
                    for idx in resolved_targets {
                        if idx != root_idx
                            && !self.mark_place_dirty_ancestors(root_idx, idx)
                        {
                            let key = self.arena.nodes[idx].slot_key;
                            self.layout_dirty_keys.insert(key);
                        }
                    }
                }
            } else if direct_ok && !resolved_targets.is_empty() {
                direct_place_targets = Some(resolved_targets);
            }
            self.place_dirty_keys.clear();
        }
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::ConsumeInvalidation);
        // The transaction cleared stale marks. Propagate current invalidations to ancestors.
        let mut relayout_boundary_targets: Option<Vec<usize>> = None;
        if let Some(root_idx) = self.arena.root
            && !self.layout_dirty_keys.is_empty()
        {
            let can_try_boundary = self.layout_valid
                && self.last_layout_constraints == Some(root_constraints)
                && direct_place_targets.is_none()
                && !place_dirty_fell_back
                && !self.arena.dirty_bubble_full
                && self.arena.dirty_nodes.is_empty()
                && !self.arena.nodes[root_idx].dirty
                && !self.arena.nodes[root_idx].layout_dirty;
            #[cfg(feature = "bench-internals")]
            let slow_keys = self.bench_dirty_std_hasher.then(|| {
                self.layout_dirty_keys.iter().copied().collect::<std::collections::HashSet<u64>>()
            });
            #[cfg(feature = "bench-internals")]
            if let Some(slow_keys) = &slow_keys {
                self.arena.layout_dirty_full = true;
                crate::layout::node::apply_layout_dirty_std(
                    &mut self.arena.nodes,
                    root_idx,
                    slow_keys,
                );
            } else if can_try_boundary {
                match self.propagate_layout_dirty_to_boundaries(root_idx) {
                    Some(targets) => relayout_boundary_targets = Some(targets),
                    None => {
                        if !self.propagate_layout_dirty_up_parents(root_idx) {
                            self.arena.layout_dirty_full = true;
                            crate::layout::node::apply_layout_dirty(
                                &mut self.arena.nodes,
                                root_idx,
                                &self.layout_dirty_keys,
                            );
                        }
                    }
                }
            } else if !self.propagate_layout_dirty_up_parents(root_idx) {
                self.arena.layout_dirty_full = true;
                crate::layout::node::apply_layout_dirty(
                    &mut self.arena.nodes,
                    root_idx,
                    &self.layout_dirty_keys,
                );
            }
            #[cfg(not(feature = "bench-internals"))]
            {
                if can_try_boundary {
                    match self.propagate_layout_dirty_to_boundaries(root_idx) {
                        Some(targets) => relayout_boundary_targets = Some(targets),
                        None => {
                            if !self.propagate_layout_dirty_up_parents(root_idx) {
                                self.arena.layout_dirty_full = true;
                                crate::layout::node::apply_layout_dirty(
                                    &mut self.arena.nodes,
                                    root_idx,
                                    &self.layout_dirty_keys,
                                );
                            }
                        }
                    }
                } else if !self.propagate_layout_dirty_up_parents(root_idx) {
                    self.arena.layout_dirty_full = true;
                    crate::layout::node::apply_layout_dirty(
                        &mut self.arena.nodes,
                        root_idx,
                        &self.layout_dirty_keys,
                    );
                }
            }
        }
        self.layout_dirty_keys.clear();
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::PropagateInvalidation);
        // Materialization happens only at the end of compose (full separation: the tree is built as soon as composition completes) — layout only measures.
        // Calling layout alone (no compose) leaves the tree empty — measure is a no-op (harmless)
        // Begin layout-phase dependency recording (State::get in measure → two-phase routing)
        let mut dependency_frame = crate::runtime::state::begin_layout_deps_with_queue(
            Arc::downgrade(&self.pending_states),
        );
        begin_layout_measure_tracking();
        crate::runtime::composer::begin_place_only_tracking();
        // A failed previous pass may have left place reads behind; this pass starts from a clean list.
        let _ = crate::runtime::state::take_place_deps();
        // Subcomposing policies park their compositions while measuring; adopt them right after the
        // tree is measured and BEFORE the reuse index is rebuilt — an adopted subtree has to be in
        // that index, or the next frame's reuse path never sees it.
        self.subcompositions.clear();
        let _layout_host = crate::layout::subcompose::LayoutHostGuard::arm(self);
        if let Some(root_idx) = self.arena.root {
            let mut direct_place_done = false;
            if let Some(targets) = direct_place_targets {
                let mut fallback = false;
                for (pos, &idx) in targets.iter().enumerate() {
                    let lines_changed = crate::layout::node::replay_place_only_node(
                        &mut self.arena.nodes,
                        &self.arena.policies,
                        idx,
                    );
                    if lines_changed && idx != root_idx {
                        self.arena.mark_layout_dirty_at(idx);
                        let _ = self.mark_place_dirty_ancestors(root_idx, idx);
                        for &rest in &targets[pos + 1..] {
                            if rest != root_idx {
                                let _ = self.mark_place_dirty_ancestors(root_idx, rest);
                            }
                        }
                        fallback = true;
                        break;
                    }
                }
                direct_place_done = !fallback;
            }
            if !direct_place_done {
                let mut boundary_done = false;
                if let Some(targets) = relayout_boundary_targets {
                    let mut fallback = false;
                    for (pos, &b) in targets.iter().enumerate() {
                        if !self.arena.nodes[b].layout_dirty && !self.arena.nodes[b].dirty {
                            continue;
                        }
                        let Some(boundary_c) = self.arena.nodes[b].cached_constraints else {
                            let _ = self.mark_place_dirty_ancestors(root_idx, b);
                            for &rest in &targets[pos + 1..] {
                                let _ = self.mark_place_dirty_ancestors(root_idx, rest);
                            }
                            fallback = true;
                            break;
                        };
                        let prev_size = self.arena.nodes[b].measured_size;
                        let prev_lines = if self.arena.nodes[b].alignment_lines.is_empty() {
                            Vec::new()
                        } else {
                            self.arena.nodes[b].alignment_lines.clone()
                        };
                        let (new_size, _placements) = crate::layout::measure_node(
                            &mut self.arena.nodes,
                            &self.arena.policies,
                            b,
                            boundary_c,
                        );
                        if new_size != prev_size
                            || self.arena.nodes[b].alignment_lines != prev_lines
                        {
                            self.arena.mark_layout_dirty_at(b);
                            let _ = self.mark_place_dirty_ancestors(root_idx, b);
                            for &rest in &targets[pos + 1..] {
                                let _ = self.mark_place_dirty_ancestors(root_idx, rest);
                            }
                            fallback = true;
                            break;
                        }
                    }
                    boundary_done = !fallback;
                }
                if !boundary_done {
                    let (_size, _placements) = crate::layout::measure_node(
                        &mut self.arena.nodes,
                        &self.arena.policies,
                        root_idx,
                        root_constraints,
                    );
                    #[cfg(feature = "bench-internals")]
                    profile.mark(crate::layout::node::LayoutPhase::MeasurePlace);
                    crate::runtime::composer::record_geometry_preimage_for(
                        self.arena.arena_id,
                        &self.arena.nodes,
                        root_idx,
                    );
                    self.arena.nodes[root_idx].measured_size = _size;
                } else {
                    #[cfg(feature = "bench-internals")]
                    profile.mark(crate::layout::node::LayoutPhase::MeasurePlace);
                }
                let parked = std::mem::take(&mut self.subcompositions);
                crate::layout::subcompose::adopt_parked(
                    &mut self.arena,
                    &mut self.reused_nodes,
                    parked,
                    &mut self.subcomposition_cache,
                );
                #[cfg(feature = "bench-internals")]
                profile.mark(crate::layout::node::LayoutPhase::Adoption);
                // Phase D: rebuild the slot_key → node index map (for next frame's start_node reuse) +
                // dirty bubbling. The walk is a pure function of the tree shape and of which nodes are
                // dirty, so a pass in which neither moved reproduces the map it already holds — and that
                // is the common incremental frame (49 µs of the walk's 77 µs is key insertion).
                let (structure, dirty) = self.arena.change_epochs();
                let mut rebuild = structure != self.index_structure_epoch;
                #[cfg(feature = "bench-internals")]
                let rebuild = {
                    let forced = self.bench_force_index_rebuild;
                    rebuild || forced
                };
                if rebuild {
                    // Hand the old map to the transaction so a rollback can put it back; taking it also
                    // empties the composer's slot, which is what the rebuild wants.
                    layout_transaction.capture_reuse_index(std::mem::take(&mut self.prev_node_by_key));
                    #[cfg(feature = "bench-internals")]
                    profile.mark(crate::layout::node::LayoutPhase::IndexClear);
                    crate::runtime::materialize::collect_layout_index(
                        &mut self.arena,
                        root_idx,
                        &mut self.prev_node_by_key,
                    );
                    self.arena.dirty_nodes.clear();
                    self.arena.dirty_bubble_full = false;
                    self.index_structure_epoch = structure;
                    self.index_dirty_epoch = dirty;
                    #[cfg(feature = "bench-internals")]
                    profile.mark(crate::layout::node::LayoutPhase::IndexWalk);
                } else if dirty != self.index_dirty_epoch {
                    // The shape is the same, so the map still describes the tree; only the parent chain of
                    // the newly dirty nodes has to be refreshed.
                    if self.arena.dirty_bubble_full || !self.propagate_dirty_up_parents(root_idx) {
                        crate::runtime::materialize::collect_layout_bubble(&mut self.arena.nodes, root_idx);
                    }
                    self.arena.dirty_nodes.clear();
                    self.arena.dirty_bubble_full = false;
                    self.index_dirty_epoch = dirty;
                    #[cfg(test)]
                    INDEX_BUBBLES.with(|count| count.set(count.get() + 1));
                    #[cfg(feature = "bench-internals")]
                    profile.mark(crate::layout::node::LayoutPhase::IndexWalk);
                }
                // Test-only: the check rebuilds the map it just kept, which would hide the very saving a
                // benchmark pass is trying to measure.
                #[cfg(test)]
                if !rebuild {
                    INDEX_SKIPS.with(|count| count.set(count.get() + 1));
                    self.debug_assert_reuse_index(root_idx);
                }
            } else {
                #[cfg(feature = "bench-internals")]
                profile.mark(crate::layout::node::LayoutPhase::MeasurePlace);
            }
        } else {
            self.subcompositions.clear();
            // No root means every old layout dependency is stale.
            layout_transaction.capture_reuse_index(std::mem::take(&mut self.prev_node_by_key));
            // Force the next real pass to rebuild rather than trust a map that described this tree.
            self.index_structure_epoch = 0;
            self.index_dirty_epoch = 0;
            #[cfg(feature = "bench-internals")]
            profile.mark(crate::layout::node::LayoutPhase::IndexClear);
            #[cfg(feature = "bench-internals")]
            profile.mark(crate::layout::node::LayoutPhase::IndexWalk);
        }

        // Measurement reads and placement reads stay in separate forward graphs. The reverse
        // `layout_deps` table is their union until a placement-only path exists.
        let recorded = crate::runtime::state::take_deps();
        let place_recorded = crate::runtime::state::take_place_deps();
        let measured_keys = take_layout_measure_keys();
        let placed_only_keys = crate::runtime::composer::take_place_only_keys();
        // A Composer with no root has no live layout readers. Clear the forward
        // graph before rebuilding the reverse index so direct layout() calls
        // cannot retain subscriptions after the tree disappeared.
        if self.arena.root.is_none() {
            let keys: Vec<u64> = self.layout_slot_reads.keys().copied().collect();
            for slot_key in keys {
                self.set_layout_slot_read(slot_key, None);
            }
            let place_keys: Vec<u64> = self.place_slot_reads.keys().copied().collect();
            for slot_key in place_keys {
                self.set_place_slot_read(slot_key, None);
            }
            layout_transaction.capture_layout_deps(&self.layout_deps);
            layout_transaction.capture_place_deps(&self.place_deps);
            self.layout_deps.clear();
            self.place_deps.clear();
        }
        let mut place_reads_by_slot: crate::layout::node::SlotKeyMap<HashSet<StateId>> =
            crate::layout::node::SlotKeyMap::default();
        for (signal, slot_key) in &place_recorded {
            place_reads_by_slot
                .entry(*slot_key)
                .or_default()
                .insert(signal.id());
            self.layout_signal_handles
                .entry(signal.id())
                .or_insert_with(|| signal.clone());
        }
        let mut reads_by_slot: crate::layout::node::SlotKeyMap<HashSet<StateId>> =
            crate::layout::node::SlotKeyMap::default();
        for (signal, slot_key) in &recorded {
            reads_by_slot
                .entry(*slot_key)
                .or_default()
                .insert(signal.id());
            self.layout_signal_handles
                .entry(signal.id())
                .or_insert_with(|| signal.clone());
        }
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::DepsRecord);

        // Replace only slots that actually ran measure. A cached slot is absent
        // from measured_keys and therefore keeps its last successful reads.
        //
        // As in `reconcile_compose_deps`, the reverse index below is a pure function of this forward
        // one, so it is only rebuilt when something here actually moved: a layout in which every node
        // folded (nothing measured, nothing read) then costs a few map lookups instead of a graph
        // rebuild. `cleanup_signal_subscriptions` still runs every frame — it is the one place that
        // prunes both graphs' subscriptions, and it runs with their union.
        let mut changed = false;
        let mut place_changed = false;
        for slot_key in measured_keys {
            let new_set = match reads_by_slot.remove(&slot_key) {
                Some(reads) if !reads.is_empty() => Some(reads),
                _ => None,
            };
            let same = match (self.layout_slot_reads.get(&slot_key), new_set.as_ref()) {
                (None, None) => true,
                (Some(old), Some(new)) => old == new,
                _ => false,
            };
            changed |= !same;
            self.set_layout_slot_read(slot_key, new_set);
            let new_place = place_reads_by_slot
                .remove(&slot_key)
                .filter(|reads| !reads.is_empty());
            if self.place_slot_reads.get(&slot_key) != new_place.as_ref() {
                place_changed = true;
                self.set_place_slot_read(slot_key, new_place);
            }
        }
        // Slots that replayed `place` from their recipe replace only their placement reads.
        for slot_key in placed_only_keys {
            let new_place = place_reads_by_slot
                .remove(&slot_key)
                .filter(|reads| !reads.is_empty());
            if self.place_slot_reads.get(&slot_key) != new_place.as_ref() {
                place_changed = true;
                self.set_place_slot_read(slot_key, new_place);
            }
        }
        // Compose confirmed removals before rebuilding the reverse index so a
        // dead slot cannot reappear from an old forward edge.
        // Taken rather than iterated: the writes below need `&mut self`, and the set is cleared at
        // this exact point anyway.
        for slot_key in std::mem::take(&mut self.removed_slot_keys) {
            changed |= self.set_layout_slot_read(slot_key, None);
            if self.place_slot_reads.contains_key(&slot_key) {
                place_changed = true;
                self.set_place_slot_read(slot_key, None);
            }
            self.layout_dirty_keys.remove(&slot_key);
        }

        if changed {
            layout_transaction.capture_layout_deps(&self.layout_deps);
            self.rebuild_layout_reverse_deps();
        }
        if place_changed {
            layout_transaction.capture_place_deps(&self.place_deps);
            self.rebuild_place_reverse_deps();
        }
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::DepsApply);
        // Only a frame whose dependency graph moved can leave a subscription the graph does not
        // hold: a frame that changed nothing leaves the queue's signal set equal to the live set.
        // A failed frame is restored by its dependency-frame guard, a rootless pass clears the
        // graph wholesale, and reads recorded for a slot that never measured are dropped below —
        // that last case is the one a leftover read set reports.
        let graph_moved =
            changed || place_changed || !reads_by_slot.is_empty() || self.arena.root.is_none();
        #[cfg(feature = "bench-internals")]
        let graph_moved = graph_moved || self.bench_cleanup_every_frame;

        // Selection registration lives on the nodes, not in composition: a text that Skips never
        // re-registers, so the table can only be ordered/pruned from the tree. Do it here, after the
        // walk, where every live node is known and document order is the arena's child order.
        self.reindex_selection_registrars();
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::SelectionReindex);

        if graph_moved {
            self.cleanup_signal_subscriptions(None);
        }
        self.debug_assert_dependency_graphs();
        self.pending_states.drain_matching(|id| {
            !self.slot_deps.contains_key(&id)
                && !self.layout_deps.contains_key(&id)
                && !self.place_deps.contains_key(&id)
        });
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::SubscriptionCleanup);
        // Normal layout completion restores the outer dependency frame. A panic
        // before this point drops the guard and rolls back partial subscriptions.
        dependency_frame.commit();
        layout_transaction.commit();
        // The pass succeeded, so the pre-image log is dead; a later frame must not replay it.
        self.layout_slot_reads_undo.clear();
        self.place_slot_reads_undo.clear();
        self.subcomposition_removed.clear();
        self.prune_subcomposition_cache();
        #[cfg(feature = "bench-internals")]
        profile.mark(crate::layout::node::LayoutPhase::Commit);
        self.dispatch_layout_callbacks();
        // Merge any labels staged on this composer during a successful layout. A nested
        // subcomposition owns its own label registry.
        self.publish_layout_labels();
        self.layout_valid = true;
        self.last_layout_constraints = Some(root_constraints);
        self.last_layout_origin = Some(self.screen_origin);
        #[cfg(feature = "bench-internals")]
        {
            profile.mark(crate::layout::node::LayoutPhase::Callbacks);
            self.last_layout_profile = profile.finish(self.arena.nodes.len());
        }
    }

    /// Rebuild every selection registrar's offset table from the layout tree, in READING order.
    ///
    /// A text leaf carries the registrar it registered into (`LayoutNode::registrar`), so the walk
    /// sees exactly the live text nodes of each container — skipped ones included, removed ones
    /// absent.
    ///
    /// The order is geometric, not the tree's: Compose sorts its selectables by position
    /// (`SelectionRegistrarImpl.sort`), because tree order and reading order disagree the moment a
    /// layout puts two rows side by side — a `Row` of two `Column`s is A1 A2 B1 B2 in the tree and
    /// A1 B1 A2 B2 on screen, and a select-all stitched in tree order copies the wrong text
    /// (measured: the container answered "A1A2B1B2").
    ///
    /// `in_row` implements Compose's heuristic: two boxes are in a row when they overlap vertically
    /// by at least half of either height and overlap horizontally by less than half of both widths.
    fn reindex_selection_registrars(&mut self) {
        let Some(root) = self.arena.root else { return };
        // Cheap guard: most trees have no selection at all, and the walk allocates per registrar.
        //
        // It cannot simply return, though: "no node carries a registrar" is also what a container
        // whose last selectable text just became unselectable looks like (DisableSelection turning
        // on), and that container still holds the segments this walk is supposed to drop. Measured
        // before this: the text stopped registering, the node's registrar was cleared, and the
        // container still answered `total_text_len() == 4`.
        if self.arena.registrar_nodes.is_empty() {
            // Only the registrars THIS composer saw: a thread-wide sweep emptied every other
            // window's table (measured: 11 runs -> 0, selection Some -> None, when a second window
            // with no selectable text laid out).
            for reg in std::mem::take(&mut self.known_registrars) {
                reg.reindex(&[]);
            }
            return;
        }
        /// A registered text with the box it occupies in window space.
        struct Placed {
            slot_key: u64,
            left: f32,
            top: f32,
            right: f32,
            bottom: f32,
        }
        fn in_row(a: &Placed, b: &Placed) -> bool {
            let vertical = (a.bottom.min(b.bottom) - a.top.max(b.top)).max(0.0);
            let horizontal = (a.right.min(b.right) - a.left.max(b.left)).max(0.0);
            let (h_a, h_b) = (a.bottom - a.top, b.bottom - b.top);
            let (w_a, w_b) = (a.right - a.left, b.right - b.left);
            (vertical >= h_a * 0.5 || vertical >= h_b * 0.5)
                && horizontal < w_a * 0.5
                && horizontal < w_b * 0.5
        }

        let mut groups: Vec<(crate::text::selection::SelectionRegistrar, Vec<Placed>)> = Vec::new();
        // The stack carries the accumulated window origin, so a placement is known without a second
        // walk (and the scroll offset has to come off on the way down, exactly as hit testing does).
        let mut stack: Vec<(usize, f32, f32)> = vec![(root, 0.0, 0.0)];
        while let Some((idx, origin_x, origin_y)) = stack.pop() {
            let node = &self.arena.nodes[idx];
            let left = origin_x + node.position.x;
            let top = origin_y + node.position.y;
            if let Some(reg) = node.registrar.borrow().as_ref() {
                let placed = Placed {
                    slot_key: node.slot_key,
                    left,
                    top,
                    right: left + node.measured_size.width,
                    bottom: top + node.measured_size.height,
                };
                match groups.iter_mut().find(|(r, _)| r.is_same(reg)) {
                    Some((_, placed_list)) => placed_list.push(placed),
                    None => groups.push((reg.clone(), vec![placed])),
                }
            }
            let (scroll_x, scroll_y) = crate::layout::node::scroll_offset_for_node(node);
            let (child_x, child_y) = (left - scroll_x, top - scroll_y);
            if let Some(sub) = node.subcomposed_child {
                stack.push((sub, child_x, child_y));
            }
            for &child in node.children.iter().rev() {
                stack.push((child, child_x, child_y));
            }
        }
        self.known_registrars = groups.iter().map(|(r, _)| r.clone()).collect();
        for (reg, mut placed) in groups {
            placed.sort_by(|a, b| {
                // Reading order: side by side compares x, otherwise y (Compose's `sort`).
                let (ka, kb) = if in_row(a, b) {
                    (a.left, b.left)
                } else {
                    (a.top, b.top)
                };
                ka.total_cmp(&kb)
            });
            let slots: Vec<u64> = placed.into_iter().map(|p| p.slot_key).collect();
            reg.reindex(&slots);
        }
    }

    /// Clear every selection that belongs to THIS composer — a press inside it ends them.
    ///
    /// The press cannot read the registrar off the node it hit (a press on padding, a Spacer or a
    /// Button carries none — that is why the sweep exists), but it must stay inside this tree: a
    /// thread-wide sweep also cleared windows the press never touched (measured: a press in window B
    /// turned window A's `Some("hello")` into `None`).
    pub(crate) fn clear_open_selections(&self) {
        let mut seen: Vec<crate::text::selection::SelectionRegistrar> = Vec::new();
        for node in self.arena.nodes.iter() {
            let Some(reg) = node.registrar.borrow().as_ref().cloned() else {
                continue;
            };
            if !seen.iter().any(|s| s.is_same(&reg)) {
                seen.push(reg);
            }
        }
        for reg in seen {
            reg.clear_selection();
        }
    }

    /// Fire the position callbacks whose box changed this pass, then serve bring-into-view requests.
    ///
    /// Runs AFTER the dependency frame and the layout transaction commit, so a callback that writes a
    /// State schedules the next frame instead of being recorded as a layout dependency.
    fn dispatch_layout_callbacks(&mut self) {
        let Some(root) = self.arena.root else { return };
        // Cheap guard: most trees use neither feature, and the guarded work is a full tree walk.
        let has_positions = !self.arena.position_callback_nodes.is_empty();
        if has_positions {
            // The collector starts at this composer's origin, so its change gate stores WINDOW-space
            // boxes: an overlay layer whose origin moves re-fires the callback instead of reporting
            // local coordinates until its own box changes.
            let (placed, global) = crate::layout::node::collect_position_callbacks(
                &mut self.arena.nodes,
                root,
                self.screen_origin,
            );
            for (callback, position) in placed {
                callback(position);
            }
            for (callback, position) in global {
                callback(position);
            }
        }
        let has_requests = !self.arena.bring_into_view_nodes.is_empty();
        if has_requests {
            #[cfg(feature = "bench-internals")]
            if self.bench_relocation_clone_children {
                crate::layout::relocation::process_bring_into_view_clone_children(
                    &mut self.arena.nodes,
                    root,
                );
            } else {
                crate::layout::relocation::process_bring_into_view(&mut self.arena.nodes, root);
            }
            #[cfg(not(feature = "bench-internals"))]
            crate::layout::relocation::process_bring_into_view(&mut self.arena.nodes, root);
        }
    }

    /// The index of the node carrying `Modifier::layout_id(id)`, if there is one.
    pub fn find_by_layout_id(&self, id: &str) -> Option<usize> {
        self.arena
            .nodes
            .iter()
            .position(|node| node.modifier.layout_id_value() == Some(id))
    }

    /// Requests recomposition (triggered by a State change).
    pub fn request_recomposition(&mut self, _key: u64) {
        self.needs_recomposition = true;
    }

    /// Re-run the WHOLE content on the next pass: the root scope and every group under it are marked
    /// dirty, so nested groups enter regardless of their (unchanged) parameters.
    ///
    /// This is what a caller recomposing means for a subcomposition it owns — an overlay's composer is
    /// a separate one, so nothing inside it can see that the caller produced a NEW content closure, and
    /// a group re-enters only for state it read or parameters it declared. Without this, overlay content
    /// built from a value the caller captured (a filtered list, a formatted string) keeps the first
    /// closure's value — measured on `search_bar_demo`, whose docked dropdown and fullscreen panel both
    /// stayed on their first rows while the input field updated. Marking only the root is not enough:
    /// the caller's lambda usually sits inside wrapper groups of its own, which declare nothing.
    ///
    /// Cost: that pass re-runs the content subtree (remembered state survives, `LazyColumn` items are
    /// recomposed by key), so a caller should re-register an overlay when its inputs changed rather
    /// than unconditionally every frame.
    pub fn mark_content_dirty(&mut self) {
        self.needs_recomposition = true;
        SlotTable::mark_dirty_subtree(&mut self.slot_table.root_slot);
    }

    /// Mark every slot INSIDE the current composition position dirty, leaving the slot we are in alone.
    ///
    /// This is the CompositionLocal companion. A local is a stack, and a reader only picks a new value
    /// up when its own group runs again — so a provider whose value changed has to dirty the readers it
    /// is about to wrap, or a group that declared nothing about itself keeps what it composed with.
    /// Marking the position's children (not the position itself) keeps the enclosing group's own Skip
    /// decision out of it: it re-enters next frame only if something else asks it to.
    pub(crate) fn mark_inner_slots_dirty(&mut self) {
        let slot = self.slot_table.current_slot();
        for child in &mut slot.children {
            SlotTable::mark_dirty_subtree(child);
        }
    }

    fn has_pending_compose_states(&self) -> bool {
        let compose_ids: HashSet<StateId> = self.slot_deps.keys().copied().collect();
        self.pending_states
            .pending_ids()
            .into_iter()
            .any(|id| compose_ids.contains(&id))
    }

    /// Move layout-only invalidations into layout_dirty_keys without consuming
    /// an ID that also requires composition. This makes direct layout() calls
    /// correct while preserving a mixed compose/layout notification for compose().
    /// Mark the layout-dirty ancestors of every dirty key by following `parent_slot_key` up to the
    /// root, resolving each key through the reuse index. Returns false when a key or one of its
    /// parents cannot be resolved to a node of the current tree (a fresh node the index does not
    /// know yet, a detached subtree); the caller then runs the full walk, which is idempotent over
    /// whatever this pass already marked.
    /// Propagates `layout_dirty_keys` only up to the nearest strict-descendant conservative
    /// relayout boundary (`b != root_idx`). Returns `None` if any key cannot resolve, reaches
    /// `root_idx` without encountering a boundary, or hits a broken parent link — in which case
    /// the caller falls back to propagating all the way to `root_idx`.
    fn propagate_layout_dirty_to_boundaries(&mut self, root_idx: usize) -> Option<Vec<usize>> {
        let keys: Vec<u64> = self.layout_dirty_keys.iter().copied().collect();
        let mut chains: Vec<Vec<usize>> = Vec::with_capacity(keys.len());
        let mut boundaries: Vec<usize> = Vec::new();
        for key in keys {
            let mut idx = self
                .prev_node_by_key
                .get(&key)
                .and_then(|handle| handle.resolve_slot(&self.arena.nodes, key))?;
            let mut chain = Vec::new();
            loop {
                if idx == root_idx {
                    return None;
                }
                chain.push(idx);
                if crate::layout::node::can_be_relayout_boundary(&self.arena.nodes[idx]) {
                    if !boundaries.contains(&idx) {
                        boundaries.push(idx);
                    }
                    break;
                }
                let parent_key = self.arena.nodes[idx].parent_slot_key?;
                let parent_idx = self
                    .prev_node_by_key
                    .get(&parent_key)
                    .and_then(|handle| handle.resolve_slot(&self.arena.nodes, parent_key))?;
                if parent_idx == idx || !self.arena.nodes[parent_idx].children.contains(&idx) {
                    return None;
                }
                idx = parent_idx;
            }
            chains.push(chain);
        }
        for chain in chains {
            for idx in chain {
                self.arena.mark_layout_dirty_at(idx);
            }
        }
        if boundaries.is_empty() {
            None
        } else {
            Some(boundaries)
        }
    }

    fn propagate_layout_dirty_up_parents(&mut self, root_idx: usize) -> bool {
        let keys: Vec<u64> = self.layout_dirty_keys.iter().copied().collect();
        for key in keys {
            let Some(mut idx) = self
                .prev_node_by_key
                .get(&key)
                .and_then(|handle| handle.resolve_slot(&self.arena.nodes, key))
            else {
                return false;
            };
            loop {
                self.arena.mark_layout_dirty_at(idx);
                if idx == root_idx {
                    break;
                }
                let Some(parent_key) = self.arena.nodes[idx].parent_slot_key else {
                    return false;
                };
                let Some(parent_idx) = self
                    .prev_node_by_key
                    .get(&parent_key)
                    .and_then(|handle| handle.resolve_slot(&self.arena.nodes, parent_key))
                else {
                    return false;
                };
                // A slot key can be reassigned (a node keeps its index but moves to a new key),
                // which would leave `parent_slot_key` pointing at whoever holds the old key now.
                // Only the node whose child list contains this index is the real parent.
                if parent_idx == idx || !self.arena.nodes[parent_idx].children.contains(&idx) {
                    return false;
                }
                idx = parent_idx;
            }
        }
        true
    }

    /// Marks the ancestors of a placement-only dirty node layout-dirty so the measure walk
    /// descends to it (the node itself keeps `place_dirty`, without a measure flag). Returns false
    /// when a parent link cannot be resolved, in which case the caller falls back to the ordinary
    /// invalidation path.
    fn is_linked_under_root(&self, root_idx: usize, idx: usize) -> bool {
        let mut cur = idx;
        loop {
            if cur == root_idx {
                return true;
            }
            let Some(parent_key) = self.arena.nodes[cur].parent_slot_key else {
                return false;
            };
            let Some(parent_idx) = self
                .prev_node_by_key
                .get(&parent_key)
                .and_then(|handle| handle.resolve_slot(&self.arena.nodes, parent_key))
            else {
                return false;
            };
            if parent_idx == cur || !self.arena.nodes[parent_idx].children.contains(&cur) {
                return false;
            }
            cur = parent_idx;
        }
    }

    fn mark_place_dirty_ancestors(&mut self, root_idx: usize, idx: usize) -> bool {
        let mut cur = idx;
        loop {
            if cur == root_idx {
                return true;
            }
            let Some(parent_key) = self.arena.nodes[cur].parent_slot_key else {
                return false;
            };
            let Some(parent_idx) = self
                .prev_node_by_key
                .get(&parent_key)
                .and_then(|handle| handle.resolve_slot(&self.arena.nodes, parent_key))
            else {
                return false;
            };
            if parent_idx == cur || !self.arena.nodes[parent_idx].children.contains(&cur) {
                return false;
            }
            self.arena.mark_layout_dirty_at(parent_idx);
            cur = parent_idx;
        }
    }

    /// Propagate `dirty = true` from nodes recorded in `arena.dirty_nodes` up to `root_idx`
    /// using `prev_node_by_key` parent links, avoiding a full-tree `collect_layout_bubble` walk.
    /// Returns `false` when any link cannot be resolved so the caller falls back cleanly.
    pub(super) fn propagate_dirty_up_parents(&mut self, root_idx: usize) -> bool {
        if self.arena.dirty_nodes.is_empty() {
            return false;
        }
        let seeds = std::mem::take(&mut self.arena.dirty_nodes);
        for idx in seeds {
            if idx >= self.arena.nodes.len() {
                return false;
            }
            if !self.arena.nodes[idx].dirty {
                continue;
            }
            let mut cur = idx;
            while cur != root_idx {
                let Some(parent_key) = self.arena.nodes[cur].parent_slot_key else {
                    return false;
                };
                let Some(parent_idx) = self
                    .prev_node_by_key
                    .get(&parent_key)
                    .and_then(|handle| handle.resolve_slot(&self.arena.nodes, parent_key))
                else {
                    return false;
                };
                if parent_idx == cur || !self.arena.nodes[parent_idx].children.contains(&cur) {
                    return false;
                }
                if self.arena.nodes[parent_idx].dirty {
                    break;
                }
                self.arena.nodes[parent_idx].dirty = true;
                cur = parent_idx;
            }
        }
        true
    }

    pub(super) fn consume_layout_pending(&mut self) {
        let layout_pending = self.pending_states.drain_non_compose_collect_layout(
            |state_id| self.slot_deps.contains_key(state_id),
            |state_id| {
                self.layout_deps.contains_key(state_id) || self.place_deps.contains_key(state_id)
            },
        );
        for state_id in layout_pending {
            if let Some(keys) = self.layout_deps.get(&state_id) {
                for &key in keys {
                    self.layout_dirty_keys.insert(key);
                    self.place_dirty_keys.remove(&key);
                }
            }
            if let Some(keys) = self.place_deps.get(&state_id) {
                for &key in keys {
                    if !self.layout_dirty_keys.contains(&key)
                        && !self.layout_slot_reads.get(&key).is_some_and(|r| r.contains(&state_id))
                    {
                        self.place_dirty_keys.insert(key);
                    }
                }
            }
        }
    }

    /// Whether there are pending state changes
    pub fn has_pending_states(&self) -> bool {
        !self.pending_states.is_empty()
    }

    /// Takes the top-level overlays registered this frame (call after compose — clears the collection)
    pub fn take_overlays(&mut self) -> Vec<crate::overlay::OverlayDesc> {
        std::mem::take(&mut self.overlays)
    }

    /// The current composition node's slot_key (used for overlay anchors)
    pub fn active_slot_key(&self) -> u64 {
        self.slot_table.active_slot_key()
    }

    /// Recomposition count (vsync research — compose calls within a single render)
    pub fn compose_count(&self) -> u64 {
        self.compose_count
    }

    /// Number of States awaiting consumption (vsync research — the pending backlog at render time)
    pub fn pending_state_count(&self) -> usize {
        self.pending_states.len()
    }

    /// Retain registrations owned by skipped scopes; entered scopes must stage their latest reader.
    fn publish_composed_labels(
        &mut self,
        live: &crate::layout::node::SlotKeySet,
        entered: &crate::layout::node::SlotKeySet,
    ) {
        self.independent_labels
            .retain(|key, _| live.contains(key) && !entered.contains(key));
        let staged = std::mem::take(&mut self.pending_labels);
        for label in staged
            .into_iter()
            .filter(|label| live.contains(&label.scope_key))
        {
            self.independent_labels.insert(
                label.scope_key,
                IndependentLabel {
                    node_key: label.node_key,
                    value: label.value,
                    read: label.read,
                },
            );
        }
    }

    /// Merge labels staged by this composer during layout after the layout transaction commits.
    fn publish_layout_labels(&mut self) {
        for label in std::mem::take(&mut self.pending_labels) {
            self.independent_labels.insert(
                label.scope_key,
                IndependentLabel {
                    node_key: label.node_key,
                    value: label.value,
                    read: label.read,
                },
            );
        }
    }

    /// Record a label whose reader can restart without re-entering the root composition.
    pub(super) fn stage_label(
        &mut self,
        scope_key: u64,
        node_key: u64,
        value: String,
        read: Arc<dyn Fn() -> String + Send + Sync>,
    ) {
        self.pending_labels.push(PendingLabel {
            scope_key,
            node_key,
            value,
            read,
        });
    }

    /// Re-run only the readers behind the pending notifications.
    ///
    /// Returns `false`, keeping the batch queued, when anything in it needs a real composition: a
    /// root-level invalidation, a state also read by layout, a scope that is not an independent
    /// label, a node that no longer resolves to the bound leaf, or a modifier that is no longer a
    /// plain label.
    pub(super) fn try_restart_independent_labels(&mut self) -> bool {
        if self.needs_recomposition || !self.pending_recomposition.is_empty() {
            return false;
        }
        if self.independent_labels.is_empty() {
            return false;
        }
        let compose_ids: HashSet<StateId> = self.slot_deps.keys().copied().collect();
        let mut batch = PendingBatchGuard::new(
            self.pending_states.clone(),
            self.pending_states
                .drain_matching(|id| compose_ids.contains(&id)),
        );
        if batch.ids().is_empty() {
            return false;
        }
        // Every reader of every changed state must be an independent label: a container that also
        // read it has output this pass cannot produce.
        let mut scopes: Vec<u64> = Vec::new();
        for &state_id in batch.ids() {
            // Check the drained batch, including notifications that arrived after
            // recompose() last classified the pending layout reads.
            if self.layout_deps.contains_key(&state_id) || self.place_deps.contains_key(&state_id) {
                return false;
            }
            let Some(readers) = self.slot_deps.get(&state_id) else {
                return false;
            };
            for &scope_key in readers {
                if !self.independent_labels.contains_key(&scope_key) {
                    return false;
                }
                if !scopes.contains(&scope_key) {
                    scopes.push(scope_key);
                }
            }
        }
        // Resolve every target before touching the arena, so a stale binding sends the whole
        // batch back instead of leaving half of it patched.
        let mut targets = Vec::with_capacity(scopes.len());
        for &scope_key in &scopes {
            let Some(label) = self.independent_labels.get(&scope_key) else {
                return false;
            };
            let Some(idx) = self.previous_node(label.node_key) else {
                return false;
            };
            if self.arena.nodes[idx]
                .modifier
                .plain_label_content()
                .is_none()
                || self.arena.nodes[idx].registrar.borrow().is_some()
            {
                return false;
            }
            targets.push((scope_key, idx, label.read.clone(), label.value.clone()));
        }

        // §5 owner queue: restart owners in document order (parent before child, stable across
        // runs). `slot_deps` stores readers in a HashSet, so without this the batch would run in an
        // arbitrary order and readers that write state would observe a different sequence per run.
        fn rank_in_document_order(
            nodes: &[crate::layout::node::LayoutNode],
            idx: usize,
            counter: &mut usize,
            wanted: &HashSet<usize>,
            ranks: &mut HashMap<usize, usize>,
        ) {
            if wanted.contains(&idx) {
                ranks.insert(idx, *counter);
            }
            *counter += 1;
            for &child in &nodes[idx].children {
                rank_in_document_order(nodes, child, counter, wanted, ranks);
            }
        }
        let wanted: HashSet<usize> = targets.iter().map(|target| target.1).collect();
        let mut ranks = HashMap::with_capacity(wanted.len());
        if let Some(root) = self.arena.root {
            let mut counter = 0;
            rank_in_document_order(&self.arena.nodes, root, &mut counter, &wanted, &mut ranks);
        }
        // A target the preorder walk did not reach is a stale label: its node is no longer part of
        // the committed tree, so patching it would publish text nobody draws. Send the batch back to
        // the root composition, which rebuilds the tree and the label registry.
        if ranks.len() != wanted.len() {
            return false;
        }
        targets.sort_by_key(|target| ranks[&target.1]);
        let _pass = crate::runtime::state::begin_pass();
        let _runtime_frame = begin_runtime_frame();
        let mut dependency_frame = crate::runtime::state::begin_compose_deps_with_queue(
            Arc::downgrade(&self.pending_states),
        );
        let mut revision_checkpoint = crate::runtime::state::checkpoint_dependency_revisions();
        let previous_slot_key = crate::runtime::composer::active_slot_key();
        // Run every user reader before patching any node: an unwind must leave the whole batch
        // unpublished, not just restore its pending notifications.
        let mut updates = Vec::with_capacity(targets.len());
        for (scope_key, idx, read, old_value) in targets {
            crate::runtime::composer::set_active_slot_key(scope_key);
            let value = read();
            updates.push((scope_key, idx, old_value, value));
        }
        crate::runtime::composer::set_active_slot_key(previous_slot_key);
        // §3.2: a reader whose read crossed a write saw a value that is no longer current. Do not
        // publish it; the write has already queued the state, and the restored batch retries.
        if revision_checkpoint.first_signal_written_since().is_some() {
            return false;
        }
        revision_checkpoint.commit();
        let recorded = crate::runtime::state::take_deps();
        dependency_frame.commit();

        for (scope_key, idx, old_value, value) in updates {
            let mut applied = true;
            if value != old_value {
                let mut patched = None;
                {
                    let node = &mut self.arena.nodes[idx];
                    if let Some(content) = node.modifier.plain_label_content_mut() {
                        *content = value.clone();
                        node.refresh_text_snapshot();
                        patched = Some(node.slot_key);
                    }
                }
                if patched.is_some() {
                    self.arena.mark_dirty_at(idx);
                }
                if let Some(slot_key) = patched {
                    self.layout_dirty_keys.insert(slot_key);
                    self.layout_valid = false;
                } else {
                    applied = false;
                }
            }
            if applied && let Some(label) = self.independent_labels.get_mut(&scope_key) {
                label.value = value;
            }
        }

        // Re-file the reads this pass actually made: a reader that took a different branch reads a
        // different set, and the reverse tables must describe what is live now.
        let mut reads_by_slot = crate::layout::node::SlotKeyMap::<HashSet<StateId>>::default();
        let mut handles: HashMap<StateId, Arc<StateSignal>> = HashMap::new();
        for (signal, slot_key) in recorded {
            handles.entry(signal.id()).or_insert_with(|| signal.clone());
            reads_by_slot
                .entry(slot_key)
                .or_default()
                .insert(signal.id());
        }
        let mut graph_changed = false;
        for &scope_key in &scopes {
            let new_set = reads_by_slot.get(&scope_key).cloned();
            let same = match (self.compose_slot_reads.get(&scope_key), new_set.as_ref()) {
                (None, None) => true,
                (Some(old), Some(new)) => old == new,
                _ => false,
            };
            graph_changed |= !same;
            match new_set {
                Some(set) => {
                    self.compose_slot_reads.insert(scope_key, set);
                }
                None => {
                    self.compose_slot_reads.remove(&scope_key);
                }
            }
        }
        if graph_changed {
            self.rebuild_compose_reverse_deps();
            self.cleanup_signal_subscriptions(None);
        }
        self.signal_handles.extend(handles);
        self.debug_assert_dependency_graphs();
        batch.commit();
        true
    }

    /// Runs the pending recomposition. Returns true when a compose actually ran.
    /// Skips when nothing is pending, keeping the previous frame's layout tree.
    pub fn recompose(&mut self, content: impl FnOnce(&mut ComposeCtx)) -> bool {
        // Resolve layout-only notifications before deciding whether composition
        // is needed. This prevents the app frame loop from spinning on a pending
        // ID that belongs only to layout_deps.
        self.consume_layout_pending();
        let has_pending = self.has_pending_compose_states();
        let will_run =
            self.needs_recomposition || has_pending || !self.pending_recomposition.is_empty();
        #[cfg(debug_assertions)]
        if std::env::var("WINIA_RECOMPOSE_TRACE").is_ok() {
            // Recomposition trigger diagnostics: when it runs/skips + the trigger reason (pending = number of State changes)
            eprintln!(
                "[recompose] pending={} needs={} q={} → {}",
                has_pending,
                self.needs_recomposition,
                self.pending_recomposition.len(),
                if will_run {
                    "COMPOSE"
                } else {
                    "SKIP（无变化）"
                }
            );
        }

        if !will_run {
            return false;
        }

        // A batch that only feeds independent label readers does not need the root composition.
        if self.try_restart_independent_labels() {
            return true;
        }

        // Process the pending-recomposition queue (currently simplified: full recomposition)
        self.pending_recomposition.clear();
        self.needs_recomposition = false;
        self.compose(content);
        true
    }

    /// Test-only: recompose until the pending queue drains, the way a frame does
    /// (`PerWindow::recompose_until_stable`).
    ///
    /// A `CompositionLocal` provider invalidates its readers through the signal its entry carries,
    /// and `compose` drains the pending queue at its START — before any content runs. A `notify`
    /// raised mid-pass therefore lands in the queue and dirties the subscribed scope on the NEXT
    /// pass, never on the pass that discovered the move. The frame path loops for exactly that
    /// reason, so a test that calls `recompose` ONCE and then asserts a reader re-ran is asserting
    /// the same-pass semantics of `mark_subtree_dirty` — the mechanism the signal replaced, and the
    /// one whose imprecision (dirtying a whole subtree because the readers were unknown) is why it
    /// went away. Use this in tests that exercise a provider's invalidation.
    #[cfg(test)]
    pub(crate) fn recompose_to_stable<C>(&mut self, mut content: impl FnMut() -> C) -> bool
    where
        C: FnOnce(&mut ComposeCtx),
    {
        let mut any = false;
        // Bounded like the frame path's own convergence loop: a test that spins is worse than one
        // that reports the tree it settled on.
        for _ in 0..8 {
            let did_compose = self.recompose(content());
            any |= did_compose;
            if !did_compose && !self.has_pending_states() {
                break;
            }
        }
        any
    }
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        if self.compose_transaction.is_some() {
            self.rollback_compose_runtime();
        }
        crate::animation::clear_animations_for_states(
            &self.animation_state_ids.iter().copied().collect::<Vec<_>>(),
        );
        self.pending_states.unsubscribe_all();
    }
}
