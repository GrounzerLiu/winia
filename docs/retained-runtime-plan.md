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

A label built with `ctx.independent_label(read)` registers a restartable reader. `Text::new(read())` still runs in the ordinary pass, and the pass publishes the reader together with the text it produced and the composition scope that owns the read. Publication happens at the very end of a successful pass, so a pass that never commits keeps the previous set, and a label that does not re-stage itself disappears with no separate sweep.

`Composer::recompose` now tries the batch against those readers before it enters the root composition. The pass runs only when all of these hold:

- no root invalidation (`needs_recomposition`, `pending_recomposition`) is outstanding,
- every reader of every pending state is a registered independent label,
- each bound node still resolves from the slot key it was published with, and its modifier is still one plain `TextContent`.

Otherwise the batch stays queued and the ordinary composition runs, so a container that read the same state, a replaced node, a structural edit or a modifier with a callback all fall back per pass rather than being approximated. When the pass does run, it drains the batch under a rollback guard, re-runs each reader inside a dependency frame keyed to that scope, patches the produced string in place, refreshes the text snapshot, marks the node dirty and adds its slot key to the layout invalidations. The reads are then re-filed against the reverse tables, so a reader that took a different branch is described by what it actually read.

| Mounted workload | Root executions | Reader executions |
| --- | ---: | ---: |
| 100 independent labels, one row written twice, then recompose | 0 | 1 |
| 100 independent labels, unchanged, then recompose | 0 | 0 |
| Container also reads the changed state | 1 | 100 |

The first two rows are the ordinary path before this slice: the root ran once and all 100 readers ran. The third row is the fallback, and it is deliberately counted as work rather than treated as a miss.

A removal fixture builds three labels, drops one and forces a full pass. The removed row then has no reader, so writing its state schedules nothing and does not panic; a remaining row still restarts with zero root executions. The focused runtime, layout, text, selection, shared-transition and render suite passed 1,127 tests with one ignored.

The slice does not shorten the full pass. A label still costs one reader call during composition, the pass still stages every label, and `recompose` still consumes the pending queue when anything outside the registered set changed. It also does not cover containers, rows that read state to build several nodes, or labels whose reader reads a composition local, so those keep the current cost. Frame timing and the UI suite remain unmeasured for this change.

### P2 release numbers

`cargo bench -p winia -- independent` runs the 800-row scene from `benches/recompose.rs` in the bench profile (`debug_assertions = false`). The last arm forces the same tree and the same write through a full pass, so the two figures differ only in the scheduling decision.

| Arm | Frame time | Groups entered | Root compositions | Label readers |
| --- | ---: | ---: | ---: | ---: |
| Cold frame | 74 501 µs | 800 | 1 | 800 |
| Idle recompose | 44 µs | 0 | 0 | 0 |
| One row updated, label restart | 933 µs | 1 | 0 | 1 |
| One row updated, forced full pass | 66 649 µs | 800 | 1 | 800 |

The same write costs 933 µs instead of 66 649 µs. The reader itself is well under a microsecond; the rest of the frame is the layout walk, which still visits all 800 rows because the patched node is dirty. Separating that walk is the P4 slice, and the UI suite is still unmeasured for this change.

Inside a lazy list the pass falls back to the root even when the item is a plain label. The list writes its own bookkeeping states (offset, coverage, measured extents) into the same pending batch, and the fast path is all-or-nothing: serving the row alone would leave those queued for a full pass in the same frame. Registration does work there — a lazy item composes during measurement, so `publish_staged_labels` merges the set after layout as well as after composition — but registration is not enough. `independent_label_falls_back_inside_a_lazy_list` pins the behaviour.

Measured in the same run: the UI suite passed 6 tests with 0 failures (the fixture binary has to be built with `--features debug-server` first).


## Verification and rollback

- Count actual loop visits in tests, not inferred time. Distinguish arena slots (including free slots) from reachable nodes. Check initial layout, identical constraints, resize, stale flags, scroll limits and rollback.
- For P1–P4, change one row in otherwise identical 100, 1,000 and 10,000 row trees. Compare labels, geometry, identities, accessibility and effect events with a full rebuild. Scope executions and descriptor updates should not grow with unrelated siblings. Report any remaining linear work separately.
- For timing, compare release binaries on the same device, viewport, scale and input trace, with the debug server off. Warm up, collect at least 300 frames per arm, repeat three times, and report median and P95 by phase plus peak GPU memory for P5. Do not convert visit counts into frame-time claims.
- Run focused tests per slice. Before merging, run `cargo test -p winia --lib` and `cargo test -p winia --features debug-server --test ui_test`. Revert a failing slice independently rather than layering a second permanent runtime on top.
