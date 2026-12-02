# Compose gap audit

Audit date: 2026-11-29. Lifecycle and navigation rows re-checked 2026-12-01 against `v2 @ abc1d90`.
Baseline: `v2 @ 64155b0`.
Scope: Jetpack Compose runtime, UI, foundation, Navigation 3, and the surrounding application/platform layer. Material and winia component coverage are deliberately excluded.

This is a capability audit, not a defect report. It distinguishes complete omissions, partial implementations, semantic deviations, and deliberate simplifications. Historical gap documents were used as leads; every conclusion below was checked against the current source tree. No overall percentage is reported because the areas do not share a meaningful denominator.

## Executive summary

winia already has a working declarative runtime: a slot table, remembered state, keys, incremental recomposition, observable collections, composition locals, effects, custom layout, nested scroll, animation primitives, Navigation 3 basics, desktop multi-window support, a semantics tree, and an internal UI test harness.

The largest remaining gaps are:

1. Compose's core state and composition semantics: snapshot isolation, compiler-driven restart/skip, and transactional removal cleanup / `observe_watch` timing.
2. Application foundations: lifecycle, configuration/resources, and platform accessibility bridges.
3. Public extension models: a unified ModifierNode lifecycle, pointer-input DSL, drag-and-drop, focus/IME services, lookahead, and generic lazy/prefetch APIs.

## P0: core semantic gaps

### 1. Snapshot isolation and transactions: a documented approximation, not Compose's layer

Compose provides `Snapshot`, mutable snapshots, a global snapshot version, thread-local read snapshots, apply observers, and atomic multi-state publication.

winia has the cheap half of that and documents exactly where it stops:

- A global version bumped once per applied write, before the value is stored.
- `write_batch`, which applies writes eagerly and publishes them once, with one notification per touched state — atomic publication, thread-scoped, not reader isolation.
- `Animating` / `Visual` / `Backchannel` handles that separate the notification semantics a component actually needs.
- A debug-build torn-pass instrument: a read that observes a foreign write made after its pass began is counted and reported.
- `remember_derived_state` as a bounded seqlock, and `DerivedValue` with a per-dependency revision cache.

What remains absent, deliberately: per-snapshot records, read isolation (a reader on another thread can still see half of a pair mid-batch), rollback, conflict detection, and apply observers. The cost and the measurements behind that decision are in [`snapshot-feasibility.md`](snapshot-feasibility.md); what a component author may rely on is [`state-consistency.md`](state-consistency.md), withevery rule pinned by a named test.

Impact:

- One composition can still observe several shared states at different moments if a foreign thread writes mid-pass. The instrument exists to find that, and has not fired in the framework's own suite.
- Multi-state publication is atomic; multi-state *visibility* across threads is not.
- `snapshot_flow`, `StateList`, and `StateMap` use winia-specific approximations rather than Compose's snapshot model, and each documents its own consistency.

Classification: partial implementation with the deviation recorded. Under strict Compose alignment it remains a semantic gap; the options and their measured payoffs are already written down, so reopening it is a decision, not a research task.

### 2. `#[composable]` does not generate automatic restart/skip groups - deliberate, measured

The Compose compiler generates restart groups and parameter comparisons for composable functions. winia's macro injects scope and statement keys only; the working skip logic lives in manually declared restartable containers. Evidence: [`winia-macros/src/lib.rs:470-489`](../winia-macros/src/lib.rs#L470-L489), [`winia/src/runtime/composer/engine.rs:728-780`](../winia/src/runtime/composer/engine.rs#L728-L780).

Impact:

- Ordinary composable helper functions rerun when their parent recomposes.
- Fine-grained skipping is weaker than Compose.
- Component authors must manually declare every skip-relevant parameter; omissions silently execute the new body instead of skipping.

#### Decision (2026-11-30): not implemented, deliberately

One implementation was attempted and reverted. Review found three faults that all came from the mechanism rather than from Skip itself: call-site identity collided when two different composables occupied one statement, the parameter buffer was shared between function scopes and container groups (so a child compared against its parent's parameters), and teardown/panic ordering could replay a stale Skip. Repairing them required compile-time expression analysis (a call-salt stack) whose coverage is impossible to keep complete, and that injection was itself the source of further regressions.

Before rebuilding it, the payoff was measured with a debug-only profiler that counted composable bodies run, clean bodies (Skip candidates), and their exclusive time:

| Case | Bodies | Clean | Compose phase | Body share |
| --- | --- | --- | --- | --- |
| Synthetic tree, 50 widget scopes, one leaf state change | 51 | 50 | ~0.25 ms | 66-72% |
| `lazy_layout` fixture, idle | 8 | 3 | 0.45-0.65 ms | 72-76% |
| `lazy_layout` fixture, scrolling | 8 | 3 | 0.55-0.70 ms | 72% |

The ratio is large; the absolute cost is not. A parameter-gated Skip saves roughly 0.15-0.25 ms on an active frame - 1-2% of a 16.6 ms budget. winia's composition phase is already cheap (an 800-row list composes in about 110 us), so the optimization targets the smallest part of the frame while adding two failure classes: call-site identity and parameter comparison. It also cannot reach Compose's semantics: composition runs top-down from the root and `mark_dirty` deliberately marks the ancestor chain so a clean group's body can be skipped without stranding an invalidated descendant. A Skip built on that model restarts the nearest dirty ancestor, not the invalid scope, so claiming automatic restart/skip would advertise a guarantee the runtime cannot honour.

Classification: deliberate simplification, kept as a documented deviation. The measured numbers are the reason; re-open only with evidence that composition (not layout or paint) dominates a real frame.

### 3. Post-apply effect setup — resolved after the baseline

At the audit baseline, `LaunchedEffect` spawned directly from composition, `DisposableEffect` called setup directly from composition, and `produce_state` inherited the same timing. That allowed an effect to observe a partially committed tree, write state with composition-time dependency attribution, or outlive a composition that later panicked.

The follow-up implementation queues setup and key-change restart through a phased post-commit drain: all old cleanups, then all new setups, then SideEffects. `LaunchedEffect` keeps a generation-supervisor join chain, invokes its block factory inside the Tokio task after retired bodies stop, and gives each generation an independently closable scope. Factory and async-body panics mark the generation inactive and close its scope, so the same key retries on the next composition. `DisposableEffect` retries the same key after a post-commit cleanup/setup panic. `produce_state` starts its producer inside that task. The pre-commit panic guarantee applies to queued setup/key-change restart only. Removal cleanup no longer runs mid-pass either: forget callbacks are queued by the slot-collection sites and drained at the commit, together with the effect cleanups and before any setup from that pass, in reverse registration order, with one panicking callback isolated from the rest. See [`winia/src/runtime/composer/slot_table.rs`](../winia/src/runtime/composer/slot_table.rs) and [`winia/src/runtime/composer/engine.rs`](../winia/src/runtime/composer/engine.rs). See [`winia/src/effect/launched.rs:10-116`](../winia/src/effect/launched.rs#L10-L116), [`winia/src/effect/disposable.rs:39-74`](../winia/src/effect/disposable.rs#L39-L74), [`winia/src/effect/produce.rs:20-23`](../winia/src/effect/produce.rs#L20-L23), and [`winia/src/runtime/composer/engine.rs:1421-1429`](../winia/src/runtime/composer/engine.rs#L1421-L1429).

Classification at baseline: semantic deviation. Current status: resolved for setup/start and key-change restart.

## P1: cross-cutting foundations

| Area | Compose equivalent | Current state | Impact |
| --- | --- | --- | --- |
| Lifecycle and ViewModel | `LocalLifecycleOwner`, `ViewModelStore`, lifecycle-aware effects | The five Compose states, six events, a per-window owner, four effect entry points (`lifecycle_effect`, `lifecycle_event_effect`, `lifecycle_start_effect`, `lifecycle_resume_effect`), and a type-keyed store exist and are driven from `winit`. The Android Activity source ships in the `winia-cli` template: `com.winia.WiniaActivity` forwards all five Activity callbacks, codes `1..6` | Desktop and Android are both lifecycle-safe. A composition-local owner is deliberately absent — the owner belongs to a window, not to an Activity — and that deviation, plus the one exit from `DESTROYED` for a recreated Activity, is recorded in [`lifecycle-adr.md`](lifecycle-adr.md). Navigation entries carry their own owner, clamped by the back stack |
| Configuration and resources | `LocalConfiguration`, `stringResource`, `pluralsResource`, `painterResource`, `fontResource` | Reactive `Configuration` (locales, dark, density), `string_resource` over Project Fluent with a framework fallback bundle, an explicit-only persistence rule, and one qualifier chain for text, images, fonts and raw files (`res::bytes`) ([`resources.md`](resources.md), [`i18n.md`](i18n.md)) | Locale/qualifier switching, localization, images, fonts and raw files are implemented; an explicit choice survives a restart while a platform value keeps following the system. Remaining: resource ids (a non-goal, §9 of the design), full font scale/configuration restoration |
| Unified ModifierNode lifecycle | `ModifierNode`, attach/detach/update, observer nodes | One written-order index (`Modifier::chain`) over the element and node vectors; `on_attach`/`on_update`/`on_detach` defaults on all six node traits, driven from `LayoutNode::new`, the three materialization assignments and `Drop` ([`modifier-node.md`](modifier-node.md)) | Lifecycle and order observability exist. Remaining: per-placement node instances (one `Arc` is shared), order-driven rendering/input, semantics nodes, observer nodes |
| Pointer-input DSL | `PointerInputScope`, `awaitPointerEventScope` | Raw pointer events, pre/bubble dispatch, and built-in tap/drag/long-press exist | Complex multi-pointer gestures and cross-node cooperation lack a public foundation API |
| Drag and drop | `dragAndDropSource`, drop targets, payload and drag events | `drag_and_drop_source` / `drag_and_drop_target`, a per-window drag state machine on the real pointer path, `DragAndDropTarget` with enter/move/exit/drop and payload downcasting ([`drag-and-drop.md`](drag-and-drop.md)) | In-app drags work, including a framework-drawn preview (`drag_and_drop_source_with_preview`) and a real consumer, `ReorderableColumn` ([`reorderable-list.md`](reorderable-list.md)). Remaining: OS-level drags, cross-window drags, long-press-to-drag |
| Focus model | `FocusManager`, `FocusState`, `FocusDirection`, focus capture | `FocusManager::move_focus`/`clear_focus`, `focusProperties` (canFocus + six direction targets + enter/exit), `FocusState` in `on_focus_changed`, `capture_focus`/`free_focus`, `focusRestorer()`, one command queue behind Tab/arrows/debug ([`focus.md`](focus.md)) | `move_focus` returns nothing (focus applies next frame); the 1.7 lambda form of enter/exit is not implemented |
| IME/text-input service | `TextInputService`, keyboard options, IME action | Preedit/commit/delete callbacks and Android IME bridge exist | Custom input controls lack a stable public input-session contract |
| Lookahead | `LookaheadLayout`, `LookaheadScope` | Complete omission; an extra layout pass is used as a stand-in | Target-size animation, shared elements, and size-dependent animation cannot use predicted layout |
| Placeable/placement | `MeasureScope`, `Placeable.place*`, layer and z-order placement | MeasurePolicy returns `(Size, Vec<Placement>)`; placement has size and position | Custom layouts cannot directly express placement blocks, zIndex, clip, shadow, or layer transform |
| SubcomposeLayout | Stateful keyed subcompose slots | Measure-time subcompose exists, but the public model is narrow | Complex measure-time content and reusable slot caches are difficult |
| Generic lazy layout and prefetch | `LazyLayout`, prefetch state/handles | List/grid/staggered layouts exist; prefetch is a fixed `beyond_bounds` window | Custom lazy layouts cannot reuse the anchor/recycling model; prefetch lacks cancel/priority/budget control |
| SaveableStateHolder and Saver | Scoped holder/provider and `Saver<T>` | Registry and fixed `SavedValue` exist; navigation has a separate pool | Arbitrary subtrees and custom save/restore types lack a common public model |
| Public remember API | `remember { arbitrary T }`, keyed `remember` | `remember_value` returns the value itself and `remember_value_at_key` is the keyed form; `remember` still returns `State<T>` | Mostly resolved: a handle-shaped object (`ScrollState`, `MutableInteractionSource`, a coroutine scope) is remembered directly instead of being wrapped in a `State` nobody can write. One deviation remains: `T` must be `Clone`, because the slot returns a copy rather than handing back the stored instance the way Compose does |
| RememberObserver | `onRemembered` / `onForgotten` | Only `remember_on_forget` exists; a `remember_value` slot is dropped with its slot | Cleanup is covered, but there is no "remembered" notification and no post-apply setup hook, so an object cannot run work once it is live |
| Desktop insets | Platform insets source and IME insets | Model, consumption, and Android JNI exist; desktop sources are mostly manual | Custom title bars and system safe areas cannot automatically follow Windows/macOS/Linux |
| Accessibility bridges | Semantics publication on Android, macOS, Linux, and Windows | Semantics model and Windows UIA exist | Android AccessibilityNodeProvider, macOS AX, and Linux AT-SPI are missing; text/progress actions are incomplete |
| Public testing API | Compose test rule, semantics matchers/actions, idling, image capture | Internal fixture harness, semantics JSON, input injection, screenshots, and animation tracing exist | Consumers lack a public test API, idling registry, and stable screenshot contract |

Nuance, now resolved: `DerivedValue<T>` caches its result and recomputes only when a state the expression read has a new revision, matching `derivedStateOf`'s reuse; a cache hit still re-subscribes the reader to those states. `remember_derived_state` remains the shape for a value that must be observed as a `State` and deduplicate unchanged outputs. Residual constraint: a `DerivedValue` constructed fresh in each composition starts with an empty cache, so the arithmetic spelling `&alpha * 200.0 + 50.0` gains nothing from the cache. See [`winia/src/runtime/state/derived.rs`](../winia/src/runtime/state/derived.rs) and [`winia/src/runtime/flow.rs:156-193`](../winia/src/runtime/flow.rs#L156-L193).

## Navigation 3 gaps

Already present: typed keys, back stack, metadata, scene strategies, SinglePane/ListDetail, push/pop transitions, result bus, predictive back state machine, Android back bridge, and shared-element basics.

Remaining gaps:

- **Deep links:** URI patterns, a first-match registry and `handle_deep_link` are implemented ([`winia/src/nav/deep_link.rs`](../winia/src/nav/deep_link.rs), [`back-navigation.md`](back-navigation.md) §16). Remaining: parent-chain reconstruction and the Android intent entry point (the Activity template still calls `set_stack`).
- **Navigation lifecycle and ViewModelStore:** resolved. `BackStackAwareDecorator` gives every rendered entry its own owner, clamped by the back stack (`RESUMED` on stack, `CREATED` once popped, never above the window), and the owner also scopes the entry's view models. Dialog entries render through the overlay host's own composer, which now carries the window owner, so their content sees the same entry lifecycle. Evidence: [`winia/src/nav/decorator.rs`](../winia/src/nav/decorator.rs).
- **Serializable back stack:** deliberately deferred; process death and configuration recreation can lose navigation state.
- **Composite multi-back-stack display:** multiple stacks can exist, but `NavDisplay` accepts one stack.
- **Result semantics:** one bus per display; one-shot event state and persistent state are not as clearly separated as Compose's APIs.
- **Dialog navigation:** single overlay (only the top dialog renders) and ordinary overlay `remember` does not survive across frames. Exit animation is not missing — `Dialog` defaults to an exit spec; navigation dialogs simply do not pass a custom one. Evidence: [`winia/src/overlay/dialog.rs:31`](../winia/src/overlay/dialog.rs#L31).
- **Shared-element `sizeTransform`:** not implemented.
- **Independent predictive transition spec:** predictive back is implemented, but it reuses the normal transition spec rather than exposing Compose's separate predictive-pop specification.
- **Documentation drift:** predictive back is implemented, while the older navigation gap document still marks it as not done. [`docs/back-navigation.md`](back-navigation.md) is the current design/status record.

## P2: platform and product capabilities

- Public Clipboard API: resolved for text. `winia::clipboard::get_text` reads synchronously and `set_text` queues a write applied on the next event dispatch (winit owns the payload, so a copy survives process exit). Android reads return `None` until a JNI `ClipboardManager` bridge exists. Evidence: [`winia/src/clipboard.rs`](../winia/src/clipboard.rs).
- File selection: research only; no OpenDocument/CreateDocument API.
- Native view interop: no AndroidView/UIKitView equivalent.
- Android multi-window/Activity Embedding: desktop multi-window exists, but Android windows composite into one Activity.
- Desktop permission/TCC backends: not implemented.
- App-scoped persistent background work: only composition-bound coroutine scope exists.
- Smaller API parity gaps: AbsoluteAlignment, custom Alignment implementations, additional Constraints helpers, and Ruler `fitInside`/`fitOutside`.

## P2: runtime robustness

- **Recomposer/Composition/apply-observer abstraction:** scheduling is bound directly to `Composer` and the window frame loop; external frame drivers and unified apply observation are missing.
- **Panic transaction boundary:** rollback restores runtime context, pending state, and layout data, but not the complete SlotTable/arena/remember graph. A poisoned composer or root rebuild is not yet a public recovery contract.
- **Movable content:** one placement per handle per composition and no nested invocation; Compose permits multiple independent placements.

## Deliberate simplifications

These are not accidental omissions, but they remain differences from Compose:

- A faithful record-based Snapshot system was deliberately avoided in favor of a cheaper single-threaded-oriented model.
- `LookaheadLayout` is a deliberate non-goal; shared-element code performs another layout pass instead.
- Serializable navigation and general `movableContentOf` parity were deferred.
- Async image/resource loading is intentionally left to a mature third-party crate.
- ConstraintLayout is a separate artifact and is out of scope.

## Existing strengths

The audit does not recommend rebuilding these:

- SlotTable, remember, keys, and incremental recomposition fundamentals.
- State, StateList, and StateMap.
- CompositionLocal.
- `snapshot_flow`.
- Effect API surface; setup/start and key-change restart are post-apply. Removal cleanup and `observe_watch` retain documented timing differences.
- Saveable registry and opt-in JSON persistence.
- Movable-content fundamentals, with documented placement restrictions.
- Custom Layout and intrinsic measurement.
- Nested scroll, overscroll, and animation primitives.
- Navigation 3 foundations and predictive back.
- Desktop multi-window support.
- Semantics tree and Windows UIA bridge.
- Internal UI test harness, screenshots, semantics queries, and animation tracing.

## Recommended order

1. **Runtime correctness:** done. Removal cleanup is queued and drained at the commit, `observe_watch` has tests for receiver replacement and removal, the snapshot-consistency model is documented in [`state-consistency.md`](state-consistency.md), and automatic restart/skip is deliberately not planned (section 2).
2. **Configuration/Resources:** the remaining half of the application foundation. Lifecycle itself landed (see the row above): the Android Activity source, the four effect entry points, the `DESTROYED` revival, and the lifecycle-aware navigation decorator are all done; configuration/qualifiers and localized resources are what remain.
3. **Unified ModifierNode + PointerInput + Focus/IME:** the public extension surface for third-party framework behavior.
4. **LazyLayout/Prefetch + Lookahead + SaveableStateHolder:** deeper layout and state-container parity.
5. **One non-Windows accessibility bridge + public testing API/idling:** prove the model through a real consumer.
6. **Deep links, navigation persistence, native interop, and file selection:** prioritize by actual application needs.

If strict Compose parity is the governing goal, items 1 and 2 are core semantics rather than optional optimizations. For a desktop-first product, lifecycle/resources, accessibility, and a public test API can be pulled forward.

## Re-checking this audit

The source tree is the authority. Re-run the relevant searches and read the cited files before treating any item as still open:

```bash
grep -R "MutableSnapshot\|SnapshotStateObserver" -n winia/src/runtime
grep -R "LookaheadLayout\|LazyLayoutPrefetch\|DragAndDropSource" -n winia/src
grep -R "DeepLinkRequest\|LifecycleOwner\|ViewModelStore" -n winia/src
grep -R "AndroidView\|ComposeTestRule\|IdlingResource" -n winia/src
```

A match in a comment or design note is not an implementation. Verify the public API and its call path before treating an item as closed.
