# Winia v2 Low-Level Architecture Audit

> ⚠ **Historical record — the round of 2026-08-26, kept as written.** This is a
> snapshot log of one audit pass, not a description of the tree today. The
> *mechanisms* in §2 and §3 (dependency frames, the layout transaction retry, the
> canonical reverse graph) are still what the code does; the *paths and numbers*
> are not. Read `core/` as `runtime/`, `ui/` as `components/`, `ui/font.rs` as
> `text/font.rs`; the test count it records (612, then 639) is 1255; the ui_test
> count (14 → 17) is 92; `winit` is 0.31.0-beta.3, not beta.2. The fix-order
> checklists are the record of what was done *then*, and the files they name have
> moved since the `ui/` → `components/` restructure.
>
> The rest of the `docs/*-round.md`, `*-progress.md`, `*-gap*.md` and
> `*-handover.md` files are the same kind of note and carry the same caveat.
>
> Status: architecture audit and incremental fix tracking. This round only modified the ownerless State/frame target files and this audit document; existing dirty worktree changes were not rolled back.
> Scope: D:/Projects/winia, v2 branch; the working tree is observed as origin/v2 ahead 41.
> Findings: 3.1 owner TLS leak is fixed by the ownerless StateSignal base slice; 3.2/3.4 already have RuntimeFrame, layout-only, and layout transaction retry base slices; 3.9/6.1/6.2/6.3 are fixed by multi-window context isolation; 3.10/6.4/6.5 are partially fixed; of the three Phase 1 items (ownership and recovery boundaries), item 2 (guard system) and item 3 (dependency convergence) are complete, while item 1 (per-Window context) still has three global singleton leftovers in debug events/animation tables/event loop — after evaluation, 2 are inherently global and 1 is cosmetic cleanup, all decided not to be cleaned further (reasons in §11 checklist); Phase 2 (coordinates/reuse/LayoutNode), Phase 3 (LazyList/TextField — of which the by-key height cache is implemented, see §Phase 3.1), Phase 4 (CompositionLocal/Theme/E2E), and other risks remain open.

## 1. Baseline and Verification Status

### 1.1 Workspace

Workspace `Cargo.toml:1-17` currently contains winia, winia-macros, skiwin, and material-shapes. Main dependencies include winit 0.31.0-beta.2, skia-safe/skia-bindings 0.99.0, parking_lot, log, and thiserror.

`README.md:1-93` positions Winia as a Compose-inspired, pure-Rust declarative GUI: winit handles windows and events, Skia handles drawing, the Composer handles incremental composition, and layout and rendering are separated.

`winia/src/lib.rs:11-36` declares core, unit, font, icon, modifier, layout, ui, text, render, animation, nested_scroll, app, effect, input, and debug; `winia/src/ui.rs:6-45` declares the UI module and re-exports public components at `winia/src/ui.rs:47-146`.

### 1.2 Verification Performed

- `cargo check --workspace`: passed, with many warnings.
- `git diff --check`: passed.
- `cargo test -q -p winia --lib -- --test-threads=1`: passed, 612 passed; covers ownerless State, public `State::state_id()`/u64-backed StateId and legacy u32 compatibility, StateSignal revision handshake, unsubscribe linearization, closed subscriber cleanup and wake acceptance, DependencyFrameGuard, RuntimeFrameGuard, nested Composer, mixed compose/layout pending, canonical reverse graph, compose dependency rollback, compose pending batch, layout-only, layout graph transaction retry, and existing UI regressions.
- `cargo check -p winia --lib`: passed, still with many pre-existing warnings.
- `cargo fmt --all -- --check`: previously reported formatting differences in other dirty files; the formatter was not run this round to avoid touching user changes. `git diff --check`: passed.
- The pre-existing animated_size full-suite parallel/time-sensitive failures (actual 148.4219, expected 200.0) remain recorded as a residual risk; the animation implementation was not modified this round.

### 1.3 Known Migration Leftovers

- `winia/examples/navigation_bar_demo.rs:71` still calls the removed `.layout(...)`; cross-check against the current `.icon_position(...)` API.
- `winia/tests/visual_matrix.rs:470` still calls the removed `.layout(...)`; cross-check against the current `.icon_position(...)` API.
- `docs/navigation-bar.md:15` still uses Horizontal, while the current enum is NavigationItemIconPosition::Start.

## 2. Overall Architecture and Data Flow

### 2.1 Declaration to Frame

```text
user closure / #[composable]
        |
        v
ComposeCtx + Composer
  SlotTable, remember, stable key, dependency recording
        |
        v
Slot / NodeDesc description tree
        |
        v
materialize
  Skip restore, LayoutNode arena reuse, on_remove lifecycle
        |
        v
LayoutNode arena
  Constraints -> measure -> place -> cached_constraints
        |
        v
render::render
  Skia Canvas, Modifier drawing, scroll clip/translate, children
        |
        v
winit RedrawRequested / Vulkan-GL-CPU backend
```

Main path for a single state update:

```text
State::get()
  -> register_dependency()
  -> GROUP_STACK / ACTIVE_SLOT_KEY
  -> slot_deps or layout_deps

State::set/update()
  -> StateSignal's live ComposerSubscription weak-subscription queue
  -> pending StateId dedup + wake event loop
  -> compose/layout consumed by dependency channel
  -> slot dirty / layout_dirty_keys
  -> materialize()
  -> layout()
  -> render()
```

### 2.2 Macros and Composition

`#[composable]` at `winia-macros/src/lib.rs:383-455` validates the ctx parameter, generates a stable scope hash from the function signature and source location (`winia-macros/src/lib.rs:422-428`), then injects the start_scope_callchain and enter_stmt RAII guards. ScopeGuard/StmtGuard live at `winia/src/core/composer.rs:24-54`.

app_root, run_app, and compose live at `winia-macros/src/lib.rs:458-495`; the root closure transform at `winia-macros/src/lib.rs:612-671`; keyed_stmt/composable_keyed at `winia-macros/src/lib.rs:497-609`. Call sites without macro injection and without ctx.key may fail to produce a stable key at runtime.

ComposeCtx<'a> lives at `winia/src/core/composer.rs:123-125` and strictly holds &mut Composer. remember, remember_at_key, and next_key live at `winia/src/core/composer.rs:134-182`; the scope API at `winia/src/core/composer.rs:184-237`; enter_stmt, key, and changed at `winia/src/core/composer.rs:239-329`.

### 2.3 Stable Key and SlotTable

The stable key logic lives at `winia/src/core/composer.rs:1128-1227`: ctx.key takes priority, then the macro-injected scope source, statement id, and iteration position, mixed further via a per-base counter and mix_key. The production path panics at `winia/src/core/composer.rs:1189-1197` when no stable source exists, instead of degrading silently. Nested loops may still need an explicit ctx.key.

Slot, NodeDesc, and SlotTable live at `winia/src/core/composer.rs:568-699`. Slot persists remembered values, children, dirty, children_count, is_scope, params, desc, visited, skip_modifier, skip_policy, and more. start_slot lives at `winia/src/core/composer.rs:866-915`, reset/truncate at `winia/src/core/composer.rs:936-953`, and dirty propagation at `winia/src/core/composer.rs:956-989`.

start_restartable_group/end live at `winia/src/core/composer.rs:1310-1427`. Clean only Skips when parameters, modifier.param_eq, and the prev node cache all match; Skip does not run content but keeps the slot structure; Enter cleans up old child slots that were not visited. The core invariant is that push/pop for every scope/group/node must pair strictly, even when hitting Skip, early return, or panic.

### 2.4 State and Dependency Routing

State currently lives at `winia/src/core/state.rs:14-445`: Arc<StateInner<T>>, parking_lot::RwLock, StateSignal, and ownerless State::new. StateSignal uses a u64-backed StateId and a revision handshake; State::state_id() exposes that migration identity, while State::id() and animation callers still use a separate public_id u32 compatibility layer. get registers dependencies, peek does not; set dedupes via PartialEq; update always notifies; set_silent only changes the value; set_no_wake notifies without waking; set_visual only changes the visual value.

Dependency buffers, modes, and the recorder queue live at `winia/src/core/state.rs:448-641`. State::get picks the nearest GROUP_STACK scope or ACTIVE_SLOT_KEY via `winia/src/core/composer.rs:146-165` and builds a StateSignal weak subscription on the current ComposerSubscription; DependencyFrameGuard restores the outer recorder on nested compose/layout or panic. The StateSignal revision handshake back-fills pending when reads/subscriptions interleave with set(), so the read-time subscription race cannot lose one invalidation; wake fires only when a live ComposerSubscription exists.

The old STATE_OWNER_QUEUE, STATE_QUEUE_MAP, STATE_SUBSCRIBERS, and COMPOSER_REGISTRY are removed from the production path. StateSignal owns its subscription list; ComposerSubscription maintains deduplicated pending StateIds, weak references to read signals, and a closed lifecycle gate; Composer drop, read-set convergence, and the next successful frame after a panic cancel stale subscriptions; a closed queue is not re-subscribed by in-flight reads, and closing clears leftover pending; `enqueue()`/`restore_pending()` also reject later writes to a closed queue, and StateSignal wakes only for queues that actually accept the notification.

Compose-mode dependencies form slot dirty at `winia/src/core/composer.rs:1757-1799` and replace the read set of Entered slots via compose_slot_reads; layout-mode dependencies form layout_dirty_keys at `winia/src/core/composer.rs:1987-2082`, and layout() can consume layout-only pending directly. The compose consumption batch is held by PendingBatchGuard at `winia/src/core/composer.rs:1290-1324`: new in-frame notifications after the drain stay queued, and panic restores consumed IDs; `drain_non_compose_collect_layout` keeps mixed IDs that belong to both compose/layout; this is not a SlotTable/arena transaction. The Composer RuntimeFrameGuard has isolated GROUP_STACK/STMT_STACK/ACTIVE_SLOT_KEY, and the nested Composer base path is verified; layout() now has a LayoutTransaction snapshot that can restore pending, the layout graph, prev maps, node tree state, and scroll limits, and forces a full re-measure of the failed frame; compose internal transactions and the full layout reverse graph remain unfinished.

### 2.5 Materialization, Layout, and Coordinates

DescNode lives at `winia/src/core/materialize.rs:11-42` and carries key, skip, modifier, policy, on_remove, focus, IME, selection, direction, and children. materialize/materialize_node live at `winia/src/core/materialize.rs:48-267`: Enter reuses or creates nodes, Skip restores from prev_node_by_key, the current structural check is mainly the direct children count, and direction/focus/IME/selection captured during composition travel through desc.

LayoutNode lives at `winia/src/layout/node.rs:128-202`, NodeArena at `winia/src/layout/node.rs:365-485`, and MeasurePolicy at `winia/src/layout/node.rs:487-508`. measure_node lives at `winia/src/layout/node.rs:1338-1649`: a cache hit skips measurement; otherwise it resolves size, min, required, padding, fill, scroll, the measure policy, place, RTL, Text/Image/RichText, and aspect ratio, then updates the cache.

LayoutNode.position is a parent-relative coordinate. render accumulates position at `winia/src/render.rs:597-603`, and scroll is handled at `winia/src/render.rs:975-1028` via clip and translate(-offset). hit_test and scene_to_node_local live at `winia/src/layout/node.rs:512-619`, and node_abs_position at `app.rs:2635-2648` reuses the same scroll space. graphics_layer only affects drawing and does no inverse-transform hit testing; that is the current explicit policy.

## 3. Major Risk List

### 3.1: State owner TLS leak (base slice fixed)

The original problem was in the old `winia/src/core/composer.rs:137-141`, `winia/src/core/composer.rs:171-176`, `winia/src/core/composer.rs:397-405`, and `winia/src/core/state.rs:45-56`: State::new inherited the creator's TLS owner. The current production path uses ownerless State::new; StateSignal builds ComposerSubscription from the actual reads of State::get, and the old creator-owner routing is deleted.

Covered by tests for cross-Composer fan-out, explicit unsubscribe, stale read removal, Composer drop, layout-only pending, nested dependency frames, and nested Composer. StateId is now a public opaque u64-backed newtype, with State::state_id() as the migration entry point; StateInner::public_id independently keeps the u32 animation compatibility layer of the public State::id(). Remaining risk: the Composer's internal slot/dependency tables are not yet transactional, and the animation API has not finished migrating away from legacy u32.

### 3.2 HIGH: GROUP_STACK leftovers after panic

Location: `winia/src/core/composer.rs:62-123`, `winia/src/core/composer.rs:1838-1954`, `winia/src/core/state.rs:460-612`. The Composer::compose/layout entries establish a RuntimeFrameGuard that saves and clears GROUP_STACK, STMT_STACK, and ACTIVE_SLOT_KEY; DependencyFrameGuard likewise isolates DEP_BUFFER, DEP_MODE, and RECORDER_QUEUE. The panic Drop restores the outer TLS/recorder and cancels signal subscriptions added by the failed frame.

Residual risk: the compose path now has the narrow ComposeDependencyTransaction, which can restore dependency maps, signal subscriptions, and failed-frame pending after a late cleanup panic; scope_source_stack, key_override_stack, SlotTable, arena, and remember/on_remove are still not one unified transaction. The layout path has a LayoutTransaction rollback, but deeper side effects that depend on nested/user policies still need continued verification. A broad ComposeTransaction/SlotTable checkpoint experiment was withdrawn because it broke remember persistence and infinite-transition dispose; a full compose transaction must not be marked complete. catch_unwind at `app.rs:951-995` remains the outer render protection.

### 3.3 HIGH: slot_deps append-only, never converges

The base problem is fixed: `winia/src/core/composer.rs:1757-1799` now maintains compose_slot_reads; an Entered slot has its read set replaced with this frame's reads, a Skip subtree keeps the old set, and removed/stale keys are unsubscribed via ComposerSubscription::retain_signals. The new test_compose_read_removal_unsubscribes_stale_state covers conditional read removal.

Remaining boundary: nested compose recorders and base TLS are isolated; `rebuild_compose_reverse_deps()`/`rebuild_layout_reverse_deps()` now rebuild the reverse maps from canonical forward graphs, with a debug invariant checking drift; but full bidirectional incremental updates, transaction rollback, and precise recursive attribution are still not implemented.

### 3.4 HIGH: layout-only State cannot drive layout on its own

The base problem is fixed: layout() at `winia/src/core/composer.rs:1987-2082` consumes layout-only pending first, marks layout_dirty_keys from layout_deps, then measures; recompose() also handles layout-only IDs before deciding whether to compose. The new test_layout_only_pending_consumed_without_recompose covers the direct layout path.

Remaining boundary: a State with mixed compose/layout dependencies keeps its pending for compose to consume; layout-only consumption is atomically classified inside the ComposerSubscription lock, a failed layout restores the consumed pending and fully re-measures on retry; compose has gained panic recovery for the consumed batch and retention of in-frame new notifications, but the full batch semantics of compose/layout, concurrency boundaries, and a unified transaction remain to be formalized.

### 3.5 HIGH: LayoutNode reuse leaves stale semantic fields

Location: `winia/src/core/materialize.rs:167-219`, `winia/src/core/materialize.rs:226-257`, `winia/src/layout/node.rs:145-202`. Reusing a node updates modifier, direction, policy, on_remove, slot_key, and dirty, but fields such as cursor_callback, ime_callback, composing_range, display_focused, and registrar are not cleared every time. (The `selection_range` field was deleted in Phase 3.4 — dead code cleanup, see §Phase 3.4.)

has_text_content, has_richtext_content, and has_image_content are initialized only in LayoutNode::new and restore_from(); materialize currently assigns n.modifier directly without syncing these flags. measure_node at `winia/src/layout/node.rs:1554-1605` depends on them to choose the text, image, or plain leaf path. parent_id and scroll metadata should also be explicitly reset in a unified update path.

Recommendation: build a unified LayoutNode::reset/update_from_desc that handles all content types, IME, cursor, selection, interaction, scroll metadata, and parent-child relationships.

### 3.6 HIGH: PointerEvent.position ignores ancestor scroll

Location: `winia/src/layout/node.rs:555-619`, `winia/src/app.rs:2635-2648`, `winia/src/app.rs:2678-2708`. hit_test, scene_to_node_local, and node_abs_position subtract ancestor scroll offsets, but dispatch_ptr_event only accumulates node.position. Custom PointerEvents, dragging, and capture coordinates inside scroll containers are therefore wrong.

### 3.7 HIGH: MouseWheel/debug Scroll do not pick the target by mouse position

Location: `winia/src/app.rs:571-587`, `winia/src/app.rs:1233-1240`, `winia/src/app.rs:1540-1547`. MouseWheel drops the cursor position, and find_scroll_target only searches for an axis-matching scroll node in the tree's reverse child order. Two side-by-side scroll areas may scroll the wrong target, and the debug Scroll cannot express a hit position.

Recommendation: record each window's last PointerMoved logical coordinates, hit-test first on wheel, then run nested scroll along the hit path, and test the ancestor handoff after the child reaches its boundary.

### 3.8 HIGH: Nested fling consumption amounts and callback order incorrect ✅ Resolved (code comments are authoritative; document retroactively confirms)

Location: `winia/src/app.rs:1464-1537` (old line numbers; the current `dispatch_nested_scroll_fling`
is at `app.rs:1575-1665`). All three items listed by the audit are handled in the current code:

1. "The target itself should not enter the post chain" — the current code **deliberately includes the target** (comment at `app.rs:1607-1609`):
   TopAppBar-style connections attach to the scroll container node itself and rely on `on_post_fling`
   to spring back/reset; excluding it would break them (see scaffold_demo/fixture_nested_scroll). The audit recommendation
   conflicts with the current design; the code wins.
2. "`child_velocity` should be the remainder" — the current `child_velocity = remaining`
   (`app.rs:1610`) is already the remainder after pre consumption. ✅
3. "Boundary handoff passes the remainder" — the current boundary callbacks pass `remaining_velocity`
   (`1630/1650`), `consumed_by_child = start − remaining` (`1626/1647`); comments
   `1611-1614` note review C1 fixed this. ✅

Verification: the `fixture_nested_scroll` + TopAppBar collapse behavior test is green in the full 742.
Checklist item 3 of Phase 2.3 is closed in sync (see §11).

### 3.9 HIGH: FocusRequester requests carry no WindowId ✅ Fixed (uncommitted changes)

Location: `winia/src/modifier.rs:2193-2220`, `winia/src/app.rs:902-929`. FOCUS_REQUESTS was a process-level Vec<u64>; any window's RedrawRequested consumed all requests. A request from window B could be consumed and dropped by A first.

Current status: `FOCUS_REQUESTS` is now `Vec<FocusRequest{ window_id, id }>` (modifier.rs:2200-2205); `FocusRequester::new()` records the current window via the `CURRENT_FOCUS_WINDOW` thread-local (modifier.rs:2195-2220); `take_focus_requests()` consumes only requests matching the current window and keeps other windows' requests; app.rs binds the window context inside recompose_layout_render via `composer.focus_window(window_id)`. New tests `test_focus_requests_are_window_scoped`, `test_focus_requester_restores_window_context` (modifier.rs:2281-2312).

### 3.10 HIGH: SelectionRegistrar fallback is process-global last-writer-wins ✅ Fixed (uncommitted changes)

Location: `winia/src/components/selection_container.rs:206-212`, `winia/src/components/selection_container.rs:244-269`, `winia/src/app.rs:2341-2345`, `winia/src/render.rs:836-845`. ACTIVE_REGISTRAR was overwritten when a SelectionContainer built, but the exit did not restore/clear it; click and render fallbacks for unregistered nodes could reach the registrar of another window or another nested container.

Current status: the global `ACTIVE_REGISTRAR` is deleted; the fallbacks at render.rs:836/841/926 and app.rs:2357 now use only the node-local `registrar` (Option) and no longer fall back to a global; SelectionRegistrar is scoped via the `LOCAL_SELECTION_REGISTRAR` CompositionLocal provides (new test `test_local_selection_registrar_scopes_to_provides`).

### 3.11 HIGH: TextField cursor blink task bypasses the lifecycle

Location: `winia/src/components/text_field.rs:1010-1049`; the corresponding lifecycle-safe API lives at `winia/src/effect.rs:22-201`. TextField directly tokio::spawns an infinite loop with no remember_coroutine_scope, LaunchedEffect, or on_remove cleanup. After a TextField is removed the task may still poll every 100ms and hold the State/interaction source; environments without a Tokio runtime may also fail at build time.

## 4. LazyList, Scroll, and Layout Cache Risks

### 4.1 Same-total data changes reuse wrong heights

Location: winia/src/layout/lazy.rs:494-516 and winia/src/layout/lazy.rs:603-617. `ItemHeightCache` stores heights BY INDEX and `last_known_first_key` is only corrected when `total_changed` fires, so a same-total replacement, a reorder, or changed key contents keep the old heights — which makes `prefix_height`, `visible_range` and the first-visible anchor wrong.

### 4.2 The measure correction may not trigger the next composition round

Location: winia/src/layout/lazy.rs:693-769 and winia/src/layout/lazy.rs:847-908. The composition window is registered from ESTIMATED heights and the measure writes the real ones back; when `first_visible_index`/`offset` keep their values but the window's END changes, the new items may never be composed.

### 4.3 Reverse LazyList first-frame content height is stale

Location: `winia/src/layout/node.rs:1436-1487`, `winia/src/render.rs:697-712`. The content height is read from the previous frame or 0 before measure, and the real value is written only after measure; this can affect the first-frame reverse translate, max offset, and the first input clamp.

### 4.4 Scroll metadata is not in CachedNode

Location: `winia/src/layout/node.rs:204-265`, `winia/src/layout/node.rs:1436-1473`. viewport, content height/width, and reverse are not in CachedNode; after a modifier or constraint semantics change, clean/stub nodes may keep being used by render, hit testing, or input clamps until the next real measure.

### 4.5 Flex spacing is inconsistent for zero-size children

At: winia/src/layout/flex.rs:169-185, winia/src/layout/flex.rs:204-268. Phase 1 counts only the children whose size was non-zero at the time it measured them, while the final `total_spacing` is computed over every child. A zero-sized node therefore makes the remaining-constraint arithmetic and the final placement disagree about spacing.

## 5. TextField, IME, and Selection Risks

### 5.1 IME candidate rectangle may be offset

Location: `winia/src/app.rs:996-1062`, `winia/src/render.rs:826-930`. The center/right x_off in app.rs uses the input leaf's full width and intrinsic width; render.rs uses content_x/content_w with padding subtracted. For non-left-aligned TextFields with padding, the candidate box may disagree with the drawn cursor.

### 5.2 Undo snapshots lack composing_range

Location: `winia/src/components/text_field.rs:91-132`, `winia/src/components/text_field.rs:134-146`, `winia/src/components/text_field.rs:1779-1828`. The UndoManager saves only the String and selection; when preedit/commit/undo interleave, the composing range cannot be restored.

### 5.3 Preedit cursor unit is unspecified

Location: `winia/src/components/text_field.rs:1803-1815`. The text and composing_range use UTF-8 byte offsets, but the platform cursor value is added directly to the byte position. CJK, emoji, or UTF-16/code-unit offsets may land on non-character boundaries.

### 5.4 Deleted range has no defensive clamp

Location: `winia/src/components/text_field.rs:37-75`. The Inserted path clamps, but Deleted calls text.drain(range) directly; a stale selection/IME/registrar range causes a string boundary panic.

### 5.5 Selection has two state sources

Location: `winia/src/render.rs:836-859`, `winia/src/components/text_field.rs:1832-1869`. The registrar selection updates first during dragging, while value/selection_range usually syncs only on pointer-up; render draws two sets of highlights, which may duplicate or regress during recomposition or blink ticks. (⚠ The "two sets of highlights" description here is **inaccurate** — the second highlight (reading `node.selection_range`) is dead code that never executes and was deleted in Phase 3.4; the state-side dual source (value vs registrar) still exists, see §Phase 3.4.)

### 5.6 Focus restore may keep a stale focused_id

Location: `winia/src/app.rs:240-257`, `winia/src/app.rs:347-358`, `winia/src/app.rs:801-857`. When the tree temporarily has no focused node, the old focused_id is kept; later KeyboardInput/IME still uses the old id; after slot keys are re-bound, focus/IME may even be delivered to an input node with different semantics.

## 6. Multi-Window and Context Boundaries

### 6.1 adaptive is a thread-local singleton ✅ Fixed (uncommitted changes)

Location: `winia/src/layout/adaptive.rs:12-39`, `winia/src/app.rs:320-343`, `winia/src/app.rs:1315-1331`. WINDOW_SIZE and WINDOW_SIZE_STATE have one copy per thread, and each window's compose overwrites the previous window's values. The current synchronous single-threaded path looks workable, but async reads, future parallel compose, or deferred callbacks would see the wrong window size.

Current status: a per-Composer `AdaptiveContext` (adaptive.rs:17-77) plus `AdaptiveContextGuard`/`enter_context` is introduced; the composer holds an `adaptive` field (composer.rs:1576), injected at the compose/layout entries. The old `WINDOW_SIZE`/`WINDOW_SIZE_STATE` thread-locals are demoted to `FALLBACK_*` (pure-test fallback only, no reactivity). New test `nested_composers_keep_adaptive_context_isolated`.

### 6.2 App modifier state is globally shared ✅ Fixed (uncommitted changes)

Location: `winia/src/app.rs:412-425`, `winia/src/app.rs:571-584`, `winia/src/app.rs:662-674`, `winia/src/app.rs:728-744`. AppState has a single modifiers, so A's ModifiersChanged changes B's wheel, pointer, and keyboard semantics.

Current status: `AppState::modifiers` is deleted in favor of `PerWindow::modifiers` (app.rs:108); `ModifiersChanged` writes the current window's `pw.modifiers` (app.rs:735); wheel/pointer/keyboard all use `pw.modifiers` (app.rs:582/640/676/719/746).

### 6.3 Window lifecycle flags are globally shared ✅ Fixed (uncommitted changes)

Location: `winia/src/app/window.rs:12-16`, `winia/src/app/window.rs:84-110`, `winia/src/core/composer.rs:1444-1445`, `winia/src/app.rs:315-316`. WINDOW_REBUILT and PENDING_REMOVE_ID are thread-level singletons; interleaved window compose/recycling may suppress or mis-consume another window's close events.

Current status: the `WINDOW_REBUILT`/`PENDING_REMOVE_ID` thread-locals are deleted in favor of per-Composer `LifecycleState` (window.rs:27-52, Arc<AtomicBool>/Arc<AtomicU64>); the composer holds a `lifecycle` field (composer.rs:1574), `reset_for_compose` at the compose entry; `process_detached` processes windows one by one via each composer's `pending_window_close_id()`. New test `test_window_lifecycle_isolation_per_composer` (composer.rs:2508).

### 6.4 The global animation registry is not window-level 🔶 Partially fixed (uncommitted changes)

Location: `winia/src/animation.rs:35-39`, `winia/src/animation.rs:129-186`, `winia/src/app.rs:431-446`, `winia/src/app.rs:897-901`. Animations from any window join the global update_animations and scheduling; during window close, animations also rely on explicit dispose/on_remove cleanup. A global test table causes time sensitivity and cross-interference.

Current status: the registry is still the global `ACTIVE_ANIMATIONS`/`ACTIVE_COLOR_ANIMATIONS` (animation.rs:38-39), and `AnimationInstance::state_id() -> u32` is still u32; the uncommitted changes add `clear_animations_for_states(&[u32])` (animation.rs:43-50) plus per-Composer `animation_state_ids` (composer.rs:1578), and Composer drop cleans up its own animations (new test `composer_drop_cleans_owned_animation_without_touching_other_composer`), mitigating cross-Composer leaks; the global registry + time-sensitive test table problem remains.

### 6.5 Focus request, debug queue, and screenshot are all singletons 🔶 Partially fixed (uncommitted changes)

FocusRequester, the debug event queue, the screenshot flag/pixel buffer, the event loop proxy, and the shutdown flag live at `winia/src/modifier.rs:2193-2220`, `winia/src/debug.rs:17-52`, `winia/src/debug.rs:137-159`, and `winia/src/app.rs:1358-1372` respectively. Debug events are consumed only by the parent window, see `winia/src/app.rs:1088-1255`; the WebSocket ok click/ok key returns before the actual hit test, recomposition, and drawing, see `winia/src/debug.rs:334-376`.

Current status: FocusRequester now carries window_id (see 3.9). debug.rs is refactored into a unified `DebugRuntime` struct that gathers wake_callback/event_loop_proxy/shutdown (debug.rs:22-67) plus `begin_session`/`end_session`; screenshots become a per-window `SCREENSHOT_TARGET` plus a per-window `pixel_frames` HashMap; the event queue becomes `(u64, DebugEvent)` with a target window, routed per window via `take_queued_events(window_id)`/`queued_event_targets()`; the lib.rs no-debug stubs are updated in sync. Remaining: the WebSocket screenshot still waits a fixed 100ms with no frame sequence (see §8).

## 7. CompositionLocal, Theme, and Density

The core CompositionLocal implementation lives at `winia/src/core/composition_local.rs:13-93`: thread-local SLOTS, synchronous provides, rposition lookup, and PopGuard panic cleanup. Synchronous nesting is itself correct, but after the provider exits, async tasks and the render phase see only the default value, so direction, theme, density, and the like must be captured during composition.

The Theme provider lives at `winia/src/theme.rs:254-367`, the Density provider at `winia/src/unit.rs:346-357`.

### 7.1 ScaleFactorChanged does not trigger composition automatically

Location: `winia/src/app.rs:618-623`, `winia/src/components/text.rs:225-279`, `winia/src/components/rich_text.rs:81-97`. ScaleFactorChanged updates scale_factor and request_redraw but does not mark the composer dirty; values such as TextUnit::Px are converted during composition and written into the modifier, so scale-only changes may keep the old logical size.

### 7.2 The render phase reads the default Theme

Location: `winia/src/render.rs:854-855`, `winia/src/render.rs:919-920`. Render happens after the with_theme provider exits, so WiniaTheme::colors() at these two sites returns the default theme; selection highlights and composing underlines may ignore window/subtree custom themes.

## 8. Render, Backend, and Debug

The render::render entry lives at `winia/src/render.rs:20-22`, the main traversal at `winia/src/render.rs:595-1042`, ordered backdrop blur, graphics layer, shadow, modifier drawing, scroll clip/translate, children, ripple/focus. Backdrop blur lives at `winia/src/render.rs:1174-1274`, using a device-space snapshot, a 3*sigma margin, surface clamp, CropRect blur, and inverse-matrix draw-back; rotated ancestors or the node's own graphics transform remain approximation limits.

Backend selection goes through the `skiwin::SkiaWindow` enum, which `app` holds instead of a concrete
`VulkanSkiaWindow`, and `SkiaWindow::new` falls back Vulkan → GL → CPU when a backend cannot
initialise (`docs/rendering-backends.md`). Initialisation failures return `SkiwinError` rather than
panicking or calling `exit(1)`. Per-frame recovery is still fatal in debug builds: Vulkan
acquire/device-loss at skiwin/src/vulkan/renderer.rs:269-295. CPU resize/present errors now log and
drop the frame instead of panicking.

The RedrawRequested catch_unwind lives at `winia/src/app.rs:951-995`; after 30 consecutive panics render is disabled, see `winia/src/app.rs:983-994`. This strategy prevents panic storms but merges recoverable user content panics with backend failures into a permanent render stop.

The UI tree is hand-assembled at `winia/src/debug.rs:168-228`. TextContent is escaped, but the tag is inserted directly at `winia/src/debug.rs:185-190`; a testTag containing quotes, backslashes, or control characters generates invalid JSON.

Screenshot status: the uncommitted changes replaced the single bool with a per-window `SCREENSHOT_TARGET` plus a per-window `pixel_frames` HashMap (see 6.5); the multi-window/continuous request merging problem is fixed; but the WebSocket screenshot still waits a fixed 100ms (debug.rs:378-388) with no frame sequence and may return the previous frame.

## 9. Key Invariants

1. State, FocusRequester, SelectionRegistrar, adaptive size, debug events, Window lifecycle, and animations must be explicitly bound to a Composer or WindowId.
2. After a panic, GROUP_STACK, STMT_STACK, scope_source_stack, key overrides, DEP_MODE, DEP_BUFFER, and the recorder queue must all be restored together.
3. slot_deps and layout_deps must converge by actual read lifetime; node removal must unsubscribe dependencies.
4. LayoutNode reuse must clear IME, cursor, selection, interaction, scroll metadata, parent_id, and content-kind flags.
5. Skip restore must verify the key, the direct child structure, and semantic identity; it cannot rely on child count alone.
6. render, hit testing, PointerEvent.position, scene_to_node_local, node_abs_position, and scroll clip/translate must share one coordinate transformation.
7. The LazyList's "estimate at composition -> correct at measure" must guarantee that after correction the window is finally recomposed and includes all visible items.
8. Overlay click capture should store a stable overlay id, not a vector index; the field currently lives at `winia/src/app.rs:98-101`.
9. set_visual and dynamic drawing closures only guarantee that the next reliable redraw uses the new value; the animation scheduler must ensure redraws are not throttled or swallowed by cross-window state.
10. CompositionLocal is valid only inside the provider's synchronous closure; async tasks and render must not depend on the provider's current value and must capture a snapshot or pass context explicitly.

## 10. Minimal Verification Matrix

### 10.1 Composer/State

- owner TLS: create a plain State after remember and confirm it does not notify the old Composer.
- panic recovery: panic inside a scope/group/node, recompose, and confirm the dependency targets and GROUP_STACK are restored.
- dependency unsubscribe: after A's dependency is removed, set(A) no longer recomposes the old slot.
- nested compose: the outer dependency survives a call into the inner Composer.
- layout-only: changing only a measure State must also re-measure on direct layout.
- same-key replacement: when the child count matches but a semantic node is replaced, the old state is not reused.
- duplicate key: fail fast before the cache write; a silent HashMap overwrite is not allowed.

### 10.2 Layout/Scroll/Input

- Two side-by-side scroll containers with the mouse over the left and right areas respectively: the wheel changes only the hit area.
- After a nested scroll child reaches its boundary, hand the remaining delta/velocity to the ancestor in a defined order.
- A three-level nested fling recorder checks pre/post identity and consumed_by_child.
- PointerEvent.position inside scroll matches the rendered local coordinates.
- The reverse LazyList's direction and clamp stay consistent across the first frame, wheel, drag, and fling.
- LazyList reorder/replace with the same total keeps the correct anchor for heterogeneous item heights and stable keys.
- Row/Column/LazyList geometry is stable with zero-size children plus spacing.
- Node metadata fully refreshes after scroll/non-scroll and Text/Image/RichText switches.

### 10.3 TextField/IME

- For centered/right-aligned TextFields with padding, compare the drawn cursor with the IME candidate rect.
- CJK/emoji preedit: verify the cursor unit, composing range, and replace_range boundaries.
- preedit -> undo/redo -> preedit update: verify composing_range.
- A stale selection/IME range must not make TextChange::Deleted panic.
- Triggering blink/recompose during drag selection must not double or regress the highlight.
- After a focused TextField is removed/replaced, keyboard and IME events must not be sent to the old id.
- The blink task stops after a TextField is removed; the contract is explicit without a Tokio runtime.

### 10.4 Multi-window/Debug

- A/B windows interleaving compose: adaptive size, SelectionRegistrar, modifier keys, and FocusRequester do not pollute each other.
- After B.request_focus triggers an A redraw first, B can still take focus afterwards.
- Each window has an independent debug event queue, target window, and screenshot sequence.
- Tree JSON stays parseable when a custom testTag contains quotes, backslashes, or newlines.
- resize/DPI-only events update Px text and layout.
- No leftover tree overlay entries after overlay open/close/host close.
- After backend OutOfDate/device-loss, the window can rebuild or report an explicit render-stopped state.

## 11. Recommended Fix Order

### Phase 1: Ownership and Recovery Boundaries (current status: 🔶 partially complete)

1. [x] Introduce per-Composer/per-Window context, consolidating the State owner, adaptive, focus, selection, debug events, and Window lifecycle.

   **Completed**:
   - State owner: `ComposerSubscription` is held independently per Composer (state.rs:37); `compose_slot_reads`/`layout_slot_reads`/`slot_deps`/`layout_deps` (composer.rs:1563-1575) are all Composer fields.
   - adaptive: `Composer::adaptive` (composer.rs:1597) + `AdaptiveContext` (adaptive.rs:17), pushed/popped via `enter_context` during compose/layout.
   - focus: `FocusRequester` carries `window_id` (modifier.rs:2248), `CURRENT_FOCUS_WINDOW` TLS isolation, `take_focus_requests` filters by window.
   - selection: `LOCAL_SELECTION_REGISTRAR` (selection_container.rs:206) is a CompositionLocal created by `ctx.remember_at_key`, effectively per-composer.
   - Window lifecycle: `Composer::lifecycle` (composer.rs:1595) + `LifecycleState` (window.rs:27), test `test_window_lifecycle_isolation_per_composer`.

   **Remaining gaps** (global singletons not consolidated):
   - [~] debug events: `DEBUG_RUNTIME` (debug.rs:28), `DEBUG_STATE` (debug.rs:17), `LEGACY_TARGET` (debug.rs:19), and `SCREENSHOT_TARGET` (debug.rs:20) remain global `LazyLock<Mutex>`/`static Mutex`; `DebugRuntime` has no per-window field.
       **Why no further cleanup**: `DEBUG_RUNTIME` (wake_callback/event_loop_proxy) is one event loop per process, inherently global. `DEBUG_STATE` is already partitioned by `window_id` inside a HashMap (debug.rs:138-144). `LEGACY_TARGET`/`SCREENSHOT_TARGET` could merge into `DebugRuntime`, but that is cosmetic cleanup only and does not affect correctness.
   - [~] animation tables: `ACTIVE_ANIMATIONS` (animation.rs:35) and `ACTIVE_COLOR_ANIMATIONS` (animation.rs:38) are global `LazyLock<Mutex<Vec<..>>>`; parallel tests interfere with each other.
       **Why no further cleanup**: the globally unique `StateId` (u64) makes the animation tables inherently safe to look up across windows; `Composer.animation_state_ids` (composer.rs:1599) already makes Composer drop clean only its own animations (`clear_animations_for_states`), achieving semantic isolation. Physically consolidating per window would require changing the animation registration/scheduling/global-table query interfaces — large blast radius, low benefit. Parallel test interference is inherent to a global test table and is not a production problem.
   - [~] event loop/window routing: `GLOBAL_PENDING` (app.rs:1375), `APP_PROXY` (app.rs:1376), `CREATED` (window.rs:57) global HashSet, `NEXT_ID` (window.rs:58) global AtomicU64.
       **Why no further cleanup**: `APP_PROXY` is the winit single event loop proxy, naturally global. `GLOBAL_PENDING` is the process-level queue for window creation/close and needs global visibility. `CREATED` is the window registry and `NEXT_ID` the ID allocator — making either per-window would actually be harmful (window IDs must be globally unique). These are globals that are correct by design, not architecture defects.
   - [x] TLS framework isolation: `ACTIVE_SLOT_KEY`/`GROUP_STACK`/`STMT_STACK` (composer.rs:47-49), `DEP_BUFFER`/`DEP_MODE`/`RECORDER_QUEUE` (state.rs:533-535) are backed by `RuntimeFrameGuard`/`DependencyFrameGuard` and are isolated.

2. [x] Use guards or a unified compose transaction to clean up all TLS/dependency modes, covering the panic and nested/reentrant compose contracts.

   **Completed** (six guards chained in layers; not one big transaction, but all panic/nested paths are covered):
   - `RuntimeFrameGuard` (composer.rs:62): isolates compose/layout TLS; `restore_runtime_frame` restores on both the normal path and panic.
   - `ComposeRuntimeTransaction` (composer.rs:818) + `rollback_compose_runtime` (composer.rs:2125): rolls back the SlotTable runtime context (key stacks/counters, etc.).
   - `ComposeDependencyTransaction` (composer.rs:1393) + `rollback` (composer.rs:1423): rolls back the full dependency graph + clears failed-frame subscriptions + restores the pending batch.
   - `PendingBatchGuard` (composer.rs:1491) + Drop (composer.rs:1516): on panic, `restore_pending` puts the uncommitted batch back into the queue.
   - `LayoutTransaction` (composer.rs:1242) + rollback (composer.rs:1314): rolls back arena nodes/dependency graph/prev nodes/pending.
   - `DependencyFrameGuard` (state.rs:521) + Drop (state.rs:602): isolates the recorder across nested compose/layout and clears failed-frame subscriptions on panic.

   **Test coverage**: `test_runtime_frame_restores_tls_after_panic_and_nested_drop`, `test_nested_composer_compose_preserves_outer_dependencies`, `test_compose_late_cleanup_panic_restores_dependency_graph`, `test_compose_runtime_snapshot_restores_key_context_after_panic`, `test_compose_panic_recovers_next_frame`, `test_compose_pending_batch_restored_after_panic`, `test_panic_restore_keeps_both_consumed_batch_and_in_frame_notification`, `test_layout_dependency_panic_rolls_back_new_subscription`, `test_mixed_compose_layout_pending_reaches_recompose`, and 14 panic/nested/reentrant tests in total.

   **Remaining gaps**:
   - `Slot.remembered` (`HashMap<u64, Box<dyn Any>>`) is covered by no transaction — outside the snapshot/restore scope of every guard; but existing tests verify self-healing on the next frame after panic (`test_compose_panic_recovers_next_frame`). This gap is a design trade-off (`Box<dyn Any>` is not Clone, see §3.2 comments).

3. [x] Make slot_deps converge by actual reads, and unify node removal with dependency unsubscription.

   **Completed**:
   - Converge by actual reads: `reconcile_compose_deps` (composer.rs:2031-2069) — `retain(live_keys)` clears dead keys (2047), Enter replaces with this frame's actual reads (2048-2058), Skip keeps the old reads, and Enter slots without reads are removed.
   - Node removal unified with dependency unsubscription: dead keys are written to `removed_slot_keys` at the end of compose (composer.rs:2250-2253); at the end of layout, each removed key is deleted from `layout_slot_reads`/`layout_dirty_keys` (composer.rs:2374-2377); subscription unsubscription goes uniformly through `cleanup_signal_subscriptions` (composer.rs:2071-2105) → `signal.unsubscribe` + `retain_signals`.
   - Reverse graph authority: `rebuild_compose_reverse_deps` (composer.rs:1989-1996) and `rebuild_layout_reverse_deps` (composer.rs:1999-2006) clear+rebuild from the forward graphs (a single authoritative source prevents stale edges); `debug_assert_dependency_graphs` (composer.rs:2009-2029) checks forward/reverse consistency.
   - Tests: `test_dependency_reverse_graph_rebuilds_from_forward_reads`, `test_layout_slot_reads_remove_empty_remeasure`, `test_layout_slot_reads_remove_removed_slot`, `test_compose_read_removal_unsubscribes_stale_state`, `test_composer_drop_unsubscribes_state_signals`, `test_removed_read_notification_during_compose_is_dropped`, `test_layout_dep_remesures_without_recompose`, and more.

   **Remaining gap**: the reverse graph is clear+rebuild rather than per-edge incremental patching — a design trade-off (stated in the comment at composer.rs:1988), with `debug_assert` guaranteeing consistency; not counted as a gap.

### Phase 2: Node Reuse and Coordinates (current status: 🔶 in progress)

1. [~] Build LayoutNode::update_from_desc/reset_from_desc (corresponds to §3.5)

   **Goal**: reset all semantic fields uniformly when reusing a node, so stale values cannot pollute the measure/render paths.

   **Sub-items**:
   - [x] content-kind flag sync: the materialize reuse path calls `modifier_has_text`/`modifier_has_richtext`/`modifier_has_image` on the new modifier to update `has_*_content`, and clears `cached_paragraph` on content type switch (materialize.rs:187-202). Landed in `edd4827`.
   - [x] IME/cursor/selection/registrar reset: the reuse path calls `clear_textfield_state` on **content type switch** (cursor_callback/ime_callback/composing_range/registrar/display_focused/focus_color/focused); it also cleans up on the **Enter path when desc provides no IME/cursor callbacks** (semantic role switch TextField→plain Text), covering the case where content-kind is unchanged. New test `test_materialize_reuse_clears_stale_textfield_state_on_role_switch`. (`selection_range` was deleted in Phase 3.4.)
   - [x] scroll metadata reset: `scroll_viewport_height/width`, `scroll_content_height/width`, and `scroll_reverse` reset to 0 on the reuse path when the new modifier has no scroll state (measure_node recomputes).
   - [x] parent_id reset: defensively reset to `None` on the reuse path (`add_child` sets the correct value at the end).

   **Verification**: `test_text_content_change_remeasures` passes; the new `test_layout_node_reuse_resets_ime_selection_registrar` covers IME/selection leftovers.

   **Files involved**: `core/materialize.rs` (reuse path), `layout/node.rs` (LayoutNode field definitions)

2. [~] Unify the scroll-aware path transform (corresponds to §3.6 PointerEvent + §3.7 MouseWheel)

   **Goal**: fix the coordinate system for pointer events, hit testing, capture, and wheel actions inside scroll containers, ensuring all coordinate transform paths agree.

   **Sub-items**:
   - [x] `dispatch_ptr_event` coordinate fix: `app.rs:2668-2708` currently only accumulates `node.position` without subtracting ancestor scroll offsets. Changed to use the coordinates from `scroll_offset_for_node` (`layout/node.rs:586-593`), consistent with `hit_test`/`node_abs_position`.
   - [x] MouseWheel picks the target by hit position: `find_scroll_target` at `app.rs:571-587`/`app.rs:1540-1547` currently drops the cursor position. Changed to record each window's last `PointerMoved` logical coordinates, hit-test first on wheel, then run nested scroll along the hit path.
   - [x] Coordinate consistency tests: the new `pointer_dispatch_coord_tests` (app.rs) adds 3 tests — `dispatch_local_coord_matches_scene_to_node_local_in_scroll` (child coordinates subtract ancestor scroll), `dispatch_coord_follows_scroll_offset_change` (sync after scroll offset changes), `dispatch_scroll_container_own_coord_uses_ancestor_not_self` (the container itself does not subtract its own offset).

   **Verification**: `hit_test`, `scene_to_node_local`, `node_abs_position`, and `dispatch_ptr_event` coordinates agree; side-by-side scroll containers each respond to the wheel correctly.

   **Files involved**: `layout/node.rs` (`scroll_offset_for_node`, `hit_test`, `scene_to_node_local`), `app.rs` (`dispatch_ptr_event`, `find_scroll_target`, `apply_scroll_delta`), `render.rs` (scroll clip/translate)

3. [x] Lock the target/ancestor order and consumption semantics of nested scroll delta/fling (corresponds to §3.8)
   — **Resolved (2026-09; code comments are authoritative, document retroactively confirms)**: `dispatch_nested_scroll_fling`
   at the current `app.rs:1575-1665` handles all three items (including the target in the post chain is deliberate — TopAppBar
   attaches to its own node and relies on the post spring-back; `child_velocity = remaining` is the remainder; boundary handoff passes
   `remaining_velocity` + `consumed = start − remaining`, review C1). See §3.8 for details.

   **Goal**: fix the nested fling callback chain and consumption computation, ensuring correct pre/post order, ancestor handoff, and consumed_by_child semantics.

   **Sub-items**:
   - [x] ~~Fix `dispatch_nested_scroll_fling` (`app.rs:1464-1537`)~~ — no fix needed,
     the current code is already correct (see above).
   - [x] ~~Add test `test_nested_fling_consumption_order`~~ — covered by the `fixture_nested_scroll`
     + TopAppBar collapse behavior test, green in the full run; no separate three-level test was added.

   **Verification**: the fling consumption, callback order, and boundary handoff of a three-level nested scroll container + TopAppBar match expectations.

   **Files involved**: `app.rs` (`dispatch_nested_scroll_fling`, `apply_scroll_delta`), `nested_scroll.rs` (`NestedScrollConnection` trait definition)

### Phase 3: LazyList and TextField

1. [x] Manage the LazyList height cache with stable item keys so same-total data changes also invalidate (option A — cache heights by item key, implemented)

   **Goal**: `ItemHeightCache` previously cached heights by global index (`Vec<f32>`); insertions/removals/reorders at the front shifted indices and misaligned old heights (an item's height was wrongly inherited at another position for the same key); "same total but changed content" had no invalidation mechanism at all. Changed so the height cache follows **item identity (item key)** rather than position.

   **Sub-items**:
   - [x] `ItemHeightCache` gains a key view: a new private `keyed: HashMap<u64, f32>` (item key → height) with public methods `record_keyed(key, h)` / `height_keyed(key)` / `rebase(&[u64])`; the `heights: Vec<f32>` index view and the `record`/`height` interfaces are kept (backward compatible, public API signatures unchanged, `PartialEq`/`Clone`/`Default` still available).
   - [x] `LazyListPolicy` gains a `keys: Vec<u64>` field (current data global index → item key); during measure, `record_keyed(keys[global], h)` writes the key view alongside the index view.
   - [x] `LazyList::build` extracts `keys` from `intervals` each time (`(0..total).map(|g| key_of(g))`, with the index itself for keyless segments); an FNV-1a fold of the key sequence forms the data signature (`data_sig` State), and on signature change (total change or same-total reorder/replace) it calls `cache.rebase(&keys)` — migrating the heights of items still present in the key view to the correct index, clearing out-of-bounds heights and records of vanished keys.
   - [x] **rebase must run before the `total_changed` offset correction** (found during debug-server verification): `total_changed` recomputes the offset from `last_known_first_key` + `prefix_height`; if the cache is still the old index view (not yet rebased), the prefix is computed against the old data indices → offset misalignment (measured: after inserting 10 items, firstVisible=62 offset=3840, should be firstVisible=60 offset=3696, off by 144). Rebase first, then correct, and it is exact.

   **Effect**: after front insertions/removals/reorders, item heights follow their item key exactly (no loss or misalignment from index shifts); newly inserted items start from the estimate and are filled in by measurement; when data shrinks, out-of-bounds heights are cleared. Scroll position and measured heights stay stable together.

   **Limitations** (inherent to option A, not defects of this implementation):
   - **Same-key content change** (item id unchanged but its content height changed, e.g. a row's text updates while the key is still the data id): same key → the height cache reuses the old value (one frame stale). The root cause is an information-theoretic limit — the framework cannot automatically distinguish "item unchanged" from "item content changed but identity unchanged". Compose semantics are the same, relying on the convention "content changes should come with key changes" (key = content hash or data version).
   - **Keyless segments (`items_plain`, index is the key)**: item identity cannot be tracked, so front insertions/removals still misalign (the inherent cost of giving up keys; Compose is the same). Prefer `items_from`/`item_keyed` to provide stable keys.
   - **Data signature via FNV fold of the key sequence**: different key sequences can collide (64-bit FNV collision probability is extremely low, though theoretically possible); a collision would skip a rebase (and the `total_changed` offset correction would then read the unrebased old cache, equally affected), negligible in practice.

   **Upgrade options** (to fully solve "same-key content change"):
   - Option B: add an explicit `.data_version(n)` (content generation) parameter, incremented when user data content changes but keys do not; build detects the generation change and forces re-measure of affected items (or clears the cache). Composable with option A: keys govern identity migration, generation governs content invalidation.
   - Finer-grained: rebase force re-measures only items missing from `keyed` (new keys or keyless segments) instead of clearing the whole table — already achieved via per-item `record`.
   - Performance: the current `rebase` rebuilds the index view in O(n) on every data change; for very large, frequently changing lists it could switch to direct key-based read/write (dropping the index view entirely), but `prefix_height`/`anchor_from_offset`/`visible_range` depend on continuous index scans and out-of-bounds estimates, so the change surface is large and it was not done.

   **Verification**: the new unit test `height_cache_keyed_rebase_follows_identity` (after a 1-item front insertion, heights migrate correctly for key=2→index 3 and key=5→index 6; new items use the estimate; no old index leftovers; shrinking data clears out-of-bounds heights and vanished keys); all 27 existing lazy tests pass; the full `cargo test -p winia --lib` passes 634. Also verified interactively via the debug server with the demo `winia/examples/hc_verify_demo.rs`: 100 items (mixed 48/96 heights, key=id), scroll to item 50 → three consecutive 10-item front insertions, `firstVisible` exactly 50→60→70→80 and `offset` 3216→3696→4176→4656 (each +480 = 10×48), with Item 50 always visible in the viewport — the height cache and scroll position follow by key exactly.

   **Files**: `winia/src/layout/lazy.rs` (`ItemHeightCache`, `LazyListPolicy`, `LazyList::build`)

2. [x] Add an explicit window-change recomposition channel for measure/build convergence (option one — build senses the real viewport and converges across frames; implemented on the `lazy-convergence` branch)

   **Goal**: `LazyColumn`/`LazyRow` used to estimate the visible range from a fixed `viewport_h = 2000.0` during composition, blind to the real viewport. When a window resize grew past 2000 px the build composed too few items, the new bottom was never composed and the frame rendered empty (**measured**: viewport 400 -> 2500 across frames, bottom `covered=false`).

   **Root cause**: winia composes imperatively — `build` registers nodes outright, with **no measure-time composition as in Compose's `LazyLayout`** (`lazy.rs:14-15` records the difference). The measure only places items the build registered and cannot add any, so the build has to know the real viewport to compose enough.

   **Option (option one)**:
   - build reads the `viewport` State (the real viewport written back by the previous frame's measure) instead of the fixed 2000: `let viewport_h = viewport.get().max(1.0)`.
   - measure's `viewport.set_silent(main_max)` becomes a non-silent `set` — viewport changes (resize) notify build to recompose; stable values are deduped by `PartialEq` without notification (no oscillation).
   - **Constraint oscillation safety**: with fill_max_height the viewport is dictated by external constraints (stable); with wrap-content, measure uses `< f32::MAX` to decide to fall back to the cache (never writes ∞), so build reads a stable cache.
   - **Convergence timing (updated in a later round — now same-frame)**: on the resize frame build reads the old viewport (possibly too small) → measure writes back the new viewport (non-silent notification → pending) and finds that "the window it was handed cannot cover the real viewport", so it issues `request_compose_after_layout()`; the frame processing loop consumes that request and runs another compose + layout round **within the same frame**, so the resize frame covers itself. Measured compose+layout rounds per frame: steady state 1, resize 400→2500 **2**, frame-by-frame scroll 1. If changed to "converge whenever layout leaves compose work pending", 4 of 5 scroll frames would need 2 rounds (measured) — exactly why the request mechanism exists. See `docs/lazy-column.md` 2.9 for details.

   **Verification**: the new cross-frame test `resize_to_larger_viewport_converges_to_cover_visible_items` (same Composer, viewport 400→2500→2500; bottom visible items must be covered by composition) — `covered=false` before option one, `covered=true` after. Full `cargo test -p winia --lib` passes 636. Debug-server hands-on demo `winia/examples/hc_conv_demo.rs`: the LazyColumn viewport switches from 400 to 2500 and build composes Item 0..57 (58 items) to fill the entire 2500 viewport (previously the fixed 2000 composed only ~46 items, leaving the bottom missing).

   **Limitation (closed in a later round)**: the at-most-one-frame visible item shortfall from cross-frame convergence (the instant a resize grows) is closed — measure requests a same-frame recomposition when the window is too small, and the frame processing loop consumes that request (verification in item 5 below). What still differs from Compose is the **mechanism**, not the **outcome**: Compose composes the window during measure (`SubcomposeLayout`) and never composes the wrong window; winia composes by the previous frame's viewport and converges within the frame when it measures a shortfall, at the cost of one extra compose+layout round on those frames.

   **Files**: `winia/src/layout/lazy.rs` (`LazyList::build` reading the viewport, `LazyListPolicy::measure`'s non-silent set)

3. [x] Bring the TextField blink into the effect lifecycle, and unify UTF-8 byte offsets, IME cursor units, and composing undo snapshots (implemented)

   **Goal**: fix §3.11 (blink's bare `tokio::spawn` bypasses the lifecycle), §5.2 (undo snapshots lack composing_range), §5.3 (preedit cursor byte offsets may hit non-character boundaries), §5.4 (the Deleted range has no defensive clamp).

   **Sub-items**:
   - [x] **blink into the effect lifecycle (§3.11)**: `tokio::spawn` in `text_field.rs` becomes `remember_coroutine_scope(ctx).spawn(...)` plus a `blink_started` guard (spawn only the first time). When the TextField is removed, `ScopeState::drop` aborts the task automatically, no longer leaking. ⚠ `remember_coroutine_scope` must be called unconditionally outside the `if` (its internal remember needs a stable composition-position key — putting it in a conditional branch would misalign later remembers).
   - [x] **Deleted range defensive clamp (§5.4)**: before `TextChange::Deleted`'s `text.drain(range)`, align to a char boundary with `floor_char_boundary` and clamp to the text length; stale ranges no longer panic.
   - [x] **Preedit cursor aligned to char boundaries (§5.3)**: after computing the IME caret as `(pos + start.max(end)).min(len)`, align with `floor_char_boundary` — the winit cursor is a byte index and can land inside a multi-byte character for CJK/emoji.
   - [x] **Undo snapshots include composing_range (§5.2)**: the `UndoManager` stack type becomes `(String, Range)` → `(String, Range, Option<Range>)`; `push` gains a composing parameter, and `undo`/`redo` return a triple; all 5 push call sites + 2 undo/redo call-site pairs + tests are updated. **The first IME Preedit entry into composition pushes before modifying** (the `first_preedit` branch of `ime_callback`, added in review) — composing input can undo back to before composition; composing updates do not push (same-text merging absorbs cursor changes). The composing range is restorable when preedit/commit/undo interleave.

   **Verification**: the new test `undo_restores_composing_range` (undo restores composing_range + same-text composing changes merge); `cargo test -p winia --lib` passes 638. Debug-server hands-on text_field_demo: after focusing the first field, both `cursor_visible` and `node.cursor_visible` alternate on a ~500ms cycle (probes on both the build and render sides confirm blinking), and empty-text fields draw the cursor via the render empty-text branch `draw_line`.

   **Files involved**: `winia/src/components/text_field.rs` (blink scope, UndoManager, Deleted clamp, preedit caret)

4. [x] Clean up the dual selection source; establish a single source of truth for registrar vs TextFieldValue (option B — dead code cleanup, implemented; option A — value as the only source, pending)

   **Research conclusion (differs from audit §5.5)**: deeper inspection found §5.5's claim that "render draws two sets of highlights, which may duplicate or regress during recomposition or blink ticks" **inaccurate** — render actually has only one active highlight (`render.rs` text/rich-text highlights read only `registrar`). The second highlight (reading `node.selection_range`) is **dead code**: `sync_selection_range` (composer.rs) has **no callers**, `node.selection_range` is always None, and the second highlight never executes. But the **state-side dual source is real**: `TextFieldValue.selection` (editing offsets, maintained by keyboard/clicks/IME/undo) and `registrar` (display offsets, drag direct-write + build sync) are kept in step by `reg_leads` bidirectional syncing plus OffsetMapping cross-boundary conversion — high complexity.

   **Option B (implemented — dead code cleanup, zero behavior change)**:
   - Delete render's second highlight (`render.rs` formerly 847-860, reading `node.selection_range`)
   - Delete `sync_selection_range` (composer.rs) and the `desc.selection_range` / `LayoutNode.selection_range` fields with all their plumbing (composer.rs materialization apply/init, materialize.rs fields/cleanup/apply, layout/node.rs fields/init)
   - After deletion `cargo test -p winia --lib` passes 638 (test count unchanged — what was deleted was caller-less code, correct)

   **Option A (pending — TextFieldValue.selection as the single source of truth, registrar demoted to a pure render projection)**:
   - Drag selection writes `value.selection` directly (converted to editing offsets via OffsetMapping) instead of writing reg directly
   - Delete the `reg_leads` bidirectional sync (reg no longer "leads"); build syncs one-way value → reg
   - Benefit: a clear single source of truth and removal of the complex bidirectional sync; cost: drag path changes + verification of live drag highlighting
   - The gain is mainly architectural clarity (the current dual-source sync actually works; no drag/blink bugs observed), not a bug fix

   **Files involved**: `winia/src/render.rs`, `winia/src/core/composer.rs`, `winia/src/core/materialize.rs`, `winia/src/layout/node.rs`

5. [x] Close the same-frame lag of LazyColumn viewport growth (the 1-frame shortfall left by option one; implemented)

   **Goal**: item 2 left "the resize-growth frame empty at the bottom, filled only on the next frame". This round closes that frame and locks both directions with tests.

   **Root cause (code)**: `build` sizes the window from the viewport the PREVIOUS measure wrote back, while only this frame's measure knows the real one. Items outside the window were never composed and the measure can only place registered ones, so the only way out is to **compose once more in the same frame**.

   **Option**: after measure writes back the height cache, compute the "range that must be covered" from the just-resolved anchor and the real viewport, and compare it with the window it was handed (`globals` min/max); if insufficient, `composer::request_compose_after_layout()`. `PerWindow::recompose_layout_render` consumes that request in a loop after the first layout round (up to 8 rounds), and the request is cleared once at the start of every frame (so leftover past the cap cannot waste a round on the next frame). Top-level overlays (dialog/popup, each with its own Composer) converge under the same contract in `layout_overlays` — each overlay consumes the request immediately after its own layout, which is exactly how the request is confined to "its own tree".

   **Why not "converge after layout whenever compose work remains"**: measure also writes back derived values (the anchor `first_visible_index`/`_offset`), which are pending on **almost every scroll frame**. Measured, that coarse trigger made 4 of 5 frame-by-frame scroll frames take 2 compose+layout rounds (doubling the scroll frame cost); after switching to the precise "window insufficient" trigger, scroll frames return to 1 round.

   **Cost shape (dependence on height estimates, fixed)**: unmeasured items were previously estimated at a constant 48px (`LAZY_ITEM_ESTIMATED_HEIGHT`), so **rows shorter than 48px** left the composition window too short and triggered an extra round. Measured (24px rows, half the estimate), compose+layout rounds per frame: 1 row/frame 1 → 1, 4 rows/frame 1 → 1, 10 rows/frame 2 → **1**, 25 rows/frame 3 → **1**; a real-window cold jump (`lazy_column_demo` release) went from 6986 to **1885 µs** per frame (compose 4682 → 963, exactly the first-round compose 425 + layout 537). The fix is `ItemHeightCache::coverage_height`: **every coordinate traversal** (window traversal, `prefix_height`, `anchor_from_offset`, the measure-time content_h accumulation, sticky backtracking) takes the **median of measured heights** for unmeasured items, clamped to `[estimate/2, estimate]` — inconsistency would make the two conversions non-inverse (build opens the window at one position, measure resolves another), costing a compose round. Tests: `the_coverage_estimate_keeps_every_scroll_frame_at_one_pass` (all scroll shapes + all jumps, including out-of-bounds, at 1 round), `the_coverage_height_follows_the_measured_rows_within_bounds`, `jumps_land_exactly_on_their_index_with_a_partially_measured_cache`. **The offset clamp also runs on the build side first** (using the `fling_limit`, i.e. `max_off`, written back by the previous frame's measure); compose+layout rounds for a jump to the end: 3 → (clamp) 2 → (unified estimate) **1** (two demo runs agree; the lib side is deterministic 3 → 1). This also fixed test fidelity: `render_lazy` now runs the app's convergence loop; otherwise it renders "the frame the user never sees" (two reverse pixel tests caught this round's change exactly that way).

   **Verification**: `the_window_that_misses_its_viewport_asks_for_a_same_frame_compose` (compose+layout rounds per frame: first frame 1, steady state 1, resize 400→2500 **2**, first frame of a new composer 3, frame-by-frame scroll `[1,1,1,1,1]`) + `the_frame_the_viewport_grows_on_already_covers_the_new_bottom` (render only the resize frame and check the bottom 60px text: without convergence `covered=false` (control, i.e. the old defect), with convergence `covered=true`). **App path (real windows)**: a new fixture scenario `lazy_resize` + debug commands `fp`/`fpc` (recording per frame how many compose+layout rounds it ran), and the UI test `a_resize_frame_covers_its_new_viewport_within_one_frame` — 400×300 → 400×900 gives `frames: 2, multi: 1, passes: [2, 1]` (the **first frame after the resize runs two rounds by itself**), scrolling gives `frames: 3, multi: 0, passes: [1, 1, 1]` (scrolling adds no rounds); re-running with app.rs's convergence loop temporarily short-circuited (`0..8` → `0..0`) gives `multi: 0, passes: [1, 1, 1]` and the test turns red — evidence that "turning the fix off turns the test red". `cargo test -p winia --lib` passes 1101; `cargo test -p winia --features debug-server --test ui_test` passes 50.

   **Difference from Compose (recorded)**: this round **did not** extend `subcompose`. Three structural facts from the hands-on design inspection make it unable to host `LazyLayout`'s "measure-time composition": (1) one measure can park only one slot and only the last one is adopted; (2) the policy receives only `size()`, not a set of placeables it could measure/place itself; (3) adoption happens after the whole tree is measured, so the policy can neither see nor place it within its own measure. There is also a semantic cost: moving item composition into subcomposition registers the item's state reads on the inner composer (an earlier round tried re-attributing inner reads to the outer slot key, then reverted after it broke the long-press test). So winia takes "same-frame convergence" rather than "measure-time composition" — same outcome, different mechanism, clear cost (one extra round only on insufficient frames).

   **Files**: `winia/src/core/composer.rs` (`request_compose_after_layout` / `take_compose_after_layout`), `winia/src/app.rs` (the main tree's per-frame convergence loop, the per-frame clear, `layout_overlays`' per-overlay convergence and the per-frame round counter), `winia/src/debug.rs` (`fp` / `fpc`), `winia/src/layout/lazy.rs` (the short-window test and its two cases), `winia/tests/ui_fixtures/fixture_lazy_resize.rs` (the scenario) and `winia/tests/ui_test.rs` (the app-path test)

### Phase 4: Window Platform and E2E

1. [x] ScaleFactorChanged marks that recomposition/re-resolution of density-sensitive modifiers is needed (implemented)

   **Problem**: ScaleFactorChanged in `app.rs` only updates scale_factor + request_redraw without triggering recomposition — `TextUnit::Px`/`Dimension::Px` are converted with `current_density()` at composition time and written into the modifier, so after a DPI change build does not rerun → px values keep the old density result (text/sizes do not scale with DPI).

   **Fix**: ScaleFactorChanged calls `pw.composer.request_recomposition(0)` (sets `needs_recomposition` → full recomposition on the next frame, with build re-resolving using the new density injected by `with_density`). DPI changes are rare, so full recomposition is an acceptable cost.

   **Verification**: the new test `test_request_recomposition_reruns_build_with_new_density` (composer.rs) — request_recomposition drives build to rerun and read the new density.

2. [x] Capture theme colors into node/descriptor; forbid the render phase from reading exited CompositionLocals (implemented)

   **Problem**: the composing underline in `render.rs` uses `WiniaTheme::colors().primary` (the provider has exited by the render phase → default theme) — the underline color is wrong under custom themes.

   **Fix**: follow the focus_color precedent — a new `composing_color` desc/node channel: TextField captures `set_current_node_composing_color(theme.primary)` during composition → applied at materialization → render uses `node.composing_color`. The cleanup function (clear_textfield_state) also clears composing_color.

   **Files involved**: `render.rs`, `core/composer.rs`, `core/materialize.rs`, `layout/node.rs`, `ui/text_field.rs`

3. [~] Add real-window E2E (3 added; IME/DPI/screenshot still missing)

   **Added** (tests/ui_test.rs + fixtures):
   - `fixture_resize` + `resize_updates_adaptive_window_size_content`: after a window resize, `window_size()` content updates (400x300→600x400→320x240). UiTest gains a `resize(w,h)` method (the `w` command).
   - `fixture_overlay` + `popup_overlay_appears_and_disappears_with_visible`: Popup overlay tree entries appear/disappear with visible (overlay_count 0→1→0). **Incidental fix**: `DebugEvent::Click` previously bypassed the overlay logic (clicking outside did not dismiss) — it now follows the real pointer path and calls `overlay_down` first.
   - `fixture_panic` + `panic_in_build_is_caught_and_window_survives`: a panic inside build is caught by catch_unwind, the window survives, and subsequent interactions work.
   - ui_test total 14 → 17.

   **Still missing** (recorded): automated E2E for IME preedit, DPI/scale events, and screenshots (manual verification via the debug server is workable).

4. [x] Finally handle the navigation suite's old API call sites and component integration coverage (implemented)

   - `examples/navigation_bar_demo.rs:71`: `.layout(layout)` → `.icon_position(layout)` (NavigationItemIconPosition parameter)
   - `docs/navigation-bar.md:15`: `.icon_position(Horizontal)` → `.icon_position(Start)` (enum name updated)
   - visual_matrix.rs was fixed by `6faf792`, no leftovers

   Verification: `cargo test -p winia --lib` passes 639; `cargo test --test ui_test --features debug-server` passes 17.

This audit is a record of architecture risks and verification order; it does not mean every issue must be fixed immediately. Recommendation: lock down semantics with the minimal verification matrix first, then adjust the implementation.
