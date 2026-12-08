# winia navigation layer (Navigation3 style)

> Benchmarks the state-driven navigation design of Jetpack Navigation 3 (androidx.navigation3, stable 1.0 as of 2025-11),
> adapted to winia's imperative composition architecture.
> Implementation location: `winia/src/nav.rs` (`NavKey` / `NavBackStack` / `NavEntry` / `NavDisplay`)

## 1. Core design of the Navigation3 source (research findings)

Source: AOSP `navigation3/` (androidx-main branch, sparse-clone study).

> ⚠ **Benchmark baseline update (2026-08-30)**: §1 of this doc was originally based on Nav3 1.0 from 2025-11. The mainline has since
> gone through a major refactor: **Scene/SceneStrategy were split into a standalone package `androidx.navigation3.scene`** (still
> inside the navigation3-ui module), and NavDisplay was rewritten as a SeekableTransitionState-driven scene-level
> AnimatedContent, adding OverlayScene/predictive back/Scene lifecycle/shared-element transitions/multi-
> back stack stitching and more. The modules are now: navigation3-runtime (entry/backstack/decorator/
> metadata/entryProvider) + navigation3-ui (NavDisplay + the scene package) + navigation3-appstate
> (a new placeholder). See **§7** for the complete gap vs winia; the roadmap has been re-prioritized around the gap (§5).

### 1. NavBackStack = SnapshotStateList wrapper

```kotlin
@Serializable(with = NavBackStackSerializer::class)
public class NavBackStack<T : NavKey> public constructor(internal val base: SnapshotStateList<T>) :
    MutableList<T> by base, StateObject by base, RandomAccess by base
```

- Wraps `SnapshotStateList<T>` — updates automatically trigger observer recomposition
- Implements `StateObject` — participates directly in the Compose snapshot system
- **Navigation = mutating the list**: `backStack.add(key)` / `backStack.removeLastOrNull()`

### 2. NavKey = marker interface

```kotlin
public interface NavKey  // requires @Serializable (for persistence)
```
Type-safe routing, replacing Nav2's string routes.

### 3. NavEntry = key + contentKey + metadata + content

```kotlin
public class NavEntry<T : Any>(
    private val key: T,
    public val contentKey: Any = defaultContentKey(key),
    public val metadata: Map<String, Any> = emptyMap(),
    private val content: @Composable (T) -> Unit,
)
```

### 4. NavDisplay = observes List + entryProvider + sceneStrategy

```kotlin
@Composable
public fun <T : Any> NavDisplay(
    backStack: List<T>,
    onBack: () -> Unit,
    entryDecorators: List<NavEntryDecorator<T>>,
    sceneStrategy: SceneStrategy<T> = SinglePaneSceneStrategy(),
    transitionSpec / popTransitionSpec / predictivePopTransitionSpec,
    entryProvider: (key: T) -> NavEntry<T>,
)
```
- NavDisplay **observes the back stack list** and updates the UI on change
- entryProvider: mapping from route → NavEntry
- sceneStrategy: computes the Scene (SinglePane by default; a Scene can render multiple entries — multi-pane/adaptive)

### 5. Scene = key + entries + content

```kotlin
public interface Scene<T : Any> {
    public val key: Any
    public val entries: List<NavEntry<T>>   // can render multiple entries
    public val content: @Composable () -> Unit
}
```

### 6. SinglePaneSceneStrategy

```kotlin
public class SinglePaneSceneStrategy<T : Any> : SceneStrategy<T> {
    override fun SceneStrategyScope<T>.calculateScene(entries: List<NavEntry<T>>): Scene<T> {
        return SinglePaneScene(
            key = entries.last().contentKey,
            entry = entries.last(),
            previousEntries = entries.dropLast(1),  // for transitions
        )
    }
}
```
Renders the stack top; previousEntries is for transition animations.

## 2. winia adaptation design decisions

| Concept | Nav3 (Compose) | winia implementation | Rationale |
|------|-----------------|-----------|---------|
| Route identity | `NavKey` interface + `@Serializable` | `NavKey` trait (`Clone + PartialEq + Eq + Hash + Debug + 'static`, empty impl auto-derived) | winia has no serialization requirement; trait bounds suffice (Hash is used for the stable composition key of the state-preserving decorator) |
| back stack | `SnapshotStateList` wrapper (fine-grained add/remove notifications) | `State<Vec<K>>` wrapper (whole-list replacement + PartialEq dedup) | winia's State system has no fine-grained lists; navigation is infrequent, so whole-list notification cost is acceptable |
| Navigation ops | `add` / `removeLastOrNull` | `push` / `pop` / `remove_last` / `clear` / `set_stack` | Same semantics, clearer naming |
| Entry | `NavEntry(key, contentKey, metadata, content)` | `NavEntry<K>(key, content: Box<dyn Fn(&mut ComposeCtx, &K)>)` | Drops metadata/contentKey (add on demand); content is a `'static` closure (captures owned data) |
| Display | `NavDisplay(backStack, entryProvider, sceneStrategy, ...)` | `NavDisplay::new(&back_stack, entry_provider).build(ctx)` | `#[composable]` build; reading back_stack registers a dependency → changes recompose automatically |
| Scene | A Scene can render multiple entries (multi-pane; roles annotated via entry metadata) | SinglePane (renders the stack top by default) / ListDetail (two columns, positional heuristic: second-to-last=list, top=detail) | Mirrors the SceneStrategy trait; role annotation (metadata) to come later |
| Transition animation | AnimatedContent + transitionSpec/popTransitionSpec (ContentTransform = enter togetherWith exit; default fade) | `NavDisplay::transition_spec` / `pop_transition_spec` + NavTransitionSpec: `NavEnter`/`NavExit` primitives (None/Fade/Slide/Slide+Fade) composed in pairs; offsets are expressed via `SlideOffset::Fraction` (mirroring the `{ it }` full-width closure)/`Px`; default is **300 ms + a fast-out curve (`EaseOutCubic`)** — fast-out was chosen because a scene switch is a cross-fade (incoming layer alpha `1-p`, outgoing layer alpha `p`), and ease-in-out would leave the incoming layer nearly invisible at the start of the transition (winia's own `EaseInOutCubic` lookup table gives 0.0002/0.0102/0.0409/0.1038/0.2223/0.4321/0.6816 at those progress points, i.e. below 10% for the first 29% of the duration), which looks like "nothing happens, then it suddenly appears"; this default is pinned by `nav::tests::default_transition_spec_is_a_fast_out_300ms_fade`; **the spec is snapshotted when the transition starts** (matching Nav3's evaluation timing); layer order mirrors Nav3's directional z-order (push: new page on top / pop: old page on top; user zIndex not supported — androidx ignores it too); the input-blocking layer only takes effect for primitives that **actually displace** (Slide*/Scale*) (fade does not install one, otherwise the whole screen would lose responsiveness during the transition) | graphics_layer is peeked at render time with zero recomposition; custom duration/curve, per-entry metadata override, and predictivePop come later. **Recorded deviation**: winia drives both the fade and the offset with the same spec, while Compose's `slideInHorizontally`/`scaleIn` default to spring (`fadeIn`/`fadeOut` are the tweens), so under the fast-out curve the outgoing layer covers about 49% of its travel in the first 20%; splitting into two specs is a TODO, recorded here for now |

## 3. Key implementation details

### NavBackStack (winia)

```rust
#[derive(Clone)]
pub struct NavBackStack<K: NavKey> {
    state: State<Vec<K>>,   // Clone shares the internal State
}
```

- **Clone shares state**: `State<Vec<K>>` is an Arc handle; a cloned NavBackStack shares the same internal State —
  button closures can hold a clone to trigger navigation while NavDisplay observes the original stack; both stay in sync
- **push/pop use `state.update()`**: always notifies (no PartialEq comparison needed — the stack content changed)
- **Observers recompose automatically**: NavDisplay's build calls `back_stack.stack()` (`.get()`), registering the dependency

### NavDisplay (winia)

```rust
pub struct NavDisplay<'a, K: NavKey> {
    back_stack: &'a NavBackStack<K>,
    entry_provider: Box<dyn Fn(&mut ComposeCtx, &K) -> NavEntry<K> + 'a>,
    scene_strategy: Box<dyn SceneStrategy<K>>,
    entry_decorators: Vec<Box<dyn NavEntryDecorator<K>>>,
    transition_spec: NavTransitionSpec,      // default fade (matches the Nav3 default)
    pop_transition_spec: NavTransitionSpec,  // independent default for the pop direction
}

#[composable]
pub fn build(self, ctx: &mut ComposeCtx) {
    let stack = self.back_stack.stack();   // observe — changes trigger recomposition
    match self.scene_strategy.plan(&stack) {
        ScenePlan::Single => {
            // NavTransition two-page transition: the spec is snapshotted at startup
            let transition = NavTransition::init(ctx, Some(top.clone()));
            let forward = stack.len() > prev.len();
            let spec = if forward { self.transition_spec } else { self.pop_transition_spec };
            transition.detect(&Some(top.clone()), forward, &spec);
            transition.render(ctx, provider, |ctx, key, entry, is_prev| {
                // EntryStateScope: draining=is_prev (slide-out layer is read-only)
                ENTRY_STATE_SCOPE.provides(scope, || wrap_entry(ctx, key, entry, decorators));
            }, &spec);
        }
        ScenePlan::ListDetail => { /* two-column Row: list (weight 2) + detail (weight 3) */ }
        ScenePlan::Empty => {}
    }
}
```

## 4. Verification

- Unit tests (nav.rs, 17 of them):
  - `back_stack_push_pop_works`, `back_stack_remove_last_and_clear` (back stack operations)
  - `nav_display_renders_top_entry` (Home → push Detail7 → pop back to Home, including transition animation progress)
  - `list_detail_scene_renders_both_entries` (ListDetail two columns: with 2 stack entries list+detail render together; popping back to 1 degrades to SinglePane)
  - `remember_state_decorator_preserves_entry_state` (state pool: both covered-return preservation and pop cleanup scenarios)
  - `transition_midframe_renders_both_pages` (transition mid-frame: old and new pages in the same tree; the old page is removed after completion)
  - `pop_slideout_does_not_repollute_entry_state_pool` (slide-out layer draining is read-only — the pool is not re-polluted)
  - `transition_spec_fade_and_none` (default fade mid-frame; `Spec::none()` switches instantly)
  - `transition_shared_axis_midframe` (shared_axis + the `SlideOffset::Px` path)
  - `transition_specs_selected_per_direction` (push uses transition_spec / pop uses pop_transition_spec)
  - `is_pop_direction_diffing` (isPop list diffing: prefix subset=pop; whole-stack replacement/divergence/longer=navigate)
  - `content_key_shares_state_across_routes` (same contentKey shares a pool slot, cleanup only at the last instance, independent by default)
  - `entry_transition_override_wins_over_display_default` (entry transition override priority: push/pop foreground detection)
  - `scene_strategy_chain_priority_and_fallback` (custom Scene/strategy chain priority + SinglePane fallback)
  - `scene_strategy_switch_converges` (strategy chain switching: entries unchanged → instant switch (prevents dup-key), repeatedly switchable without freezing)
  - `dialog_entry_renders_as_overlay` (as_dialog marker: the main tree does not render dialog content, base stays constant, pop lifecycle)
- The full `cargo test -p winia --lib` suite passes, 657 tests (the timing-sensitive flaky ones in animated_size / lazy are unrelated to nav)
- Real demo (`examples/nav_demo.rs`, hands-on via the debug server):
  - Home → click "Open Detail 42" → `[Home, Detail(42)]` + Detail page ✓
  - Detail → click "Back" → `[Home]` + Home page ✓
  - **ListDetail mode**: two-column rendering (Home left column x=16 / Detail right column x=243) ✓
  - **Mode switching**: SinglePane ↔ ListDetail takes effect live (Detail moves from right column x=243 to single-column x=16) ✓
  - Stable across repeated navigation loops ✓; animation instrumentation logs confirm push/pop direction, completion cleanup, and zeroing at idle ✓


## 5. Roadmap (graded by gap, re-prioritized 2026-08-30)

Completed base layer (1.0-baseline era): SceneStrategy trait (simplified ScenePlan), NavTransition
spec transitions, NavEntryDecorator (on_pop broadcast + chained wrap), the remember_entry_state state pool.
Re-prioritized below per the §7 gap analysis:

**P0 — core semantic gaps (low cost, high value; do first)**
1. [x] **contentKey**: stable content id for NavEntry (default = deterministic hash of the key; overridable via
   `NavEntry::with_content_key`) — state pool slots, composition keys, and on_pop cleanup all switch to
   being keyed by contentKey. Unlocks Nav3 semantics: different routes with the same contentKey share state (e.g.
   all `Detail(id)` share a single edit state); the same key with different contentKeys can also coexist
2. [x] **isPop list diffing**: direction detection replaces the length heuristic — different first element = whole-stack replacement (not pop),
   new stack a prefix subset of the old = pop (mirrors `NavDisplay.isPop`); `set_stack` whole-stack replacement and
   equal-length replacement no longer misjudge direction/pick the wrong transition spec. Empty-stack extension: empty old stack = push, cleared = pop
   (winia allows an empty stack; Nav3 requires non-empty)
3. [x] **entry transition override**: `NavEntry::transition_spec` / `pop_transition_spec`
   builders (a typed equivalent of Nav3's NavDisplay.TransitionKey/PopTransitionKey metadata —
   typed fields replacing the Map<String,Any> erasure); priority = in-transition entry > NavDisplay
   default (push foreground = new stack top / pop foreground = the popped old entry; the popped entry's override is taken from the previous frame's route metadata
   mapping)
4. [x] **onPop timing** — equivalently solved and closed via the draining approach: pop-frame cleanup + read-only slide-out
   scope eliminates pool re-pollution; Nav3 defers cleanup to "leaving composition" because Compose's exiting content is still
   being composed; winia's draining semantics are equivalent and simpler (see §6 pitfall 7)

**P1 — architecture-level gaps (matched one by one as needed)**
5. [x] **Scene trait + SceneStrategy strategy chain**: the `Scene` trait (scene_key/entries/
   content — open for custom scene shapes) + the strategy list is tried in order with a SinglePane fallback (mirrors
   calculateSceneWithSinglePaneFallback); ListDetail became a built-in strategy (returns
   None with <2 entries); NavTransition moved to the scene-key dimension, with the old scene rebuilt from entry keys via the strategy
   chain deterministically; the scene key must distinguish implementation types (mirrors AnimatedSceneKey(KClass, key)).
   **Two-column animation (design decision 2026-08-30)**: the ListDetail scene key includes the contentKey of
   list/detail — a detail change is a scene change, going through a scene-level transition (using the configured transition_spec;
   the list column joins the transition as part of the scene). Compose's pane-level approach (constant sceneKey + AnimatedPane,
   material3-adaptive) relies on movableContentOf and contentKey-based dedup rendering — winia's slot table
   currently lacks that infrastructure (dup-key fail-fast / remember drifting per frame on non-composable paths, verified in testing),
   the pane-level approach is deferred until P1-9 lands, then re-evaluated
6. [x] **Dialog navigation** (winia's take on Nav3's OverlayScene/DialogScene):
   the `NavEntry::as_dialog()` marker (typed equivalent of the `dialog()` metadata) — consecutive
   dialog entries at the stack top are rendered as modal
   overlays via winia's top-level overlay infrastructure (`overlay::overlay::Dialog`) (the main tree does not render their content, the base scene unchanged → no scene-level transition on dialog open/close,
   dismiss = pop); deviations: single-layer overlay (winia overlay v1), no exit animation,
   plain remember in overlay content does not persist across frames (remember_entry_state pooling is unaffected)
7. [ ] **rememberNavBackStack persistence**: recovery across process death/configuration changes (mirrors
   rememberSerializable + NavBackStackSerializer open polymorphism — requires winia serialization infrastructure)
   — **evaluated and declined (2026-09)**: needs the full set of NavKey Serialize + open-polymorphism serializer
   infrastructure; desktop process-death recovery demand is weak. Will revisit when a real need appears.
8. [ ] **Scene/entry lifecycle**: capped at STARTED during transitions, RESUMED when settled, CREATED off-stack
   (requires a winia Lifecycle equivalent; `BackStackAwareDecorator` placeholder to be promoted)
   — **evaluated and declined (2026-09)**: introducing a Lifecycle system just for navigation is not worth it; during
   transitions the read-only draining already covers the core semantics (the slide-out layer does not pollute the state pool).
9. [ ] **movableContentOf equivalent**: cross-position slot-table identity — an entry moving between arbitrary positions in the composition tree
   keeps its state (the root fix for the plain remember limitation across pop/push; framework-level work)
   — **evaluated and declined (2026-09)**: cross-position slot-table identity is an architecture-level refactor; the `remember_entry_state`
   pool already covers the main "covered-return preservation" scenario; no forcing need.
10. [ ] **Predictive back**: gesture seek + cancel/commit replay + predictivePopTransitionSpec
    (low desktop relevance; the seekable-transition idea can be borrowed on its own)
    — **evaluated and declined (2026-09)**: an Android back gesture; a poor fit for the desktop platform.

**P2 — peripheral**
11. [~] Shared-element transitions (SharedTransitionScope)/sizeTransform
    — **after the 2026-09 "declined" evaluation, the `exp/nav-shared-transition` branch has implemented the first part**: the nav transition layer now
    publishes "scenes" (one id per layer — namespaced by host and layer role to avoid multiple displays of the same route colliding on ids —
    plus a visibility closure and an "is leaving" flag); the framework uses this to decide Source/Target when both ends are alive (**each marked
    key flies exactly once per jump**: in the demo hero and badge fly once each; before the fix it was 2 per key), alpha belongs to the scene,
    rectangles to the flight; also added `SharedEntryInSceneDecorator` (verified inert in every flow of the current demo; for the reason see
    §6 of that doc). For details, the Compose comparison, and measured numbers see `docs/nav-shared-transition.md`. `sizeTransform` is still not done.
12. [x] Multiple back stacks — NavBackStack is a plain value and naturally multi-instance; stitched entries display can be added on demand
13. [x] Typed EntryProvider DSL — winia uses match closures (idiomatic Rust; not chasing it)

**Additional gaps (added in the 2026-09-02 source re-review)** — not previously listed in this doc:
14. [x] **result API** (Nav3 ResultEffect/ResultEventBus/ResultEventBusNavEntryDecorator):
    passing results back to the previous page (A → B → back → A receives B's result). winia's reduced version (no coroutines):
    `ResultEventBus` (send/take one-shot consumption + peek — mirroring conflateAsState's
    "latest result" semantics) + NavDisplay remember + the `RESULT_EVENT_BUS_SCOPE`
    CompositionLocal (entry content reads it via `result_event_bus()`, including the dialog
    overlay). Under winia's composition model an entry re-runs on every recomposition — take semantics naturally match
    "process the result once after returning", with no coroutine subscription needed
15. [x] **navigation event** (Nav3 rememberNavigationEventState/NavigationBackHandler):
    implemented as a per-window back dispatcher with overlay priority, a JNI bridge for the Android
    system back gesture, and a `NavDisplay` predictive pop preview. See
    [`back-navigation.md`](back-navigation.md) for the design and status.
16. [x] **general metadata** (Nav3 NavMetadataKey + metadata{} DSL): `NavMetadata`
    = `HashMap<TypeId, Box<dyn Any>>` (TypeId-keyed type safety — the Rust equivalent of Kotlin's string key +
    cast); NavEntry::metadata()/metadata_ref(), Scene::metadata()
    (default = the top entry's metadata — Nav3 semantics)
17. [x] **SceneDecoratorStrategy** (Nav3 scene-level decoration, overlays exempt): appends decoration to scene content
    (e.g. a bottom navigation bar). The `SceneDecoratorStrategy` trait (decorate_scene wraps and
    returns a new scene) + NavDisplay::scene_decorator_strategies/add_scene_decorator
    (applied as a chain, later additions outermost; dialog scenes are skipped)
18. [x] **Scene trait gains previousEntries/metadata**: `Scene::previous_entries()`
    (empty by default — winia's exit scene is held by NavTransition, functionally equivalent; lets custom scenes
    access it explicitly) + `Scene::metadata()` (default = the top entry's metadata)
19. [x] **DialogProperties parameterization** (Nav3 dialog(dialogProperties): dismissOnBackPress/
    dismissOnClickOutside): `NavDialogProperties` (the desktop-relevant subset:
    dismiss_on_click_outside) + `NavEntry::as_dialog_with(props)`; the dismiss
    idempotency guard is unchanged

**Transition extensions (2026-09-02)**:
20. [x] **Custom duration/easing**: `NavTransitionSpec::duration(Duration)` /
    `easing(Arc<dyn Interpolator>)` — uses the 29 interpolators built into the animation system
    (EaseIn/Out/InOut × Sine/Quad/Cubic/Quart/Quint/Expo/Circ/Back/Elastic/
    Bounce + Linear), no longer hardcoding 300ms EaseInOutCubic; the spec snapshot semantics are preserved
21. [x] **Scale primitives**: `NavEnter::ScaleIn { initial_scale }` /
    `NavExit::ScaleOut { target_scale }` (scaling around the center — mirrors Compose
    scaleIn/scaleOut)

## 6. State preservation implementation (the remember_entry_state state pool)

**Problem**: winia's `remember` state is bound to the **composition slot lifetime** — an entry's slot is destroyed when its subtree is removed,
so plain `remember` is always lost across pop/push (verified: in a real GUI, remember wrapped in `ctx.key(key)` is
rebuilt after pop, with the State id drifting).

**Approach** (an external state pool mirroring Nav3's SaveableStateHolder):
- NavDisplay holds an `Arc<Mutex<HashMap<(u64, u32, TypeId), Box<dyn Any>>>>` state pool (remember stable across frames)
- `remember_entry_state(init)`: reads/creates `State<T>` from the pool — slot key = (entry key hash, call sequence number, TypeId)
- On pop, `clear_entry_state` cleans up that entry's slots (mirrors Nav3 removeState)
- While an entry renders, a scope (pool + key + slot counter) is provided via the `ENTRY_STATE_SCOPE` CompositionLocal;
  **the slide-out layer (the old page during a transition) uses a draining read-only scope** — hits return the existing slot, misses are not inserted into the pool,
  preventing the re-running content from re-inserting just-cleaned slots during the slide-out

**Key implementation details** (pitfall log):
1. **The key hash must be deterministic**: `DefaultHasher` is randomly seeded — the same value hashes differently each time → the pool never hits.
   Switched to a hand-written FNV-1a hasher (same origin as winia's mix_key).
2. **The slot counter resets every frame**: `counter.set_silent(0)` before entry rendering — seq is assigned as "the Nth
   state within the entry" (the same call position uses the same seq each frame); otherwise cross-frame accumulation drifts the slot keys.
3. **counter reads/writes use peek/set_silent**: `get()` registers a dependency + `set()` notifies, which triggers a recomposition storm
   (remember_entry_state is called every frame → counter changes → recompose → infinite loop).
4. **The pool uses Arc<Mutex> instead of State<HashMap>**: HashMap<Box<dyn Any>> does not satisfy State's
   Clone/PartialEq bounds; Arc<Mutex> is interior-mutable and only needs remember for persistence.
5. **The scope uses CompositionLocal instead of a bare thread_local** (refactor): the first version used a bare
   `thread_local RefCell<Option<Scope>>` with manual set/None — residue left on panic,
   nested-scope crosstalk, `expect` runtime panics. Refactored to `CompositionLocal.provides` (PopGuard
   pops automatically, panic/nesting safe — aligned with winia Theme/Density/SelectionRegistrar's
   scope pattern) + `try_current` (graceful error outside the scope).
6. **The slot key includes TypeId** (type safety): slot key = (entry key, sequence number, TypeId) — different
   types never collide on a slot, and a hit is type-correct (downcast failure fails fast rather than silently creating a new one).
7. **Slide-out layer draining read-only** (re-pollution defense): the pop frame cleans the pool first, then renders — during the
   300ms slide-out the old page's content re-runs every frame; if `remember_entry_state` still did miss→insert it would
   re-insert the just-cleaned slots (only cleaned again on the next pop, breaking the removeState semantics). The slide-out scope
   sets `draining=true`: hits return the existing slot, misses return a one-shot State that is not inserted into the pool.
   Regression test: `pop_slideout_does_not_repollute_entry_state_pool`.

**Nav3 semantics alignment**:
- **Covered-return preservation**: an entry still on the back stack (covered, not popped) → its state is preserved on return
  (verified: Detail count 3 → Settings → back → count 3)
- **Pop cleanup**: an entry removed from the back stack → state pool cleaned → a fresh push gets brand-new state
  (verified: back to Home → re-enter Detail → count 0)

**Verification**: unit tests `remember_state_decorator_preserves_entry_state` (covered-return preservation + pop cleanup
in both scenarios) + `pop_slideout_does_not_repollute_entry_state_pool` (draining regression); hands-on demo verification;
The full suite passes, 657 tests.

## 7. Gap analysis (androidx-main 2026-08 vs winia, 2026-08-30)

Derived by checking androidx-main `navigation3` file by file (11 runtime files + 14 files in the ui/scene packages).
Grading: ✅ aligned / **P0 core semantics** (low cost, high value) / **P1 architecture-level** / **P2 peripheral** / 🔀 different design trade-off (winia behavior kept).

### Aligned ✅
NavKey marker interface, NavBackStack state wrapper, NavEntry, entryProvider (winia uses a match closure —
idiomatic Rust), NavEntryDecorator (on_pop broadcast + chained wrap), SaveableStateHolder equivalent
(the remember_entry_state pool + draining), ContentTransform-isomorphic transition specs (enter/exit primitives,
default fade, spec snapshot, directional z-order), onBack semantics (winia pops directly from the user; equivalent).

### P0 core semantics
| # | Nav3 mechanism (source location) | winia status | Notes |
|---|---|---|---|
| 1 | `contentKey` (NavEntry.kt: default `"$key:$class"`) — decorator state sharing, transition-time entry dedup, animation keys, and onPop detection all rely on it | replaced with a key hash, not overridable | Unlocks: routes with the same contentKey share state; same key with different contentKeys coexist. [x] implemented |
| 2 | `isPop` list diffing (NavDisplay.kt:898-909): different first element = whole-stack replacement, not pop; prefix subset = pop; divergence = navigate | length heuristic (len comparison) | set_stack/equal-length replacements would misjudge direction. [x] implemented (winia's empty-stack extension: empty→non-empty=push, cleared=pop) |
| 3 | metadata typed key DSL (NavMetadataKey + metadata{}); transition override priority: in-transition NavEntry.metadata > Scene.metadata (default = top entry) > NavDisplay default | no general metadata; transition override already has a typed equivalent: NavEntry::transition_spec/pop_transition_spec ([x]) | per-scene/general metadata awaits the Scene trait (P1-5) |
| 4 | onPop timing: popped && left composition && last instance of that contentKey, callbacks in reverse order (DecoratedNavEntries.kt:206-221) | immediate callback on the pop frame + pool cleanup + read-only draining | equivalently solved ([x] closed); the "last instance" semantics came along with the contentKey alignment |

### P1 architecture-level
| # | Nav3 mechanism | winia status |
|---|---|---|
| 5 | Scene is a trait (key/entries/previousEntries/content/metadata default = top entry) + the SceneStrategy strategy chain (tried in list order, SinglePane fallback) + SceneDecoratorStrategy (scene-level decoration, overlays exempt) | Scene trait + strategy chain aligned ([x]: scene_key/entries/content, SinglePane fallback); two-column animation = scene-level transition (pane-level deferred to P1-9); SceneDecoratorStrategy and scene-level metadata not done |
| 6 | OverlayScene/DialogScene: overlay navigation (overlaidEntries, onRemove suspend exit animation, rendered above AnimatedContent, only the top layer RESUMED, declared via the `dialog()` metadata) | as_dialog marker + winia overlay modal overlays ([x]: base scene constant, dismiss=pop, pooled state preservation); onRemove exit animation/multi-layer stacking not done |
| 7 | rememberNavBackStack: rememberSerializable + NavBackStackSerializer open polymorphism, process-death recovery | in-memory only |
| 8 | Scene lifecycle: STARTED during transitions/RESUMED when settled; off-stack entries capped at CREATED (BackStackAwareLifecycleNavEntryDecorator real implementation) | no Lifecycle system; the same-named decorator is a placeholder |
| 9 | movableContentOf (SceneSetupNavEntryDecorator): entries wrapped as movable content, so state survives moving across composition positions — **Compose's answer to winia's plain remember limitation** | the slot table assigns identity by composition position; no cross-position movement. Testing found two more related gaps: ① on non-#[composable] paths (trait methods like Scene::content) the remember slot key drifts per frame (the counter is not reset), requiring an explicit key via remember_at_key; ② scene/statement-group params comparison cannot see changes in parameters without PartialEq (&dyn Scene, etc.), so critical statements need ctx.key(scene_key) to force Enter — the two-column pane-level animation experiment (2026-08-30) was rolled back to a scene-level transition, limited by these three issues |
| 10 | Predictive back: NavigationEvent + SeekableTransitionState.seekTo(progress) gesture tracking, cancel/commit replay, predictivePopTransitionSpec(swipeEdge) (Android default scaleOut(0.7)+spring fadeIn) | none |

### P2 peripheral
- Shared-element transitions (sharedTransitionScope + SharedEntryInSceneNavEntryDecorator), sizeTransform, contentAlignment
- Multiple back stack stitching (multiple rememberDecoratedNavEntries instances + adding entries — winia's NavBackStack
  is a plain value and naturally multi-instance; stitched display added on demand)
- NavDisplay looks only at Scene.metadata to decide the ContentTransform; during a transition, when one entry appears in multiple scenes only the
  highest-z one renders (deduped via LocalEntriesToExcludeFromCurrentScene)

### 🔀 Different design trade-offs (winia behavior kept)
- **Empty stack**: Nav3 `require(isNotEmpty)`; winia allows an empty stack and renders nothing (desktop-friendly)
- Whole-list replacement `State<Vec<K>>` vs SnapshotStateList fine-grained notifications
- Declarative NavTransitionSpec/primitives vs Kotlin closure ContentTransform (a language capability difference)
- Input-blocking layer during transitions (a fallback for winia hit-testing not accounting for graphics_layer offsets — Compose has no such problem)
- Shared tween 300ms vs Nav3's default tween(700)
