# ADR: application lifecycle and a ViewModel equivalent

Status: implemented for desktop (option B). `runtime::lifecycle` has the state machine, the per-window
owner, `lifecycle_effect`, and the view-model store; the window event loop drives it from `winit` facts.
The Android source is the remaining piece and is additive: the owner already accepts manual transitions,
so a template hook only has to call `move_to`.

## Correction to the first draft

The first version of this record argued that half of Android's lifecycle states have no cause on
desktop and proposed shrinking the state set to three. That reasoning was wrong for this project:
winia targets Android, and a desktop-shaped enum baked into a cross-platform framework would make the
Android path a permanently special case. Every Android state has a desktop cause — the mapping is just
less obvious, and it belongs in a table rather than in a smaller enum.

The second correction: my draft listed `PAUSED` and `STOPPED` as states. They are **events**. Compose
(`androidx.lifecycle.Lifecycle.State`) has five ordered states — `DESTROYED < INITIALIZED < CREATED <
STARTED < RESUMED` — and six events `ON_CREATE`, `ON_START`, `ON_RESUME`, `ON_PAUSE`, `ON_STOP`,
`ON_DESTROY`. Aligning means using that shape, not an approximation of it.

## Context

Every Compose application can ask "is this screen still in front of the user?" and can keep state that
outlives a single composition. winia cannot:

- **Effects are slot-scoped, not lifecycle-scoped.** `LaunchedEffect` / `DisposableEffect` /
  `produce_state` stop when the composable leaves the tree. Nothing stops them when the window is
  hidden or minimised, or when the Android Activity is paused — the composition is still alive, so a
  polling effect keeps polling behind a minimised window.
- **No observer surface.** There is no owner, no observer, no event stream.
- **No state that survives its composable.** `remember` dies with the slot; `saveable` survives process
  restarts but is keyed to the tree, not to a stable identity.
- **Android has no Activity lifecycle bridge.** `winia/src/platform/android` has JNI bridges for back
  gestures and permissions only. The Activity host itself is outside this crate (the Android template),
  so forwarding `onStart`/`onResume`/… needs a template change as well as a JNI entry point.
- **Desktop signals exist but are not surfaced.** `winit` delivers `WindowEvent::Focused` (handled
  internally at `app_state/handlers.rs:943`) and `WindowEvent::Occluded` (no window-event handling
  today; only the wgpu surface reports its own occlusion). Window placement already distinguishes
  `WindowPlacement::Minimized`, and `is_visible` / `is_minimized` are already used by the popup host.

`runtime/lifecycle.rs` is **not** this: it holds per-Composer bookkeeping for declarative `Window`
nodes (which declarations were rebuilt, which asked to close). The name is a trap; rename it to
`window_declarations` when this work lands.

## Platform mapping

One state machine, two sources. A platform that cannot distinguish a transition must **collapse it at
the same instant** (e.g. no occlusion signal: hide means `ON_STOP` directly) and must never invent a
state it cannot justify.

| State | Android source | Desktop (`winit`) source |
| --- | --- | --- |
| `INITIALIZED` | owner constructed, no callback yet | window declaration composed, no native window |
| `CREATED` | `onCreate` | native window created |
| `STARTED` | `onStart` (visible) | shown and not minimised (`is_visible`, `!is_minimized`) |
| `RESUMED` | `onResume` (interactive) | `Focused(true)` and not `Occluded(true)` |
| `STARTED` (down) | `onPause` | `Focused(false)` |
| `CREATED` (down) | `onStop` | `Occluded(true)`, minimised, or hidden |
| `DESTROYED` | `onDestroy` | window closed / declaration removed |

Consequences worth stating, because they surprise people coming from Android:

- On desktop, `ON_PAUSE` fires whenever the user clicks another window. That is the honest cause, and
  it is what makes "pause the game loop when the window is not focused" work.
- Android `onDestroy` also fires for configuration changes, where the state really is destroyed; the
  composition that follows needs a `ViewModel` to survive. That is the Android reason the store exists,
  and on desktop it is still useful for state that must outlive a window's tree.
- One window = one owner (Android: one Activity = one owner). A multi-window desktop app has several
  owners at different states at once, which is correct and matches Android's multi-Activity case.

## Android forwarding

On Android the Activity is the authority, and winia only sees what the host forwards. Two layers:

1. **Coarse, no host change.** `winit`'s `resumed` / `suspended` callbacks are wired to `Start` +
   `Resume` and `Stop`, so an app that forwards nothing still stops work in the background and resumes
   it on return.
2. **Exact, by extending one class.** `winia-cli` ships `com/winia/WiniaActivity.java` into every
   generated Android project. It extends `com.google.androidgamesdk.GameActivity` (the base winit's
   `android-game-activity` feature requires), forwards all five Activity callbacks, attaches the back
   bridge, and keeps the legacy `onBackPressed` path. An application's own activity is then:

```java
public class MainActivity extends com.winia.WiniaActivity {
}
```

The Java class declares one `native` method, whose Rust side is
[`winia/src/platform/android/lifecycle.rs`](../winia/src/platform/android/lifecycle.rs): it decodes the
integer and calls `runtime::lifecycle::notify`, which only queues and wakes the loop. The events are
applied at the top of the next event-loop pass, so a JNI callback never touches a composition.
Duplicates are harmless — a repeated `onStart` targets the state it is already in.

Codes: `1` Create, `2` Start, `3` Resume, `4` Pause, `5` Stop, `6` Destroy, decoded by
`runtime::lifecycle::android::event_from_code` (unit-tested on every platform).

On Android `sync_lifecycle` is a no-op on purpose: deriving from desktop facts would push a paused
window back to `STARTED` on the next pass.

## Deviation: the application root has no owner

Compose provides `LocalLifecycleOwner` at the Activity, so `LifecycleStartEffect` works anywhere in the
composition. winia attaches the owner to a **window's** composer instead.

Reason: on desktop one tree may declare several windows, and each has its own state. A root-level owner
would have to pick one window and report its state as if it were the whole application's — wrong in a way
that is hard to notice. An ownerless root fails loudly in the only place it can be noticed (nothing runs)
and is documented at every entry point instead.

Consequence: `lifecycle_effect` / `lifecycle_state` composed at the application root do nothing. The
effect belongs inside the window content:

```rust
Window::new().build(ctx, |ctx| {
    lifecycle_effect(ctx, LifecycleState::Started, on_enter, on_exit);
});
```

## Deviation: a destroyed window can be revived

Android destroys and recreates the Activity, while the desktop window and its composers outlive it. A
window owner that reached `DESTROYED` would therefore stay dead for the rest of the process: every
effect on that window silent, `lifecycle_state` answering `DESTROYED` forever, and nothing to re-enter
with. `LifecycleOwner::restart` is the one exit from that state. It clears the view-model store — a new
Activity instance must not inherit the previous instance's state — and returns the owner to
`INITIALIZED`. `PerWindow::apply_lifecycle_event` calls it when a `Create` arrives, which is exactly the
recreated Activity's first callback, and only then, so a window that never died is untouched.

Compose has no counterpart because it has no counterpart problem: its `LifecycleRegistry` belongs to one
Activity instance, and a recreate builds a new one. winia's owner belongs to the window, so the state
machine has to admit a second life. Everything else about `DESTROYED` stays terminal — `move_to` and
`send` still reject every transition out of it, and only `restart` may leave.

## Compose effect API coverage

`androidx.lifecycle:lifecycle-runtime-compose` has three effect entry points; winia maps each one:

| Compose | winia | Note |
|---|---|---|
| `LifecycleEventEffect(event) { }` | `lifecycle_event_effect(ctx, event, callback)` | Panics on `LifecycleEvent::Destroy`, as Compose throws `IllegalArgumentException` for `ON_DESTROY`. |
| `LifecycleStartEffect(key1) { onStopOrDispose { } }` | `lifecycle_start_effect(ctx, &keys, on_start, on_stop_or_dispose)` | Two closures; the cleanup half cannot be left out. |
| `LifecycleResumeEffect(key1) { onPauseOrDispose { } }` | `lifecycle_resume_effect(ctx, &keys, on_resume, on_pause_or_dispose)` | Same shape, at `RESUMED`. |

Two deviations:

1. **No scope object.** Compose returns a `LifecycleStartStopEffectScope` whose mandatory final statement
   is `onStopOrDispose { }`, so a missing cleanup clause is a Kotlin compile error. Rust passes the
   cleanup as a parameter: the same guarantee with one fewer concept.
2. **No `rememberUpdatedState`.** Compose uses it to keep one observer while following a newer
   `onEvent` closure. winia's slot holds an `Arc<Mutex<Option<Arc<dyn Fn()>>>>` that every pass
   overwrites, which keeps the observer single for the same reason — and is asserted directly by
   `an_event_effect_follows_the_latest_closure_without_stacking_observers`.

The paired effects are the named form of `lifecycle_effect_keyed` at `STARTED` / `RESUMED`, so the key
restart and the dispose path are the ones the state-machine tests already cover.

**Crossings are replayed, not sampled.** Each call site registers one observer that turns every event
into an *edge* (crossed above or below the threshold) and queues it; the side effect at the next commit
drains the queue in order. Sampling the current state instead would collapse a hide-and-show that both
land between two passes — which is exactly what one event-loop pass does when `take_pending` drains
several queued Activity callbacks at once — into "still active", and the cleanup would never run.
`a_cycle_that_both_land_before_the_next_frame_still_stops_and_restarts` pins that shape.

Callbacks therefore run at the next commit rather than inside the event, which is the one remaining
difference from Compose (its observers run the body synchronously). Keeping user code off the event
path is what lets a JNI callback stay a queue append.

## Navigation entries own their lifecycle

A window owner answers "is this window interactive". A navigation entry needs a different question
answered — "is this entry still on the back stack" — and Nav3 answers it by giving every entry its own
`LifecycleOwner`: `RESUMED` while the content key is in the back stack, `CREATED` once it has left it,
and never above the window's own state. `BackStackAwareDecorator` implements that here.

Mechanics worth knowing:

- The cap is `min(window_state, cap)` through `LifecycleState::clamped_to`, floored at `CREATED` because
  `INITIALIZED` is not a state an owner can be moved to.
- The owner is remembered in the entry's composition slot, so it is per content key and disappears with
  the entry; effects keep their dispose halves as the cleanup path.
- The subtree sees it through `LIFECYCLE_OWNER_LOCAL`, which `ComposeCtx::lifecycle_owner` consults
  before the window owner. `window_lifecycle_owner` skips the scope, which is what the decorator itself
  needs to read the uncapped parent.
- An entry that is only draining out of a transition is capped too: `NavEntryDecorator::wraps_draining`
  lets exactly the decorators that do not need a composition key or the state pool run on that layer.

Dialogs render through the overlay host's own composer rather than the page's. That composer is given
the window owner when it is created (`sync_overlay_desc`), so `lifecycle_state` inside a dialog answers
instead of returning `None`, and the dialog entry is wrapped by the same `BackStackAwareDecorator`: it
is still a back-stack entry, and as the top of the stack it is capped by the window like any other.
Only the lifecycle decorator applies there — the overlay composer has no shared state-holder slot, and
the state holder never applied to dialogs anyway.

## Surface (what a component touches)

- `LifecycleState` — the five ordered states, with `is_at_least(state)`.
- `LifecycleEvent` — the six events, delivered to observers in order.
- `LifecycleOwner` — one per window, held by the platform layer; `add_observer` / `remove_observer`,
  and `current_state()`.
- `LocalLifecycle` — a `CompositionLocal<Option<LifecycleOwner>>`, so a composable can read the state
  (and recompose when it changes) or register an observer without threading a parameter.
- `lifecycle_effect(at_least, on_enter, on_exit)` — runs the body when the owner is at or above the
  state, tears it down when it drops below. This is the primitive `LaunchedEffect` cannot express, and
  it is what a camera, sensor, or poll wants.
- `lifecycle_effect_keyed(at_least, keys, on_enter, on_exit)` — same, but a changed key tears the body
  down and starts it again (Compose's `LifecycleStartEffect(key1, key2, ...)`). The teardown runs the
  `on_exit` that belonged to the body being replaced, not the one for the new keys.
- `remember_view_model(ctx, || Value)` plus `ViewModelStore` keyed by type and cleared on `DESTROYED`.

## Options

### A. Full parity

The surface above **plus** Android Activity forwarding in the template, `LocalViewModelStoreOwner`,
`ViewModelProvider` factories, saved-state handle, and `LifecycleRegistry`-style manual state setting
for hosts that are not winit/Android.

Cost: 600-900 lines plus a template change and an Android device test. Worth it only if a real Android
app is imminent.

### B. The surface above, desktop source first (recommended)

Everything in "Surface", driven by `winit` on desktop, with the Android mapping documented but not yet
forwarded. The state machine, events, owner, local, effect, and store are all built; only the Android
source is missing, and it is additive because the owner already accepts manual transitions.

Cost: 350-450 lines plus tests, then ~150 for the store. No template change, no device test.

### C. Defer

Document today's truth — effects are slot-scoped — and let components poll a visibility flag they
maintain themselves. Zero cost, and it is what the framework does implicitly already.

Cost: every application reinvents it, and the Android path will hit the `onPause` problem with a
camera or sensor running.

## Recommendation

**B**, in three commits: (1) state machine, events, owner, and the desktop source; (2) `LocalLifecycle`
and `lifecycle_effect`; (3) the view-model store. Keep the Android translation table in the module docs
so the follow-up is mechanical, not a redesign.

## Debugging

`WINIA_LIFECYCLE_TRACE=1` prints every transition, with the events it emitted:

```text
[lifecycle] Initialized -> Started via [Create, Start]
[lifecycle] Started -> Resumed via [Resume]
[lifecycle] Resumed -> Destroyed via [Pause, Stop, Destroy]
```

Those three lines are what a real `window_api_demo` produced on start and close; they are the
end-to-end check that the wiring, not only the state machine, works.

## Test strategy (for B)

- The state machine as a pure unit: every legal transition, rejection of illegal ones (no jumping
  `DESTROYED` back to `RESUMED`), and observers notified in event order.
- Desktop source driven by synthetic `Focused` / `Occluded` / minimise events, not a real window.
- `lifecycle_effect` runs on entering the threshold, tears down on leaving, and does not re-run for a
  transition that stays above it (focus change while already `STARTED`).
- A store entry survives recomposition and a pause, and is cleared exactly once on `DESTROYED`.
- Negative controls: remove each transition and the corresponding test must fail.

## Non-goals

- Process-death restoration: `saveable` covers its slice; Android `onSaveInstanceState` is a separate
  bridge.
- Saved-state handles and factory graphs: a constructor closure and a type-keyed store are enough.
- `LifecycleRegistry` for arbitrary hosts: add it when a host needs it, not before.

## Decisions taken

0. **Visibility is recorded where the reveal happens, not polled.** winia creates its native window
   hidden and shows it after the first frame; the platform's `is_visible` reported both states for the
   same window within one startup, which drove the owner up and back down (an effect would have started
   and stopped). `PerWindow::revealed` is set where the window is shown — creation, and `Command::Visible`
   — so `CREATED` means exactly "not shown yet". Minimise is still polled, because Windows sends no event
   for it.
1. **Occlusion means `ON_STOP`, not `ON_PAUSE`.** A fully occluded window is not visible, which is what
   Android's `onStop` describes; `onPause` is "visible but not interactive". `winit` only reports full
   occlusion, so there is no partially-visible case to split. Focus loss alone is `ON_PAUSE`.
2. **Per-window owner.** It matches Android's per-Activity model. An application-scoped tier for the
   view-model store is not needed yet; a multi-Activity app is the trigger to add one.
3. **No default threshold.** `lifecycle_effect` takes `at_least` explicitly rather than hiding a choice;
   `STARTED` is the documented usual value (pause only when hidden), and `RESUMED` is for work that must
   stop whenever the window is not focused.
4. **`send` is strict.** It applies exactly one legal rung and rejects anything else; a host that
   collapsed a transition calls `move_to`, which fills in the intermediate events itself.
5. **`lifecycle_event_effect` refuses `Destroy` by panicking.** Compose rejects `ON_DESTROY` because
   the composition is gone before the owner is destroyed, so the callback could never run; silently
   accepting it would look like a working observer that never fires. A panic names the mistake at the
   call site instead, and the paired effects are the documented place to release work.
6. **Effects replay crossings instead of sampling state.** The first version read the state at
   composition time; a stop and start inside one pass were then invisible, so `on_exit` never ran. An
   observer now records the edges and the effect replays them at the next commit. Measured: before the
   change a `Started -> Created -> Started` cycle produced `["start"]`, after it `["start", "stop",
   "start"]`.
7. **Only a `Create` may revive a destroyed window.** The alternative — replacing the owner object — was
   rejected because call sites remember closures against one owner and would keep watching the dead one:
   effects would need an owner-change key to re-register. Keeping the object and resetting its state
   leaves observers and effects intact, and the recorded edges then replay the exit and the new entry on
   their own.
