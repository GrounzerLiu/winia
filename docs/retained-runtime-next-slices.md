# Retained runtime: next slices and where they attach

Working notes for the open items of [the design](retained-runtime-design.md). Each slice names the
code it touches and how it will be judged. Written in goal round 5.

Progress: round 6 implemented steps 1 and 2 of slice A. `DepMode::Place` exists, a place-mode guard
(`begin_place_reads`) wraps `policies[pidx].place(...)`, and those reads land in a separate buffer
(`take_place_deps`). They are still appended to the active layout buffer right after placement, so
the layout dependency sets and invalidation behaviour are unchanged. Step 3 (a `place_slot_reads` /
`place_deps` graph) is next.

Round 7 added the forward graph: `Composer::place_slot_reads` holds the placement reads per slot,
with its own pre-image undo replayed on rollback. The layout pass drains the place buffer after the
walk, merges it into the layout dependency set (unchanged invalidation) and records the per-slot
place set. Round 8 added the integration test: a custom `MeasurePolicy` whose `place` reads a
`State` lands in `place_slot_reads` for its own slot while still appearing in the layout graph. The
reverse `place_deps` map and dirty classification are still open.

Round 9 separated the forward graphs (`layout_slot_reads` is measurement-only again, `place_slot_reads`
holds placement reads; the reverse `layout_deps` table is their union, rebuilt when either changes).
`consume_layout_pending` now marks a slot in `place_dirty_keys` when the state was read in place and
not in measure for that slot. The layout pass folds those keys into `layout_dirty_keys`, so the
ordinary measurement path still runs; both transaction snapshots carry the new set and map.

Round 10 looked at what a real placement-only path needs. `measure_node_inner` calls
`policies[pidx].measure(...)`, receives `(size, placements)`, calls `place(...)` with that local vec
and drops it. Nothing keeps the placements, so a second pass that skips measure has no recipe to
place with. A placement-only path therefore starts by caching `Vec<Placement>` per node (a side map
keyed by node index in the Composer, cleared on rollback; `Placement` is `Clone`), reusing it in
`measure_node_inner` when the node is place-dirty, its constraints equal the cached ones and the
policy version and alignment-line inputs are unchanged. Unknown policies stay on the conservative
measure path.

Round 11 added the cache: `LayoutNode::placements_cache: Vec<Placement>` is filled with the policy's
returned placements on every real measure (currently cloned once per measure, a cost to remove when
the reuse path lands). It is deliberately outside the panic snapshot: a rollback marks nodes dirty,
so a stale recipe is overwritten before it could be read. Test
`a_policy_measure_keeps_its_placement_recipe_on_the_node` checks the per-child positions and that a
policy-less leaf has no recipe. The reuse path is next.

Round 12 added the reuse path. A place-only invalidation now sets `LayoutNode::place_dirty` on the
node (through the reuse index; unresolvable keys fall back to the ordinary path) and marks only its
ancestors `layout_dirty` so the walk descends; the node itself stays out of the layout-dirty set.
`measure_node` checks `place_dirty` before the fold check and, when the node is clean, constraints
match and it has a policy, calls `replay_place_from_recipe`: the active slot key is switched without
recording a measured key, `place` runs with the cached placements inside a place read frame, and
the slot is reported through `PLACE_ONLY_KEYS` so the layout pass replaces only its placement reads.
A real measure clears `place_dirty`. Test `a_place_only_invalidation_replays_place_without_measuring`
checks measure count stays 1, place runs once more, the position follows the new state and the
measurement read set stays untouched.

Round 13 keeps the recipe only where it can be used. `measure_node_inner` compares
`place_read_count()` before and after `place`; only a policy whose placement actually reads state
stores its placements in `placements_cache` (the one case a placement-only pass can hit), and every
other measure clears the cache instead of cloning the placement list. Tests:
`a_place_only_invalidation_replays_place_without_measuring` asserts the recipe exists after the
first layout, and `a_policy_that_does_not_read_state_in_place_keeps_no_recipe` pins the empty case.
`a_placement_only_replay_matches_a_full_measure` is the differential oracle for section 6: after a
replay served an offset change with the measure counter at 1, setting a state that measure reads
forces the full path (counter 2) and the child position, child size and root size equal the replay
result.

## A. Two read frames for measurement and placement (section 6)

Today one dependency frame covers the whole layout: `begin_layout_deps_with_queue` in
`winia/src/runtime/composer/engine.rs` opens `DepMode::Layout`, and every read made while measuring or
placing lands in the same `layout_slot_reads` map. The reconcile step (same file, the loop over
`measured_keys`) replaces the entry of a slot that ran measure and leaves folded slots alone.

Plan:

1. Add `DepMode::Place` beside `Compose` and `Layout` in `winia/src/runtime/state/deps.rs`, with its
   own buffer and `take` helper so a place read cannot be mistaken for a measure read.
2. In `measure_node_inner` (`winia/src/layout/node/measure/engine.rs`) open a nested place frame
   around `policies[pidx].place(...)` (and around the default-leaf placement). Reads recorded there
   go to `place_slot_reads` / `place_deps`; every other read keeps going to the measure maps.
3. Invalidation: a state that only appears in `place_deps` marks its slots as place-dirty instead of
   layout-dirty. First cut: a place-dirty slot still runs the ordinary measure path (classification
   only, no behaviour change). Acceptance: existing layout tests pass and a new test shows a state
   read only inside a policy's `place` is recorded in `place_deps` and not in `layout_slot_reads`.
4. Then the placement-only path: when a slot is place-dirty with unchanged constraints and a valid
   measure cache, re-run `place` on the cached placements and publish geometry; measure is skipped.
   Acceptance: measure-call counter stays flat for a placement-only change, and geometry matches the
   full-path result for the same tree.

Risk: a policy that reads state in `place` and lets that value leak into `measure` would be classified
wrongly. The nested frame restores the outer mode on drop, so a read after `place` returns is a
measure read again.

## B. Geometry journal (section 7)

`LayoutTransaction::new` still captures one `LayoutNodeTransactionState` per arena slot (about
56 bytes each; measured 18-19 us at 4001 nodes). The design converts writers to a first-write journal
one category at a time, keeping the snapshot as the oracle.

First category: geometry (`measured_size`, `position`, `focused`, the four scroll fields,
`scroll_reverse`, `subcomposed`). Introduce one gateway (`record_geometry(idx)` before a write) and a
journal vector stamped with the transaction id; rollback replays it in reverse. While converting,
the snapshot still runs and a debug assertion compares the restored state after both restores.

Open question before writing code: writes outside a transaction (`app/scroll.rs`, `overscroll.rs`)
use the same fields but are not rolled back today, so the gateway has to be a no-op when no
transaction is active rather than journaling unconditionally.

Round 20 added the oracle this conversion is judged by:
`a_layout_panic_restores_every_geometry_field_of_the_snapshot` arms a policy that, during a measure
forced by larger constraints, writes `measured_size`, `position`, `focused`, both scroll viewport
fields, both scroll content fields, `scroll_reverse` and `subcomposed` and then panics. After rollback
every one of those fields equals its pre-pass value. An unchanged-constraints `layout()` call folds
before reaching the policy, so the test changes the root constraints to force the pass. This is the
comparison point a gateway must keep passing after each converted writer.

Round 21 added the geometry journal itself (`winia/src/runtime/composer/geometry_journal.rs`).
A layout transaction pushes a frame stamped with a fresh id; `record_geometry_preimage(nodes, idx)`
stores the node's nine geometry fields the first time the frame sees that index and does nothing
for later calls. Stamps are per-frame ids, so ending a frame needs no O(arena) clearing; frames
nest because a subcomposed layout runs its own composer's layout inside the outer measurement.
The measure engine records a node after its fold check and records the children before a policy's
`measure` or `place` runs, the place-only replay records the same set, the engine records the root
before writing `measured_size` after the root measure, and subcomposition adoption records its
parent before setting `subcomposed` (and later the parent size). The snapshot remains the rollback
oracle: in debug builds rollback compares every journal entry with the snapshot pre-image and
fails if a writer recorded after changing a field. A test-only `Composer::geometry_journal_only`
switch restores geometry from the journal instead of the snapshot; with it set,
`a_layout_panic_restores_every_geometry_field_of_the_snapshot` and the new
`a_layout_panic_after_a_real_child_measure_restores_engine_written_scroll_fields` pass
(journal records: policy-written fields of a child; engine-written `scroll_viewport_height` of a
child measured with taller constraints before the panic). Composer 144, layout 514 and the full
lib suite 2802 passed plus one wall-clock shared-transition test that passed alone and in two
full module runs (95 tests each).

Round 23 made the journal the production rollback path for geometry. `LayoutTransaction::new` no
longer fills `node_state`: the per-slot capture (about 56 bytes a slot) is gone unless the test
oracle flag `Composer::geometry_snapshot_oracle` is set; in that mode rollback still compares every
journal entry with the pass-start capture and restores from it. Otherwise rollback iterates the
journal entries in reverse and then marks every remaining arena node dirty for the full retry (new
nodes were already truncated). `Arena::free_node` now records a pre-image before it resets a node,
so an adopted subtree replaced during a pass is also covered; the allocation rollback test writes
through the gateway now. The nine-field rollback test runs both arms and the engine-written scroll
test runs the default journal path. Same-binary `-- geometry-journal` A/B over 800 rows: transaction
p50 18.2–18.5 to 9.6–9.9 µs, layout API p50 143.9–146.8 to 133.5–136.1 µs across three clean runs
(one further run had a system-load spike in the layout total while the transaction still halved).

Round 24 converted the scroll-limit category. `record_scroll_limit_preimage` records a
`State<f32>`'s old value the first time this pass writes it; calls sit in front of the
`fling_limit.set` in the measure engine (vertical and horizontal plain scroll containers), the lazy
list policy (both its own limit and `LazyListState.fling_limit`) and the staggered-grid policy. The
journal frame now also returns these entries to rollback, which restores them through
`set_backchannel` (no notify, no wake), while the oracle arm still compares them with the old
whole-tree capture. `LayoutTransaction::new` no longer calls `vertical_scroll_state` /
`horizontal_scroll_state` for every node in production: that scan is oracle-only. The existing
`layout_preparation_resets_marks_and_rolls_back_both_scroll_limits` writes through the gateway; the
new `a_failed_layout_restores_the_scroll_limit_and_the_retry_rewrites_it` measures a real scroll
column against viewport 60 after a baseline at 20, panics after the engine wrote the new limit (40),
asserts rollback restored 80 and kept the failed write queued, then retries and observes 40. Both
run in journal and oracle modes. `-- geometry-journal` A/B three runs: transaction p50 22.0/21.9/
21.2 µs for the oracle arm (geometry capture plus the scroll scan) versus 4.9/5.0/4.8 µs journal
only; round 23's journal arm measured 9.6–9.9 µs, so removing the scan accounts for about 4.8 µs.

Round 25 unified placement application behind `layout::node::apply_placement(nodes, child,
placement)`, which writes the child's position and measured size. Eleven built-in policy loops now
call it: Column, Row, BoxLayout, Grid, FlowRow, FlowColumn, Flexbox, the custom layout adapter, Lazy
list, lazy grid and staggered grid. The engine still records every child's geometry pre-image before
a policy's `place`, so the journal covers direct field writes by custom policies too; the
subcomposition `sized_by_content` write is a parent size calculation, not a placement, and its
pre-image is already the parent record made at adoption. Behavior is unchanged: 514 layout tests and
the full suite pass.

Round 26 cut the per-child overhead of `measure_flex` for layouts without weights. The first pass
now counts weighted children while it already reads each weight; when the count is zero,
`allocated_main` is not allocated, the second pass (which previously walked every child only to
`continue`) does not run, and the weighted-space sum is zero instead of walking the allocation
vector. Placement reads the allocation through `.get(i)` so an empty vector is valid. Weighted
trees keep the old path. `-- flex-unweighted` is a same-binary A/B: one arm forces the old passes
through a bench-only toggle. Clean runs: flex body p50 48.30 → 47.00 and 48.60 → 46.90 µs; layout
API p50 147.20 → 144.90 and 148.40 → 145.00 µs. One noisy run (layout API 190.80 vs 162.00 µs) is
not used. Full lib suite: 2804 passed.

Round 27 pinned an input that the constraints-only fold check does not compare directly: a tracked
ambient layout direction. `an_ambient_direction_change_reflows_reused_row_children` composes a
100px-wide `Row` with 20px and 30px leaves under a `direction::provided` value read from a `State`,
and checks the children sit at x = 0 / 20 in LTR. Setting the state to Rtl recomposes and lays out
to x = 80 / 50 with the identical root `children` list (reused nodes), and switching back to Ltr
restores 0 / 20. The `State` read re-runs the provider and the row, so the descriptor's dirty bit
carries the change; the direction is still not stored in a measure record alongside the constraints
(that remains part of `geometry-records`).

Round 28 moved the arena free lists onto the layout journal. `NodeArena::alloc`, `alloc_policy`,
`recycle_policy`, `free_node` and `free_node_skip` now call `record_node_freed` /
`record_node_allocated` (and the policy pair), which append an `AllocationOp` to the active journal
frame. Rollback replays each op in reverse and only then lets the oracle arm compare the result with
the pass-start vectors; `LayoutTransaction::new` clones `free` and `free_policies` only when
`geometry_snapshot_oracle` is set. `a_rolled_back_layout_restores_the_arena_free_lists` runs the same
sequence in both arms (allocate, free, allocate again off the free list) and asserts the node count
returns to its pass-start value and both lists are byte-for-byte restored. `runtime::composer::tests`
148 and `layout::` 514 pass. A steady frame does not touch either list, so no new frame-time number is
reported; the change is about the correctness of undoing a pass that did.

Round 29 moved child links onto the journal. `adopt_parked` records the parent's `children`,
`subcomposed_child` and `subcomposed` before it sets anything, and `adopt_one` now keeps the subtree
it replaces instead of calling `arena.free_node` during measurement: `defer_node_free` parks its
index in the transaction frame. A rollback re-applies the link pre-images in reverse, so the parent
points at the intact old child again; a commit frees the deferred nodes right after the commit point.
`a_rolled_back_pass_relinks_a_deferred_child_and_commit_frees_it` exercises both: after rollback the
parent's `children` is the old child, its `slot_key` is unchanged and the free list has no new entry;
after a second pass commits, the same node is on the free list. `layout::subcompose` 7,
`runtime::composer::tests` 149 and `layout::` 514 pass. The `subcompose` scene still reports
1396 µs for a `frame (compose + layout), one row updated` at 800 rows, against the 1350 µs recorded
in `benchmarks.md`, so deferring the free does not show a frame-time cost. The one deliberate
behaviour difference: a replaced subtree's `on_remove` callbacks run at commit, not mid-measure.

Round 30 added the first section 10 gate, `runtime::composer::replay_tests`:
`two_fixtures_replaying_one_script_produce_the_same_tree` builds two independent composers, gives
each its own `State<Vec<u32>>` order and `State<f32>` scale, and replays five steps (initial layout,
keyed move plus insert, shared size change, second move under a 200x400 bounds, removal down to one
row). After every step it snapshots the tree in preorder with arena indices replaced by ordinals and
compares slot key, parent ordinal, position bits, size bits, child order and the `subcomposed` flag,
then compares pending-id count, reuse-index size and arena size. `runtime::composer` reports 150
passed. The gate deliberately does not yet capture draw commands, animation clocks, `on_remove` or
other side effects, and it runs both fixtures in one process; those stages are tracked as
`replay-effects`.

Round 31 widened the arena invariant helper. `assert_structural_ownership` keeps its section 2 walk
(each live node reached exactly once, one structural parent named by `parent_slot_key`) and now also
checks that no free-list slot is reachable or listed twice, and that `prev_node_by_key` has exactly
one entry per reachable node which resolves back to it. The new
`arena_invariants_survive_a_replaced_subcomposition` drives a `SubBox` policy through
`layout::subcompose::subcompose` twice under different bounds: the first adopted subtree is deferred
and then freed at commit, the second replaces it, and the helper passes after both passes (the old
slot is on the free list exactly once and is no longer reachable). `runtime::composer::tests` and the
structural test pass.

Round 32 started the dependency-publication category with the cheapest map. `LayoutTransaction` no
longer clones `layout_deps` in `new()`; the field is `Option` and `capture_layout_deps` fills it just
before the only two writes that replace the table (`rebuild_layout_reverse_deps` and the rootless
clear). Rollback restores it only when captured. `bench_clone_layout_deps` + the new
`-- layout-deps-snapshot` entry compare both arms in one binary: transaction 4.10/4.00/4.00 vs
3.60/3.50/3.40 µs, layout API 130.50/125.10/126.00 vs 128.20/123.60/124.50 µs. The new test
`a_lazy_layout_dependency_snapshot_restores_the_table_it_captured` proves the capture/restore pair;
`runtime::composer::tests` 151 pass. The signal-handle maps and the compose-side snapshot still
clone eagerly.

Round 34 tried to convert the layout signal-handle map the same way and reverted the attempt. The
journal recorded `Added`/`Removed` per handle and rollback replayed them in reverse; a same-binary
A/B (`-- layout-handles-snapshot`, one row changes per frame) showed no gain: transaction p50 4.60 /
4.40 / 4.60 µs with the up-front copy against 4.50 / 4.50 / 4.70 µs with the journal, and layout API
130.20 / 127.40 / 130.00 against 130.50 / 127.20 / 129.60 µs. The 800-entry `Arc` map clone was cheap
enough that the per-frame `contains_key` checks for the journal cancelled it, so the simpler code
stays.

The same round renamed `DepMode::Layout` to `DepMode::Measure`. The three phases that record reads now
share the vocabulary of the design: `Compose`, `Measure` and `Place` (placement was already a
separate buffer). The fourth reader kind, `Draw`, still has no frame of its own, so the old
`reader-kinds` scope is retired into `phase-reads` rather than kept as a separate task.

Round 37 closed the §5 partial-tree rule. No per-frame validation walk was added: layout is already
transactional and the frame boundary already drops the picture on a panic, so the missing piece was
the flag. `LayoutTransaction::rollback` now sets `layout_valid = false`, which keeps the next frame
from early-returning on the half-applied pass. The new test
`a_failed_layout_keeps_the_next_frame_from_early_returning` arms a policy to panic in measure,
asserts the flag is false after the catch, then lays out again with the same constraints and asserts
the policy measured a second time. `runtime::composer::tests` 152 pass.

Round 38 landed the §3.2 revision recheck for independent labels. `DependencyFrame` now carries the
`(signal, revision)` pairs its reads observed (`DEP_REVISIONS`, restored with the frame on panic and
cleared by `take_deps`); `note_observed_revision` fills them from `State::get_tracked`, and
`checkpoint_dependency_revisions` rejects the label pass before patching any node when a read no
longer sees the revision it observed. The uncommitted batch guard restores the drained ids, the
write has already queued its signal, and the retry publishes the new value. The new test
`independent_label_read_that_crosses_a_write_retries_before_publishing` reads `0`, writes `1`
during the read, asserts the node still shows `0`, then retries without the write and asserts `2`.
`runtime::composer::tests` 153 and `runtime::state` 51 pass.

Round 39 closed the draw half of `phase-reads` without adding a `DepMode::Draw`. Paint reads
`Visual` through `peek` (untracked) and `Visual::set` calls `request_paint_redraw`, so a
caret-style draw-layer write already repaints without composing or measuring. The new test
`a_visual_write_requests_paint_without_composition_or_layout` asserts a `Visual::set` queues no
composition, leaves `layout_dirty_keys` and `place_dirty_keys` empty, and does not rerun the build
on the next `layout`. The placement half was already separate; the leaf is closed with that note
rather than kept as an open item.

Round 40 extended the source-level replay gate with side effects. Each row of the replay script now
queues a `ctx.side_effect` that appends its id to a per-fixture log; the test clears the log before
and compares it after every step alongside the normalized tree and the pending/reuse counts. This
covers the "effects execute once, in the same order" half of the gate without standing up an
independent process. A paint-command digest and an explicit animation clock remain open in the
`replay-effects` task. `runtime::composer::replay_tests` passes.

Round 42 widened the replay snapshot to the inputs paint actually reads: `last_text`, the alignment
lines and the placement recipe length now sit in the normalized record beside slot key, position,
size and child order. Two fixtures that agree on geometry but diverge on the text snapshot or the
recipe (a paint that would differ between them) now fail the gate. A real command log, the
animation clock and an independent process remain open on `replay-effects`.

Round 43 made the layout direction part of the measurement record. `LayoutNode` now stores
`cached_layout_direction` beside `cached_constraints`; all three fold checks in `measure_node` and
`measure_node_inner`, the root cache-hit guard and the rollback reset consult it. The new test
`a_cached_measurement_is_not_used_under_another_direction` measures a sized leaf twice (second call
folds), flips `layout_direction` with unchanged constraints and asserts the third call measures,
then checks the recorded direction. `layout::node::tests` 77 and `runtime::composer::tests` 154
pass. `geometry-records` was closed by the next round: the policy version is not inferable from the policy object, and clip/transform are paint inputs.

Round 44 tried to close the policy-version record with a generation bumped whenever materialize
hands a node a fresh policy object, and reverted it. Two tests caught the difference: a fresh policy
instance appears on an unchanged recompose (`an_unchanged_box_does_not_recompose_its_content`
counted a second content composition) and a growth step measured one node too often
(`one_child_growing_shifts_only_the_tail_of_a_column`). Object identity therefore cannot stand in
for a policy version: a policy that changes behaviour arrives with a dirty descriptor or a layout
read that invalidates the node, and a policy that keeps its behaviour must stay foldable. No
version field was added. The clip and transform data is modifier state that paint reads each frame;
neither is a layout record. The task is closed on that reasoning: constraints and direction are
recorded, policy version is not inferable from the object and is not needed, clip/transform belong
to the draw phase.

Round 46 implemented the ordering half of the §5 owner queue. `try_restart_independent_labels`
resolves every target before touching the arena, then ranks them with one preorder walk and sorts;
the reader run and the patch run therefore follow document order (parent before children) instead
of the `HashSet` order of `slot_deps`. The new test
`independent_labels_restart_in_document_order` queues the second label first, asserts the read log
is `a, b`, that the root composition did not run, and that both texts were patched.
`runtime::composer::tests` 155 pass. A general owner queue for container and multi-node bodies
still depends on `owned-body-restart`.

Round 47 added the independent-process half of the replay gate. The new test
`two_processes_produce_the_same_replay_snapshot` re-enters the test binary with `--exact` and
`WINIA_REPLAY_CHILD=1`, has the child print one marker line per script step (normalized tree,
side effects, counts) and compares two child runs against each other and against the in-process
snapshot. No second fixture executable is needed. The first marker needed a leading newline because
the harness leaves its "test ... " line unterminated under `--nocapture`; extraction uses the last
marker on a line for the same reason. Literal paint commands remain covered by `render_snapshot`
and `visual_matrix`, and the composer already compares every input paint reads; a wall clock is not
part of the fixture. `runtime::composer::replay_tests` 2 pass.

Round 48 recorded the final dispositions for the three remaining proposals. `ScopeRecord` with
`OutputRange` anchors and an ordered change list both presuppose a retained output stream that this
runtime does not have: the arena tree is the output, materialize rebuilds each parent’s child vector
with keyed reuse and patches leaves in place, so anchors or an op list would be a parallel
representation. Owned-body restart presupposes a container body that is its own composition
boundary; in this slot table a body read belongs to the enclosing scope, and the ordinary pass keeps
clean groups Skipped, with the tested fallback to the root. The design’s section 2 guidance to reuse
the child vector supports the first two; the third needs a per-scope replay model before it can be
built. All three are closed as not pursued under this architecture, with reopen conditions recorded
in section 10 rather than a half-built record.
