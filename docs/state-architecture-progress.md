# State reactive architecture refactor progress

> ⚠ **Historical record — the round of 2026-08-26, kept as written.** A snapshot log of one pass, not a description of the tree today: the file paths predate the `ui/` → `components/` restructure (`core/` is `runtime/`, `ui/` is `components/`) and the counts are from then.

> Goal: completely remove the State creator-owner TLS, moving to ownerless State + Composer subscriptions established on read.
> Scope: D:/Projects/winia, current v2. This document tracks implementation progress, verification results, and remaining risks.
> Constraints: preserve the user's existing dirty worktree changes; verify each phase independently; do not pass off the temporary RAII owner fix as the final architecture.

## Overall status

- Current phase: Phase 3 - RuntimeFrame, pending consumption, and layout transactions (the base transaction slices have landed; ComposeRuntimeTransaction added)
- Current status: in progress; DependencyFrameGuard, Composer RuntimeFrameGuard, ComposeRuntimeTransaction, the layout forward graph, and layout panic retry have their base slices done; multi-window context isolation (6 singletons → per-Window/Composer) is done; the full compose transaction and precise recursive measure attribution remain open
- Last updated: ComposeRuntimeTransaction, ComposeRuntimeSnapshot, multi-window context isolation (Window lifecycle/SelectionRegistrar/FocusRequester/debug/adaptive/modifiers per-Composer/per-Window), animation registry lifecycle, and debug runtime session lifecycle
- Code completed: ownerless StateSignal, ComposerSubscription, compose_slot_reads/layout_slot_reads, StateSignal weak-subscription cleanup, read/write revision handshake, unread State wake suppression, Composer drop unsubscription and closed lifecycle gate, layout-only pending direct consumption, compose PendingBatchGuard, DependencyFrameGuard panic rollback, Composer RuntimeFrameGuard TLS restore, layout pending/graph/cache retry snapshot, ComposeRuntimeTransaction (key/scope/child_counters/dirty_keys/overlay_active restore), ComposeRuntimeSnapshot seven fields, multi-window context isolation (AdaptiveContext per-Composer, LifecycleState per-Composer, FocusRequest window_id, PerWindow modifiers, DebugRuntime per-window session, SelectionRegistrar CompositionLocal isolation, animation_state_ids lifecycle cleanup), and debug runtime begin_session/end_session
- Current verification: cargo check -p winia --lib passes; cargo test -q -p winia --lib -- --test-threads=1 passes (620 tests); cargo check --workspace and git diff --check pass; regressions for layout graph empty-read/untouched/removed/empty-root, panic retry, nested State frame, RuntimeFrame, nested Composer, read-removal, layout-only, mixed compose/layout pending, compose pending batch, canonical reverse graph, compose dependency rollback, StateId, revision handshake, unsubscribe linearization, closed subscription, Composer drop, compose runtime transaction, and multi-window isolation (FocusRequester window-scoped, Window lifecycle per-Composer, AdaptiveContext isolation, SelectionRegistrar scoped, animation lifecycle per-Composer) all pass.

## Architecture goals

### Final model

```text
State::new(value)
  -> not bound to a Composer, does not read the creator TLS

State::get() in compose/layout
  -> the current RuntimeFrame records the signal read
  -> the current ComposerSubscription subscribes to the StateSignal

State::set/update()
  -> the StateSignal notifies live ComposerSubscriptions
  -> pending StateIds enqueue deduplicated
  -> compose or layout consumes per channel
```

### Explicitly rejected

- Do not simply clear the owner TLS to None as the final solution; nested initializers would still be polluted by implicit owner semantics.
- Do not force all public State constructors to take a StateFactory; that would pollute the MutableInteractionSource, ScrollState, LazyListState, TextField, and navigation component APIs.
- Do not infer the State creator owner from RECORDER_QUEUE; reader and creator are different concepts.

## Phase plan

### Phase 0 - Infrastructure preparation

- [x] Create this progress document.
- [x] Record the current source API, dirty worktree, and test baseline.
- [x] Settle the internal interfaces of StateId, StateSignal, and ComposerSubscription; StateId is now a u64-backed internal newtype, and the public State::id() temporarily keeps u32 for compatibility.

### Phase 1 - Ownerless StateSignal

- [x] Introduce the internal StateId newtype; the dependency graph, subscription queue, and Composer reverse maps no longer expose the raw u32 directly.
- [x] Upgrade the StateId backing from u32 to u64; internal routing uses u64 StateIds.
- [~] Expose the public `State::state_id() -> StateId` as the u64-backed migration API; the legacy `State::id() -> u32` and animation APIs stay compatible, and full caller migration is unfinished.
- [x] Change StateInner to hold a StateSignal instead of owner_queue.
- [x] Add a weak ComposerSubscription list per StateSignal.
- [x] Add a deduplicating pending StateId queue.
- [x] Make State::new not read STATE_OWNER_QUEUE at all.

### Phase 2 - Read subscriptions and the dependency graph

- [x] State::get establishes a read subscription in the current compose/layout DependencyFrameGuard.
- [x] Remove STATE_QUEUE_MAP and STATE_SUBSCRIBERS.
- [x] compose_slot_reads converges the compose read set by Enter/Skip; layout continues to converge by touched key.
- [x] Enter/measure replaces the current read set; Skip/constant folding keeps the old set.
- [x] removed/stale reads and Composer drop unsubscribe.
- [~] Rebuild the `slot_deps`/`layout_deps` reverse maps using `compose_slot_reads`/`layout_slot_reads` as the canonical forward graphs, and add a debug invariant; full incremental bidirectional updates and transaction rollback are still unfinished.

### Phase 3 - RuntimeFrame and pending consumption

- [x] Base slice: DependencyFrameGuard isolates DEP_BUFFER, DEP_MODE, and RECORDER_QUEUE, restoring the outer recorder on nesting/panic.
- [x] Base slice: the Composer RuntimeFrameGuard isolates GROUP_STACK, STMT_STACK, and ACTIVE_SLOT_KEY, restoring the outer TLS on nesting/panic.
- [x] On panic, drop the StateSignal subscriptions the failed frame added; committed frames keep their read subscriptions.
- [x] Let layout-only States drive layout() directly.
- [x] The pending batch consumed by compose uses PendingBatchGuard; new in-frame notifications stay in the next batch, and a compose panic restores the consumed batch.
- [x] Layout slice: snapshot pending, the layout graph, prev maps, arena node state, and scroll limits; after a panic, keep pending and force a full remeasure retry.
- [~] Add the narrow-scope `ComposeDependencyTransaction`: a late compose panic can restore the compose/layout dependency maps and signal subscriptions; SlotTable/arena/remember/on_remove are still not in the same transaction.
- [x] Add `ComposeRuntimeTransaction`/`ComposeRuntimeSnapshot`: on panic, restore the small non-owning runtime context such as path/child_counters/dirty_keys/scope_source_stack/key_override_stack/entered_compose_keys/reused_nodes; SlotTable/arena/remember/on_remove remain the explicitly kept boundary (they hold `Box<dyn Any>` and user callbacks, see composer.rs:815-817).
- [x] Multi-window context isolation: adaptive size becomes per-Composer `AdaptiveContext` (no longer a thread-local singleton).
- [x] Multi-window context isolation: Window lifecycle (`WINDOW_REBUILT`/`PENDING_REMOVE_ID`) becomes per-Composer `LifecycleState`.
- [x] Multi-window context isolation: FocusRequester carries `window_id` (`FocusRequest` + `CURRENT_FOCUS_WINDOW` TLS), and `take_focus_requests` filters by window.
- [x] Multi-window context isolation: App modifiers become per-Window (`PerWindow::modifiers`).
- [x] Multi-window context isolation: SelectionRegistrar drops the global `ACTIVE_REGISTRAR` fallback in favor of CompositionLocal scoping.
- [x] Multi-window context isolation: debug event/screenshot/pixel routes by window (`DebugRuntime` + per-window target/queue).
- [x] Multi-window context isolation: animation registry lifecycle — `clear_animations_for_states` + per-Composer `animation_state_ids`; a Composer drop cleans up its own animations.
- [x] Debug runtime session lifecycle: `begin_session`/`end_session`.
- [x] Formalize the compose/layout batch boundary, proving that notifications arriving during a frame only enter the next batch.
  (2026-09, `exp/batch-boundary`) **The original wording was wrong and the round corrected it.**
  The boundary is per **PASS**, not per frame, and the guarantee is not "the next batch" but "a phase
  never consumes what was enqueued while it was running". Both compose and layout drain their queue at
  the TOP of the pass; anything enqueued after that drain is left for the next pass whose predicate
  matches. Three clauses, each with a test in `core/composer.rs`:

  1. A write during **content** is not consumed by that compose pass — and is not lost either:
     `test_a_write_during_content_recomposes_the_next_pass` asserts the group re-enters on the next pass.
     (This is the half the older `test_compose_notification_during_frame_is_next_batch` did not cover:
     it proved the notification stayed queued, not that it still drives a recomposition.)
  2. A write during **measure** is not consumed by the layout pass that produced it:
     `test_a_write_during_measure_is_next_layout_batch`.
  3. A **layout-only** write during compose IS consumed by that same frame's layout
     (`consume_layout_pending` runs at the top of layout, deliberately, so a layout-only state does not
     need a whole extra frame): `test_a_layout_only_write_during_compose_is_consumed_by_that_frames_layout`.

  **Why "next frame" cannot be the statement**: the app's frame loop (`app.rs`
  `recompose_layout_render`) calls `recompose` repeatedly until the queue is quiet, precisely so a
  notification from a task completing on another thread is not left waiting a frame. So a write during
  compose pass 1 of frame N is consumed by pass 2 of frame N. What is guaranteed is per-pass, and that
  is what the tests pin.

  Two things the round found while writing the proofs, both worth knowing: a write to a state with **no
  subscriber yet** enqueues nothing at all (there is no one to notify — the next layout simply reads the
  new value), and **a second top-level node in one compose silently replaces the first as the tree's
  root** (`test_only_one_top_level_node_becomes_the_root`). A debug guard for the latter was written and
  removed: it fires in 17 existing tests across `loading_indicator`, `progress_indicator`,
  `wavy_progress_indicator` and `switch`, i.e. components whose tests compose a multi-node component at
  the top level. Enabling it means deciding per call site (wrap in a container, or keep emitting
  siblings) — its own round, recorded here so it is not lost.
- [x] Fix the precise slot attribution of parent post-child State::get in recursive measure; the current layout tracking is still driven by measure_node's active key.
  (2026-09, `exp/batch-boundary`) **The item was right, and the bug was real.**
  `measure_node_inner` armed `ACTIVE_SLOT_KEY` with the node's slot at its top; each CHILD then armed
  its own key and nothing put the parent's back. So a read in the parent's post-child work was recorded
  against a descendant's slot. This is not hypothetical: the code right after `policy.measure` reads
  `lazy_scroll_content_height().map(|s| s.get())`, i.e. every lazy container's scroll sync was
  attributing its dependency to whichever child measured last. Measured before the fix: a parent's
  post-child read registered on a key that was neither the parent's nor its last child's.

  The cost is not a crash — the dependency lives on a slot the parent does not own, so it is DROPPED
  when that descendant goes away (a lazy row recycled, an `if` branch closed) and the parent silently
  stops tracking the state. The fix is an RAII guard (`ActiveSlotKeyGuard` in `layout/node.rs`) that
  restores the displaced key when the node's measure returns, including on early return and on panic.
  Because each level restores its own, the key is the PARENT's throughout the parent's post-child work.

  Tests: `test_layout_dep_of_a_parent_post_child_read_lands_on_the_parent` asserts both the attribution
  (on the parent, not the last child) and the consequence (the dependency survives the children being
  removed entirely). Both were verified to FAIL with the restore disabled — the second one is the one
  that proves what the bug costs, and it needed the first's assertion temporarily skipped to be seen.
  Full suite green with the fix (lib 1067, UI 47/47, examples compile).

### Phase 4 - Modifier and public state migration

- [x] Remove the State::get side effects of the vertical_scroll/horizontal_scroll builders
  (2026-09, `exp/modifier-dep`): the builder-time `get` (registered to the calling scope) and the materialization-time
  `register_modifier_deps_recursive` (registered to the node slot, before the take_deps at the end of compose)
  double-registered; both builder-time sites were removed, keeping the materialization-time one. `test_modifier_scroll_dep_registered`
  still passes, 742 total green. The outdated `register_state_deps` comment "arena empty during composition" leaves the semantics unchanged.
- [x] Bind modifier State dependencies to the actual node slot
  — the previous item is exactly this (the materialization-time `set_active_slot_key` is already per-node slot binding).
- [ ] Update the remember, animation, overlay, effect, and UI state comments.
- [x] Migrate the animation API from the legacy `u32` to the public `StateId`
  (2026-09, `exp/modifier-dep`): the public functions in `animation.rs` are all `StateId`;
  production calls to `State::id()` are down to zero (`interaction PartialEq` + `modifier param_eq`
  in two places, equivalent `id()` → `state_id()` replacements, total green). `public_id`/`id()`/`source_id()`
  are kept for compatibility (removing them is a breaking change, to be discussed separately).

### Phase 5 - Verification and documentation

- [x] Add ownerless read-subscribe, unsubscribe, cross-Composer, panic, nested compose, RuntimeFrame, layout-only, StateId, and layout graph transaction tests.
- [ ] Finish cargo fmt --check and cargo test --workspace; cargo check --workspace and git diff --check already pass, and the formatter still must not touch the other dirty files.
- [x] Update the 3.1/3.2 base slice status in docs/architecture-audit.md.
- [x] Record the unresolved multi-window, animation, and debug global state risks; full workspace/E2E verification is still pending.

## Current design interface draft

### State signal

```rust
struct StateSignal {
    id: StateId,
    revision: AtomicU64,
    subscribers: Mutex<Vec<Subscriber>>,
}
```

```rust
pub struct StateId(u64); // opaque public migration identity; legacy State::id() remains u32
```

### Composer subscription

```rust
struct ComposerSubscription {
    id: u64,
    pending: Mutex<Vec<StateId>>,
    signals: Mutex<Vec<Weak<StateSignal>>>,
    closed: AtomicBool,
}
```

### Frame guards

```rust
struct DependencyFrameGuard { /* restores outer buffer/mode/queue */ }
struct RuntimeFrameGuard { /* restores outer slot/group/statement TLS */ }
```

### Dependency channels

- Compose: StateId -> slot dirty -> recomposition.
- Layout: StateId -> layout_dirty_keys -> remeasure.
- Visual: peek/set_visual -> redraw only.

## Acceptance invariants

1. Where a State is created does not decide where its reactive notifications belong.
2. A State subscribes to the current Composer only after being read by it.
3. After a dependency is removed from a slot, State updates no longer wake the old slot.
4. After a Composer drop, the StateSignal no longer delivers to destroyed queues.
5. Panic/nested compose does not lose the outer RuntimeFrame.
6. layout-only updates are not swallowed by the compose consumption logic.
7. Multiple sets in one consumption cycle produce only one pending StateId, but reads see the latest value.
8. StateSignal notifications do not run the wake callback inside the signal lock; queue dedup enqueue is linearized inside the signal lock and runs no user code.

## Related item: cross-frame reuse of a composition — DONE, and merged

- **Cross-frame reuse of a composition — the prerequisite for measure-time subcomposition.** A
  prototype of "compose during measure + adopt the tree into the arena" was verified feasible
  (composing inside a measure call, adoption with index re-basing, surviving the compose tail, and
  panic safety all have tests). It then stopped at one structural defect: on a later compose generation
  the subcomposition came out EMPTY, the policy reported `0x0`, and that overwrote the size adoption
  wrote. The root cause was observed, not inferred.
  **That prerequisite is now built and in this tree:** the per-node composition survives across frames
  (`SUBCOMPOSITION_CACHE` plus `Composer::prepare_subcomposition_for_recompose`), the adopted subtree is
  re-attached by materialize across both reuse arms, and its two users (`BoxWithConstraints` and
  `TabRow`'s indicator slot) pass their acceptance tests through real `#[composable]` frames. See
  `docs/lookahead-subcompose-feasibility.md` §5b → §5d for the trail and §6/§7 for where every piece
  lives, and `docs/lookahead-probe-handover.md` for the rounds and the attempts ruled out.

## Change log

- Initial: completed the long-term ownerless StateSignal architecture design.
- This round: completed ownerless StateSignal, read subscriptions, cross-Composer fan-out, pending dedup, compose_slot_reads convergence, stale/removed read unsubscription, Composer drop cleanup, and layout-only pending direct consumption.
- Next: add DependencyFrameGuard, Composer RuntimeFrameGuard, panic rollback of newly added subscriptions, nested Composer read isolation, and RuntimeFrame regressions.
- Verification: cargo check -p winia --lib passes; cargo test -p winia --lib -- --test-threads=1 passes with 606 passed; git diff --check passes. cargo fmt --all -- --check still reports format differences in winia-macros/src/lib.rs and other pre-existing/other dirty files; formatting was not run to avoid touching the user's dirty changes.
- Next: add a LayoutTransaction snapshot, restore pending/graph/maps on a failed layout, clean up panic-only layout signal handles, and force a full node remeasure retry; add layout_slot_reads lifecycle regressions.
- Restored this round: retracted the unfinished ComposeTransaction/SlotTable checkpoint experiment, restored the `HashMap<u64, Box<dyn Any>>` persistence semantics of `Slot.remember`, and removed the temporary WINIA_FREE_TRACE/WINIA_STATE_TRACE diagnostics; remember persistence, infinite transition dispose, layout transaction, RuntimeFrame, and the full library suite all pass again. Compose-internal transactions stay open, and the failed experiment is not counted as a completed item.
- Next: add PendingBatchGuard to compose, committing only the consumed batch; new in-frame notifications are not swallowed by the current batch, and a panic restores the consumed IDs; add compose batch and stale-read pending regression tests. This slice does not cover SlotTable/arena/dependency-graph transactions.
- Next: switch the StateSignal/ComposerSubscription/compose/layout reverse maps to u64-backed internal StateIds; StateInner::public_id independently keeps u32, and the animation API stays behavior-compatible. The StateId max-value boundary and focused/full regressions are verified.
- Previous round: coordinated the ComposerSubscription signal retention, Composer drop cleanup, and closed lifecycle with StateSignal subscription under the tracking lock; forbade re-subscribing a closed queue by an in-flight read, and cleared stale pending on close; State focused tests 11 passed.
- This round: added a mixed compose/layout pending regression for `drain_non_compose_collect_layout`, proving the layout classification marks dirty but keeps the mixed ID for compose; added a Composer integration test verifying one State drives recompose and remeasure at the same time; added a State regression for a closed queue clearing stale pending. State focused tests 12 passed; the 610-test full library suite, cargo check --workspace, cargo check -p winia --lib, and git diff --check pass.
- Previous round: added the public `StateId` opaque type, `State::state_id()`, and the raw u64 accessor; the legacy `State::id() -> u32` keeps animation compatibility, and animation caller migration remains open. StateId focused test 1 passed; afterwards the full library suite passed 610.
- This round: a closed ComposerSubscription rejects new notifications/failed-batch restores at the `enqueue()` and `restore_pending()` entrances, preventing a signal snapshot or panic unwind from recreating pending after close; State focused tests 12 passed.
- Previous round: after the closed queue guard, the 610-test full library suite, cargo check -p winia --lib, cargo check --workspace, and git diff --check pass again.
- Previous round: added `rebuild_compose_reverse_deps()`, `rebuild_layout_reverse_deps()`, and debug-only `debug_assert_dependency_graphs()`, plus a forward-to-reverse graph regression; the canonical reverse map slice is verified.
- Previous round: `ComposerSubscription::enqueue()` returns acceptance; StateSignal computes wake only for live queues that actually accepted the notification, and notify/handshake clean up rejected closed subscribers; added the closed subscriber cleanup regression.
- This round: added `ComposeDependencyTransaction` and `test_compose_late_cleanup_panic_restores_dependency_graph`; a late cleanup panic restores the previous successful frame's dependency maps/subscriptions and cleans up failed-frame pending. The 612-test full library suite, cargo check -p winia --lib, cargo check --workspace, and git diff --check pass.
- Next: add `ComposeRuntimeTransaction`/`ComposeRuntimeSnapshot`, restoring non-owning runtime context such as path/child_counters/dirty_keys/scope_source_stack/key_override_stack/entered_compose_keys/reused_nodes on panic (SlotTable/arena/remember/on_remove remain the explicitly kept boundary, holding `Box<dyn Any>` and user callbacks, see composer.rs:815-817). In the same round, multi-window context isolation was completed: AdaptiveContext per-Composer (adaptive size), LifecycleState per-Composer (window lifecycle flags), FocusRequest window_id + CURRENT_FOCUS_WINDOW TLS (FocusRequester per window), PerWindow::modifiers (App modifier keys), SelectionRegistrar dropping the global ACTIVE_REGISTRAR in favor of CompositionLocal scoping, DebugRuntime + per-window screenshot/event queues, animation_state_ids per-Composer + clear_animations_for_states (animation registry lifecycle), and debug begin_session/end_session. The 620-test full library suite and cargo check -p winia --lib pass (cargo test -p winia --lib -- --test-threads=1 measured 620 passed, 0 failed).
- Unfinished: the full Composer SlotTable/arena/remember/on_remove transaction rollback, the strict frame batch proof, precise recursive measure parent attribution, the animation API migration from legacy u32, and the modifier builder side-effect migration.
- This round (docs): the lookahead/subcompose experiment branch `exp/lookahead-probe` is frozen at `6551334` (its `BoxWithConstraints` reads `[0,0]` for itself in a real window, so it is not merged); the handover entry `docs/lookahead-probe-handover.md` is written on that branch; v2 records only the status and the entry point, not the branch code.
