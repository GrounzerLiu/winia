# Retained runtime: incremental frame pipeline

See the [detailed runtime design](retained-runtime-design.md) for the ownership model, phase contracts, recovery rules, rendering policy and acceptance matrix.

Baseline: local `v2` at `2c33e9d`. Work on `retained-runtime`. Keep `exp/scoped-reentry` as a comparison, not a prerequisite for applications.

## Goal and scope

Changing one label should update its owner and the nodes that actually depend on its output. A paint-only change should not pay for composition or measurement. Keep ordinary `#[composable]`, `remember`, borrowed container bodies and the current rendering backend usable throughout the migration.

Start with the existing arena, not a parallel UI tree. A composition scope owns remembered values and zero or more node ranges. A layout node owns geometry and draw data. Both have stable identities; prevent stale work from targeting a recycled arena slot by checking a generation and the owning window. See [current costs](frame-pipeline.md) and [the restart experiment](scoped-recomposition.md).

## Update contract

1. Record reads at the point of execution, not at state construction. A value may have multiple observers. Follow [Compose phases](https://developer.android.com/develop/ui/compose/phases): a placement read alone does not request measurement, and a draw read alone does not request composition. Untracked writes and event-loop wake policy remain explicit.
2. Drain per-window queues in dependency order: restart scopes, apply node changes, measure, place, draw or composite. Coalesce repeated invalidations. If a parent removes a queued child, discard that work; if it retains but skips the child, keep the pending invalidation. Preserve writes arriving during a pass.
3. Commit read sets and changes together. On failure, restore the last valid geometry, subscriptions and pending work. Run effect disposal exactly once after a successful removal. A skipped subtree keeps its reads and identity.
4. Keep external redraw, resize, scale change and device recovery independent of state writes. Never assume that a swapchain image contains the previous frame.

## Delivery sequence

| Stage | Implementation | Exit test |
| --- | --- | --- |
| P0. Account for work | Count scope executions, node patches, arena scans, measurements, placements, visible draw visits and submits separately. Start with the layout preparation probe below. | An unchanged frame performs no layout preparation. A probe must fail on the old implementation for the work it removes. |
| P1. Retain node ownership | Maintain scope-to-node ranges and a generation-checked reverse index. Start with an in-place leaf update; then apply keyed insert, remove and move operations. Preserve the old materializer for structural cases until parity. | Updating a fixed-size label preserves sibling handles and touches no unrelated descriptors. Reorder, remove, reinsert, subcompose and compose twice without layout. Check focus, effects and shared-element ghosts. |
| P2. Restart independently | Store owned restart functions at eligible scopes, with latest inputs, locals and key context. Borrowed closures belong to the nearest restartable owner. Fall back per owner, not per window. | A dirty row under plain containers does not run its siblings. Mixed restartable and borrowed updates in one pass both render current values. |
| P3. Track phase reads | Extend existing composition and layout dependency recording to placement, drawing and layer properties. Retire special-case subscriptions only after equivalent behavior is covered. | A color or caret change schedules paint only. One state read by two phases invalidates both; removing one reader leaves the other live. |
| P4. Separate measure and place | Track parent use of child size, baselines and intrinsics. Replace whole-arena snapshots with a first-write undo log once all writers are accounted for. | Fixed-size translation does not remeasure. Resize, weighted rows, baseline changes and lazy viewport changes still propagate. A failed pass can retry. |
| P5. Test retained layers | Compare bounded, opt-in GPU surfaces with the existing culled draw path. Invalidate content separately from transforms. Keep direct drawing for overlapping backdrop effects or budget pressure. | Require pixel parity, bounded memory and a repeatable whole-frame win including submit. Reject the cache otherwise; do not default to one texture per node. |
| P6. Remove fallback work | Retire full-tree reconciliation and duplicate invalidation paths only after differential tests pass. Keep expensive ownership checks in debug builds. | The scaling matrix passes with ordinary public APIs and no experiment switches. |

## First slice: layout transaction preparation

On a rooted layout that misses the fast path, `LayoutTransaction::new` scans arena slots for geometry and again for scroll limits. `Composer::layout` scans them once more to clear old layout flags. Capture the rollback state and both scroll axes, then clear old flags in one visit per slot before applying current invalidations. Preserve the rootless case and the unchanged-frame early return. This remains linear; it does not make measurement or drawing local.

Keep the layout index walk: it also propagates dirty bits up the tree. Keep the same-frame index refill until replacement ownership data exists: a second compose before layout must still restore skipped children. Neither is counted as preparation.

### First slice results

In the [layout preparation tests](../winia/src/runtime/composer/tests.rs), the same one-box, 100-leaf fixture produced these loop counts:

| Layout request | Baseline | Fused preparation |
| --- | ---: | ---: |
| First layout | 303 | 101 |
| Same constraints | 0 | 0 |
| Resized width | 303 | 101 |

The baseline failed the one-visit assertion before the change. Both new tests passed after the change, including the uncommitted transaction that restores both scroll limits. `cargo test --locked -p winia --lib -- runtime::composer:: layout::` passed 617 tests. No frame timing or UI suite was run for this slice. P0 still needs counters for the remaining phases.

## P1a: validated subcomposition owners

The first consumer of [NodeHandle](../winia/src/layout/node/arena.rs) is [measurement-time subcomposition](../winia/src/layout/subcompose.rs). The host composer owns the cache. Lookup uses the arena index and the allocation ID, and adoption checks the handle again before attaching children. Successful composition and layout prune invalid cache entries.

| Regression | Before | After |
| --- | --- | --- |
| Measure twice, unmount, then remount at the same index | Remembered markers `[1, 1, 1]` | `[1, 1, 2]`; the old cache entry is absent after unmount |
| Plain box around a subcomposing child | Both nodes marked as subcomposing | Only the direct owner is marked |

The measurement guard restores the enclosing owner on unwind. Tests also reject parked work for a recycled parent, reject handles to rolled-back allocations, and check restoration of the previous ownership flag. The focused run `cargo test --locked -p winia --lib -- runtime::composer:: layout:: components::tab` passed 621 tests. This is correctness evidence, not a frame-time measurement.

## P1a: ordinary node reuse and repeated composition

The [reuse index](../winia/src/runtime/materialize.rs) now maps a slot key to a `NodeHandle`. A lookup validates both the allocation ID and the current slot key. In a test that recycles an arena index under the same logical key, the old implementation overwrote the replacement on re-entry and freed it on removal. Both cases now reject the stale handle. A separate test changes the key without replacing the allocation.

A single verified root claim can carry its index into the next compose. The [regression fixture](../winia/src/runtime/composer/tests.rs) lays out one box with 100 leaves, then skips the root three times without another layout. Index refill visits fell from 202 to 0. The test compares the complete mapping and then removes the root and checks all 101 slots were released. Partial claims still consume the old index so deleted siblings can be reclaimed.

`cargo test --locked -p winia --lib` passed 2,769 tests with one ignored. The counter covers only the index refill walk. Claim validation, live-slot collection, modifier registration and the layout walk remain. This run did not measure frame time.

## P1b: in-place updates for plain text siblings

The [materializer](../winia/src/runtime/materialize.rs) checks the order, allocation and parent of every direct child before retaining any links. Keyed moves, insertions, removals and nested output still use the structural path. Stable leaf lists can mix plain text with other kinds of content.

The [regression tests](../winia/src/runtime/composer/tests.rs) count text modifier replacements and child attachments at the points where they happen. The baseline assertion failed on the old path with 100 replacements and 100 attachments.

| Workload | Text modifier replacements | Child attachments |
| --- | ---: | ---: |
| Change one of 100 mounted labels | 1 | 0 |
| Change a label twice and repeat its final value before layout | 2 | 0 |
| Compose the same labels again after layout | 0 | 0 |

The tests check measured width, preserved sibling handles, keyed reorder, removal and reinsertion, and the latest layout callback. The focused runtime, layout, text, selection, shared-transition and render suite passed 1,121 tests with one ignored on rerun. The first run missed the arc animation sampling window. That test passed alone and on rerun without changes.

These counts measure writes and attachments only. The original implementation built and validated a full descriptor for every child.

### Mixed leaf siblings

The first implementation at `fd3fd3b` rebuilt every link if one sibling had a layout callback. The regression fixture changes one of 100 plain labels and replaces the callback on a separate label. The baseline produced 101 text modifier replacements and 101 attachments. With per-leaf dispatch, it produces two replacements and zero attachments. The changed label measures wider, the updated callback runs, and all handles and child positions stay stable.

A second fixture changes a spacer width from 10 to 24 to 36 before the next layout and changes one label. It measures 36 at layout, with one text replacement, no attachments and the same parent IDs. The runtime, layout, text, selection, shared-transition and rendering suite passed 1,123 tests with one ignored. The counters exclude descriptor construction, validation, measurement and drawing.

### Sparse leaf updates during collection

`DESC_BUILDS` counts full `DescNode` constructions, including parent nodes. The two assertions failed against `ae0391e` before the collector changed.

| Mounted workload | Full descriptors before | Full descriptors after | Child attachments after |
| --- | ---: | ---: | ---: |
| Change one of 100 labels | 101 | 1 | 0 |
| Change one of 100 labels and replace a separate layout callback | 102 | 2 | 0 |

A three-label fixture counts work consumed by `patch_leaves`. Repeating the same labels applies zero updates. Changing the first applies one. Changing the first and replacing the last key together builds four full descriptors and attaches three children. The first label keeps its identity and new text, the last receives a new identity, and the next identical composition applies zero updates.

The focused runtime, layout, text, selection, shared-transition and render suite passed 1,124 tests with one ignored. Composition still produces `NodeDesc` payloads. The collector visits the sibling list and temporarily stores references to the payloads. These measurements cover descriptor construction and update operations only. Frame timing and the UI suite remain unmeasured for this change.

## P2: independent label restart

A label built with `ctx.independent_label(read)` registers a restartable reader. `Text::new(read())` still runs in the ordinary pass. Successful composition publishes readers for entered scopes, retains live skipped scopes, and drops removed registrations; a failed pass leaves the committed readers alone.

`Composer::recompose` now tries the batch against those readers before it enters the root composition. The pass runs only when all of these hold:

- no root invalidation (`needs_recomposition`, `pending_recomposition`) is outstanding,
- each state in the drained batch has only registered independent-label composition readers and no layout readers,
- each bound node still resolves from the slot key it was published with, and its modifier is still one plain `TextContent`.

Otherwise the rollback guard returns the batch to the queue for ordinary composition. Checking layout readers on the drained batch catches mixed notifications even when they arrive after initial classification. For an eligible batch, all readers run before any text patch is published. Changed text refreshes its node snapshot and invalidates layout, and the reads replace the previous dependencies for the restarted scopes.

| Mounted workload | Root executions | Reader executions |
| --- | ---: | ---: |
| 100 independent labels, one row written twice, then recompose | 0 | 1 |
| 100 independent labels, unchanged, then recompose | 0 | 0 |
| Container also reads the changed state | 1 | 100 |

For a changed row before this slice, the root and all 100 readers ran. The third row shows the intentional fallback when the container also needs the updated state.

A removal fixture builds three labels, drops one and forces a full pass. The removed row then has no reader, so writing its state schedules nothing and does not panic; a remaining row still restarts with zero root executions. The focused runtime, layout, text, selection, shared-transition and render suite passed 1,127 tests with one ignored.

The slice does not shorten the full pass. A label still costs one reader call when its scope enters composition, and `recompose` still takes the ordinary path when the batch is not eligible. It does not cover arbitrary containers, multi-node bodies, or readers that require composition-local context. The synthetic timing and UI-suite results follow below.

### P2 release numbers

`cargo bench -p winia -- independent` runs an 800-row synthetic scene in the bench profile (`debug_assertions = false`). The last arm forces a full pass after the write; this changes the executed work and does not isolate scheduling. The timed closure includes the state write, recomposition, layout, and benchmark bookkeeping, but excludes drawing and GPU submission.

| Arm | Median batch-average time | Label readers per frame |
| --- | ---: | ---: |
| Cold tree construction, frame and drop | 74 501 µs | 800 |
| Idle recompose and layout | 44 µs | 0 |
| One row updated, label restart | 933 µs | 1 |
| One row updated, forced full pass | 66 649 µs | 800 |

The historical output mislabeled label-reader executions as entered groups. A separate single-frame check reported zero root executions and one reader on the fast path; it did not measure the forced arm’s root or row counts. These batch averages do not establish the reader’s time, the layout share, or the number of siblings actually remeasured.

One test observed a root pass after updating a label in a `LazyColumn` immediately following initial layout. It did not establish which pending dependency caused the pass, the steady-state hit rate, or whether all lazy lists fall back. Lazy list item content is called from `LazyList::build` during composition; measurement-time subcomposition is a separate mechanism.

Measured in the same run: the UI suite passed 6 tests with 0 failures (the fixture binary has to be built with `--features debug-server` first).

## P4 first slice: origin-only layout

The layout guard now handles a window-origin change without opening `LayoutTransaction`, measuring the
tree, rebuilding the slot-key index, or clearing and restoring per-node geometry. It is eligible only when
the previous layout is valid, constraints are identical, no layout or composition dependency is pending,
no dirty key or removed slot is queued, the root measurement cache still matches, and no labels await
publication. It then dispatches the existing layout callbacks and records the new origin. If a guard
fails, layout uses the ordinary path.

The regression tests cover callback coordinates and node identity, a simultaneous dynamic-size invalidation,
a callback that writes state for the next measurement, and a queued bring-into-view request. The old
implementation failed the first test because it visited every node in `LayoutTransaction::new`; the
optimized path visits zero transaction records on an origin-only frame. A pending reveal request takes
the ordinary path and is consumed there.

Release benchmark: `cargo bench --locked -p winia --features bench-internals --bench recompose -- layout-origin`,
800 text rows, 200 warmup frames and 1,000 measured frames per arm, alternating callback/no-callback
arms. Every callback run validated 1,201 callbacks (the initial layout plus 1,200 frames). Three runs on
the same machine with the final pending-composition guard produced:

| Arm | Before p50 / p95 | After p50 / p95 |
| --- | ---: | ---: |
| No position callbacks | 84.2–93.6 / 103.5–105.4 µs | 2.0–2.1 / 2.1–2.2 µs |
| One root position callback | 93.2–104.3 / 116.6–120.0 µs | 6.8–7.4 / 7.1–7.8 µs |

The benchmark includes callback-dispatch checks and any position traversal and counting, but no drawing
or GPU submission. The eligibility guard checks a single notification snapshot, and callback dispatch
still scans modifiers and walks the tree where needed. A queued bring-into-view notification observed by
the guard takes the ordinary path. These results apply to this synthetic origin-only workload, not to
text changes, layout invalidations, or end-to-end window frames.

## P4 follow-up: serve reveal requests without cloning child lists

The walk that consumes queued bring-into-view requests visits each node twice — once to locate the
target, once to reveal it — and each visit cloned the node's child list before recursing. It now
indexes the arena in place: `walk<const CLONE_CHILDREN: bool>` keeps one traversal body,
`process_bring_into_view` instantiates it with `false`, and the clone variant exists only under
`bench-internals` so a same-build comparison stays possible. The request-handling assertions are shared:
`child_list_traversals_serve_the_same_request` checks that both arms resolve the same target offset and
drain the queue, and `position_callback_bring_into_view_runs_in_the_same_layout_pass` pins that a request
queued from a position callback is consumed in the same pass and starts the scroll animation.

Measured on the same machine, three release runs each: the isolated walker (`-- relocation-walk`) on a
4001-node tree with 500 samples per arm, and a real layout (`-- layout-requesters`) with 800 rows, a
scrolling root and one queued request per frame. The walker falls from 67.9 to 32.4 µs p50; the real
frame falls from 274.8–286.3 to 256.2–266.2 µs p50, and the difference sits almost entirely in the
callback phase where the request is dispatched (63.8–64.0 to 45.3–46.3 µs). Details and the p95 values
are in [the benchmark notes](benchmarks.md#a-queued-bring-into-view-request-no-longer-clones-child-lists).

Rollback is the const generic: instantiate the production call with `true` and delete the bench arm.
No other code changes with the flag.
## P4 follow-up: a layout pass no longer copies the forward read map

`LayoutTransaction::new` deep-cloned `layout_slot_reads` on every pass: 1600 entries in a 800-row tree
(the row scope and its label), of which a one-row frame rewrites one or two. Sub-phase timers put the
clone at 44.4–47.5 µs of a 59.6–63.7 µs transaction, against 15.2 µs for the arena-wide node capture —
so the map, not the geometry, was the transaction's bill.

The map is now captured as pre-images. Every writer goes through `Composer::set_layout_slot_read`, which
records the entry it overwrites; rollback replays the log in reverse, so the earliest pre-image of a key
is applied last and a key written twice in one frame needs no dedup set. All four writers are in
`Composer::layout`, so the log is a composer field (nested composers stay isolated) and the commit path
clears it once. The deep-clone arm remains compiled under `bench-internals`; `-- layout-snapshot` runs
both arms in one process, and the transaction fell from 88–112 µs to 29–38 µs there, with the layout
body 98–103 µs lower because the clone arm also drops 1600 sets inside the pass.

Rollback is the old behaviour by construction: restoring `snapshot.layout_slot_reads` instead of replaying
the log. `docs/benchmarks.md` records the split, the sizes and the three comparison runs.

Towards the remaining snapshot categories: a census of the node fields the transaction captures
(measured_size, position, focused, both scroll viewports, both scroll content extents, reverse and
subcomposed) counts about 25 production write sites, not the 233 a raw grep suggests — that figure was
counting test modules. Two thirds of them are the same shape: a policy applying a placement
(`nodes[c].position = placements[i].position; nodes[c].measured_size = placements[i].size;`) in
column, row, box, flow, flexbox, grid, the lazy policies, custom and subcompose. The measure engine
holds the rest. So a gateway plus a first-write journal is a bounded refactor, but its ceiling is the
whole 13.9 µs node capture, it only pays out once every field is converted, and the journal adds a
logged write on frames that measure every node. Convert it as a structural step, not as a frame-time
win.

## P4 follow-up: prune subscriptions only when the graph moved

The subscription prune (`cleanup_signal_subscriptions`) ran on every layout pass and rebuilt its
live-id set with the std hasher. Sub-phase timers put it at 54.7 µs of a 58.8 µs "dependencies and
selection" phase, which the phase table had read as one item.

It now runs only when the passed graph actually moved: the forward map changed, a read was recorded
for a slot that never measured (those reads are dropped, so their signals must go), or the pass is
rootless. A failed pass is already restored by its dependency-frame guard. The live set moved to
`StateIdSet`, which uses the pre-mixed `SlotKeyHasher` instead of SipHash, and `retain_signals` grew a
predicate form so that set can be used directly.

`-- layout-cleanup` compares both arms in one process: the layout body falls from 312.4–324.1 µs to
289.5–296.8 µs, and the every-frame arm still shows ~21 µs of cleanup against the 54.7 µs the SipHash
version cost. Numbers and the split are in [the benchmark notes](benchmarks.md#subscription-cleanup-ran-every-frame-and-rebuilt-its-live-set-with-siphash).

## P4 follow-up: the dirty-key set uses the pre-mixed hasher

`apply_layout_dirty` walks every node once per pass and asks whether that node's slot key is dirty —
3201 lookups against a std `HashSet<u64>` for a set that usually holds one key. The walk was 59.0 µs
of the 70.7 µs invalidation phase.

`layout_dirty_keys` is now `SlotKeySet` (the `SlotKeyHasher` the key maps already use), and the walk
takes the membership test as a predicate so a single binary can compare it against the std arm. The
same-build comparison is 59.8–60.0 µs down to 33.2–33.6 µs per pass; numbers in
[the benchmark notes](benchmarks.md#the-dirty-key-walk-asked-a-hash-lookup-per-node).

## P4 follow-up: the reuse index survives an unchanged shape

`collect_layout_index` mixes two jobs: it rebuilds the `slot_key → NodeHandle` map, which depends on
the tree's shape, and it bubbles child dirty flags to parents, which depends on which nodes are
dirty. The walking itself was 77 µs at 4001 slots — 49 µs of it key insertion — on a frame that
usually only dirtied one label.

`mark_structure_changed` and `mark_node_dirtied` now record when those two facts move (allocation,
node removal, `materialize`, `adopt_parked`, and `LayoutNode::mark_dirty`). A pass whose shape did not
move keeps `prev_node_by_key` and runs `collect_layout_bubble`; the transaction takes the map only
when a rebuild will run, which also stops the rebuild from allocating a fresh 4001-entry map every
frame. Numbers in [the benchmark notes](benchmarks.md#the-reuse-index-only-rebuilds-when-the-tree-changed-shape).

## Verification and rollback

- Count actual loop visits in tests, not inferred time. Distinguish arena slots (including free slots) from reachable nodes. Check initial layout, identical constraints, resize, stale flags, scroll limits and rollback.
- For P1–P4, change one row in otherwise identical 100, 1,000 and 10,000 row trees. Compare labels, geometry, identities, accessibility and effect events with a full rebuild. Scope executions and descriptor updates should not grow with unrelated siblings. Report any remaining linear work separately.
- For timing, compare release binaries on the same device, viewport, scale and input trace, with the debug server off. Warm up, collect at least 300 frames per arm, repeat three times, and report median and P95 by phase plus peak GPU memory for P5. Do not convert visit counts into frame-time claims.
- Run focused tests per slice. Before merging, run `cargo test -p winia --lib` and `cargo test -p winia --features debug-server --test ui_test`. Revert a failing slice independently rather than layering a second permanent runtime on top.
