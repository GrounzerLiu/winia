# ADR: application lifecycle and a ViewModel equivalent

Status: proposed, not implemented. This record exists so the choice is made once, deliberately, instead
of being discovered halfway through an implementation.

## Context

Every Compose application can ask "is this screen still in front of the user?" and can keep state that
outlives a single composition. winia cannot:

- **Effects are slot-scoped, not lifecycle-scoped.** `LaunchedEffect` / `DisposableEffect` /
  `produce_state` stop when the composable leaves the tree. Nothing stops them when the window is
  hidden, minimised, or the app is in the background — the composition is still alive, so a polling
  effect keeps polling behind a minimised window.
- **No observer surface.** There is no owner, no observer, no event stream. A component that wants to
  pause a camera or a sensor has nothing to subscribe to.
- **No state that survives its composable.** `remember` dies with the slot; `saveable` survives process
  restarts but is keyed to the tree, not to a stable identity.
- **Android has no Activity lifecycle bridge.** `winia/src/platform/android` has JNI bridges for back
  gestures and permissions only; nothing observes `onResume` / `onPause` / `onDestroy`.
- **Desktop signals exist but are not surfaced.** `winit` delivers `WindowEvent::Focused` (handled
  internally at `app_state/handlers.rs:943`) and `WindowEvent::Occluded` (no window-event handling today; only the wgpu
  surface reports its own occlusion). Neither
  becomes a lifecycle state a composable can read.

`runtime/lifecycle.rs` is **not** this: it holds per-Composer bookkeeping for declarative `Window`
nodes (which declarations were rebuilt, which asked to close). The name is a trap and should probably
be renamed to `window_declarations` when this work lands.

## Decision to make

Four things have to be chosen before any code is worth writing:

1. **Source of truth.** Window-level (`winit` focus/occlusion/minimise) or application-level (a single
   `AppLifecycle` for the process)? Android's model is Activity-level, which on desktop maps better to
   a window than to the process.
2. **State set.** Android has CREATED / STARTED / RESUMED / PAUSED / STOPPED / DESTROYED. winia has no
   Android Activity recreation, so the middle states would have no distinct cause on desktop.
3. **How a component observes it.** As a `State` it recomposes (simple, consistent with everything else);
   as an observer list it does not (needed for "run this once on resume"). Compose uses an observer
   plus `LocalLifecycleOwner`.
4. **What stands in for `ViewModel`.** A store keyed by type and owner, surviving recomposition and
   backgrounding, cleared when the owner is destroyed.

## Options

### A. Compose/Android parity

`LifecycleOwner` + `LifecycleObserver` + the six events + `LocalLifecycleOwner` + `ViewModelStore` +
`ViewModelProvider` + `LocalViewModelStoreOwner`, with an Android Activity bridge and a desktop source.

Cost: roughly 600-900 lines plus tests, and a public surface that has to be right the first time. It also
needs the Android side to actually deliver Activity callbacks (today the Activity is a JNI global
reference; nothing forwards lifecycle).

### B. Minimal, honest subset (recommended)

- `LifecycleState` — a small enum with what winia can actually distinguish: `Active`, `Inactive`
  (window hidden/minimised/occluded), `Destroyed`. Three states, three real causes on every desktop
  platform; Android maps `onResume`→Active, `onPause`→Inactive, `onDestroy`→Destroyed once the bridge
  exists.
- A per-window `LifecycleOwner` exposed as a composition local (`LocalLifecycle`), so a component reads
  the current state and recomposes when it changes.
- One effect, `lifecycle_effect(on = [Active], ...)`: runs its body when the owner enters a listed
  state and its cleanup when it leaves. That single primitive covers pause/resume, and it is the piece
  `LaunchedEffect` cannot express.
- `ViewModelStore` keyed by owner and type, with `remember_view_model(ctx, || ...)`; cleared on
  `Destroyed`. No annotations, no factory graph.

Cost: roughly 250-350 lines plus tests. Desktop-only source (winit) in the first pass.

### C. Defer

Document today's truth — effects are slot-scoped — and let components poll a visibility flag they
maintain themselves. Zero cost, and it is what the framework does implicitly already.

Cost: every application reinvents it, and the first Android app will hit the `onPause` problem with a
camera or sensor running.

## Recommendation

**B**, in two commits: (1) owner + local + `lifecycle_effect` driven by `winit` events; (2) the view-model
store on top. Defer A, because parity's extra states have no cause on desktop and the Android bridge is
a separate piece of work with its own risks.

## Test strategy (for B)

- Owner transitions driven by synthetic `Focused`/`Occluded` events, not by a real window.
- `lifecycle_effect` runs on entering a listed state, cleans up on leaving, and does not re-run when the
  state changes to one not listed.
- A store entry survives a recomposition and a state change, and is cleared exactly once on `Destroyed`.
- Negative control for each: remove the transition and the test must fail.

## Non-goals

- Process-death restoration: `saveable` already covers its slice; Android `onSaveInstanceState` is a
  separate bridge.
- Configuration changes with Activity recreation: winia has no Activity recreation to survive.
- A DI graph for view models: a constructor closure is enough.

## Open questions for the decision

1. Window-level or app-level owner? (Recommendation: per window, because that is where the cause lives.)
2. Is `Inactive` on occlusion/ minimise the right trigger, or should a paused effect also stop when the
   window merely loses focus?
3. Should the view-model store be opt-in per component or automatic for every `#[composable]`?
