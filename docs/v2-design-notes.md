# Winia v2 — architecture design document

> ⚠ **Historical record — the v1 → v2 design round, kept as written.** This is the
> design sketch the rewrite was planned against, not a description of the tree
> today: §2's layers and §4's module tree predate the `core/` → `runtime/` and
> `ui/` → `components/` restructures, §5's roadmap is from that round, and the
> workspace §7 names directories that no longer exist (`proc-macro/` is
> `winia-macros/`, `material_color_utilities/` is `material-shapes/`). For what the
> code actually is now, read [`architecture.md`](architecture.md); this file is
> kept for the design intent (§1), the Compose comparison (§3.7) and the decision
> log (§6), which are still worth reading.
>

> ⚠ An early design draft; parts are outdated. The "design principles status check" chapter of this document has been updated along with compose-core.
> Version: 0.1.0  
> Status: design phase  
> Goal: a declarative cross-platform GUI framework based on winit + skia-safe, with an architecture modeled on Jetpack Compose

---

## 1. Project philosophy

### Why the rewrite?

Winia v1 (D:\winia) was a functional prototype, but it had the following structural problems:

| Problem | Impact |
|------|------|
| `ItemData` with 25+ fields, mixed responsibilities | layout/state/animation/events all coupled in one struct |
| `ItemEvent` with 22 fields, 1100+ lines | the event system could not be extended, and the `impl_noop!` macro was hard to debug |
| `Shared<T>` used PhantomData to tell reads from writes | type-alias explosion (SharedF32, SharedBool...), a hard tokio dependency |
| Missing a composition engine layer | state changes triggered full recomputation directly, with no batching/dependency tracking |
| Layout and drawing coupled | 60000 lines of Flex layout, with measure/layout/draw logic interleaved |
| `unwrap()`/`panic!()` everywhere | a crash in the render path = the whole window disappears |

### Design principles

1. **Declarative first** — the user describes what the UI is; the framework handles how to render it
2. **Clear layering** — each layer has a clear responsibility boundary and can be tested independently
3. **Pure Rust** — no macro DSL; Builder + closures implement the declarative API
4. **Zero magic** — no reliance on proc-macros for syntax transformation (the existing proc-macro is only used for attribute generation)
5. **Incremental updates** — a state change only triggers recomposition of the affected composables
6. **Recoverable errors** — crash boundaries; a render failure does not affect window survival

### Design principles status check (2026-08, the compose-core branch)

> The principles above are **design intent**. Some drifted during evolution; this is recorded honestly so later readers do not infer the current state from outdated principles.

| Principle | Status | Notes |
|------|------|------|
| 1 Declarative first | ✅ done | Builder + closures + `ComposeCtx`, with the composition/materialization/layout layers separated |
| 2 Clear layering | ⚠️ partial | the materializer has been split out (`core/materialize.rs`); `app.rs` (events+focus+selection+IME) and `composer.rs` (composition+dependency scheduling) are still oversized |
| 3 Pure Rust / no macro DSL | ❌ drifted | the `#[composable]` proc macro (`winia-macros`) is the core of the composition API — nested composables rely on it to inject the statement context; "minimize macros" is the current line |
| 4 Zero magic | ❌ drifted | macros + thread_local dependency tracking (`DEP_BUFFER`/`DEP_MODE` — P2-3 removed the raw pointers in favor of a data-buffer approach); dependency registration is an implicit bridge |
| 5 Incremental updates | ✅ done | slot-level dirty + Skip subtree restore + two-stage dependencies (composition deps → recomposition / layout deps → re-measure only, no recomposition) |
| 6 Recoverable errors | ❌ not done | a panic on the render/measure path crashes the window directly, with no crash boundary (cleanup-plan P3-3 is pending) |

---

## 2. Overall layering

```
┌──────────────────────────────────────────────────────────┐
│                    App / Platform                         │
│  run_app(), winit integration, window lifecycle, event loop │
├──────────────────────────────────────────────────────────┤
│                    UI Components                          │
│  Button, Text, TextField, Slider, Checkbox, Switch, ...   │
│  pure composable functions, no layout logic                 │
├──────────────────────────────────────────────────────────┤
│                    Modifier System                        │
│  size, padding, background, border, clip, clickable, ...  │
│  immutable chaining, decouples look / behavior / layout      │
├──────────────────────────────────────────────────────────┤
│                    Layout System                          │
│  Column, Row, Box, LazyColumn, custom MeasurePolicy        │
│  standard three phases: Constraints → Measure → Place → Draw │
├──────────────────────────────────────────────────────────┤
│                 Composition Engine                        │
│  SlotTable / Composer / Recomposer / ComposeCtx            │
│  incremental updates, lifecycle, state dependency tracking, recompose scheduling │
├──────────────────────────────────────────────────────────┤
│                   Snapshot State                          │
│  State<T> — observable container; reads track deps, writes trigger recompose │
│  derived() — derived state                                 │
│  remember() — persists state across compositions            │
├──────────────────────────────────────────────────────────┤
│              Render / Platform                            │
│  skiwin (Skia + Vulkan/GL/CPU rendering backends)          │
│  material_color_utilities (Material Design color utilities) │
└──────────────────────────────────────────────────────────┘
```

### Responsibilities of each layer

| Layer | Core files | Responsibilities |
|----|---------|------|
| State | `core/state.rs` | reactive value container, dependency tracking, change notification |
| Composition | `core/composer.rs` | composition tree management, SlotTable, recomposition scheduling |
| Modifier | `modifier/mod.rs` | chained modifier abstraction, in three kinds: Layout/Draw/Input |
| Layout | `layout/*.rs` | Constraints, the MeasurePolicy trait, Column/Row/Box/LazyColumn |
| Components | `ui/*.rs` | the concrete composable functions (Button, Text, etc.) |
| Render | `render/*.rs` | the Skia drawing bridge, dirty-region tracking |
| Input | `input/*.rs` | event enums, hit testing, gesture recognition, focus management |
| Animation | `animation/*.rs` | `animateFloatAsState`, `AnimatedVisibility`, transitions |
| Theme | `theme/*.rs` | Material Theme, Colors, Typography, Shapes |
| App | `app/*.rs` | the `run_app()` entry point, the winit window wrapper |

---

## 3. Core system design

### 3.1 The State reactive system

**Analogy**: Compose's `MutableState<T>` + `derivedStateOf`

```
user code                        framework internals
─────────                    ────────
ctx.remember(|| 0)     →    SlotTable stores State<T>
state.get()             →    thread-local dependency tracking
state.set(1)            →    notify Composer to mark dirty
                          →  batch recomposition next frame
```

**Key decisions**:
- Use `thread_local!` instead of explicit parameters to track dependencies — so `State::get()` works automatically inside composable functions
- Use `PartialEq` dedup — `set()` skips notification when the value did not change
- `Clone` is cheap (an Arc clone), safe to pass between closures
- No more Source/Derived type-parameter distinction; unified as `State<T>`
- No tokio dependency (async features are an optional feature)

**API**:

```rust
// create
let count = ctx.remember(|| 0i32);         // state inside composition
let name = State::new(String::new());       // external state, passable into composables

// read/write
let v = count.get();                        // read; auto-tracks dependencies
count.set(10);                              // write; PartialEq dedup
count.update(|v| *v += 1);                  // in-place update; always notifies

// derive
let doubled = count.derive(|v| v * 2);      // auto-tracks count changes
```

### 3.2 The Composition engine

**Analogy**: Compose's Composer + SlotTable

**Core data structure**: SlotTable (the slot table)

```
composition process:
  Composer.compose(|ctx| {
      ctx.start_node(key=1)          // writes SlotTable[0] → Group(key=1)
          ctx.remember(|| "hello")   //    stores state in SlotTable[0]
          ctx.start_node(key=2)      //    writes SlotTable[1] → Group(key=2)
              ctx.remember(|| 42)    //        stores state in SlotTable[1]
          ctx.end_node()             //    current++
      ctx.end_node()                 // current++
  })
```

**The recomposition algorithm** (simplified):

1. `State.set()` → notifies `Composer.request_recomposition()`
2. The Recomposer collects in batches → executes on the next frame
3. `Composer.recompose()` → re-walks from the root
4. SlotTable.reset() → the pointer resets to zero
5. The composable functions re-execute, reusing the Slots whose keys match
6. Extra Slots are cleaned up by truncate()
7. Only changed LayoutNodes run `measure()` + `place()` + `draw()`

**To optimize**: the current prototype uses `Vec<Slot>` + an index pointer. It will later move to a **Gap Buffer** for O(1) insert/delete.

### 3.3 The Modifier system

**Analogy**: Compose's `Modifier` chain

**Core abstraction**:

```rust
pub trait ModifierNode {
    /// Applies size constraints (LayoutModifier)
    fn measure(&self, constraints: Constraints, next: &dyn MeasureFn) -> Size;
    
    /// Adjusts child positions (LayoutModifier)
    fn place(&self, position: Point, next: &dyn PlaceFn);
    
    /// Inserts logic around drawing (DrawModifier)
    fn draw(&self, canvas: &Canvas, bounds: Rect, next: &dyn DrawFn);

    /// Handles input events (PointerInputModifier)
    fn on_pointer_event(&self, event: &PointerEvent) -> bool;
}
```

**Chain semantics** (left to right = outside to inside):

```rust
Modifier::size(100, 100)     // ① outermost: constrain the box to 100×100
    .padding(10)              // ② inward: 10px padding
    .background(Color::RED, RoundedCornerShape(8))  // ③ innermost: red background, rounded corners
    .clickable(on_click)      // ④ click area = ②'s inner bounds
// content is drawn on top of ③
```

**The three kinds of Modifier**:

| Kind | Examples | Stage affected |
|------|------|---------|
| LayoutModifier | size, padding, margin, fillMaxWidth | Measure + Place |
| DrawModifier | background, border, clip, shadow | Draw |
| PointerInputModifier | clickable, focusable, scrollable | Input |

### 3.4 The Layout system

**The stages**: Constraints → Measure → Place → Draw

```
1. Constraints: the parent tells the child its available space (min/max width/height)
2. Measure:    the child computes its required size from the Constraints
3. Place:      the parent assigns each child a position (x, y)
4. Draw:       drawn in order
```

**Core types**:

```rust
#[derive(Copy, Clone)]
pub struct Constraints {
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    pub max_height: f32,
}

pub trait MeasurePolicy {
    fn measure(&self, children: &[LayoutNode], constraints: Constraints) 
        -> (Size, Vec<Placement>);  // returns own size + each child's position
}
```

**Layout primitives**:

| Primitive | Compose counterpart | Function |
|------|-------------|------|
| Column | Column | lays out children vertically |
| Row | Row | lays out children horizontally |
| Box | Box | stacks children (Z axis) |
| LazyColumn | LazyColumn | virtual scrolling list (renders only visible items) |
| Custom | Layout composable | implements the MeasurePolicy trait |

### 3.5 The event / input system

**Layered event handling**:

```
winit WindowEvent
    │
    ▼
Event Adapter  ──→  internal UiEvent enum
    │
    ▼
Hit Test  ──→  determine the event target (bounds hit-testing on LayoutNode)
    │
    ▼
Event Dispatch  ──→  bubbling / capture propagation
    │
    ▼
Gesture Detector  ──→  gesture recognition (tap / double-tap / long-press / scroll / drag)
    │
    ▼
Focus Manager  ──→  Tab-key focus chain
```

**The unified event enum** (replacing v1's 22 fields):

```rust
pub enum UiEvent {
    Pointer(PointerEvent),     // merges click_input + pointer_button + pointer_moved + cursor_move
    Key(KeyEvent),             // keyboard_input
    Focus(FocusEvent),         // focus_changed
    Scroll(ScrollEvent),       // mouse_wheel
    Ime(ImeEvent),             // ime_input
}
```

### 3.6 The user API (final shape)

```rust
use winia::prelude::*;

fn counter(ctx: &mut ComposeCtx) {
    let count = ctx.remember(|| 0i32);

    Column::new()
        .modifier(Modifier::fill_max_size().padding(16.0))
        .arrangement(Arrangement::Center)
        .alignment(Alignment::CenterHorizontally)
        .build(ctx, |ctx| {
            // title
            Text::new(format!("Count: {}", count.get()))
                .style(TextStyle::headline_large())
                .build(ctx);

            Spacer::vertical(16.0).build(ctx);

            // button
            Button::new()
                .on_click({ let count = count.clone(); move || count.update(|v| *v += 1) })
                .build(ctx, |ctx| {
                    Text::new("Increment").build(ctx);
                });

            // conditional rendering
            if count.get() > 0 {
                Spacer::vertical(8.0).build(ctx);
                OutlinedButton::new()
                    .on_click(move || count.set(0))
                    .build(ctx, |ctx| {
                        Text::new("Reset").build(ctx);
                    });
            }
        });
}

fn main() {
    run_app(counter)
        .title("Counter")
        .size(400, 300);
}
```

### 3.7 Comparison with Jetpack Compose

| Compose | Winia v2 | Difference |
|---------|---------|------|
| `MutableState<T>` | `State<T>` | the concept matches; the implementation uses RwLock instead of snapshots |
| `remember { }` | `ctx.remember(|| ...)` | takes a ctx argument (Rust has no implicit receiver) |
| `derivedStateOf { }` | `state.derive(|| ...)` | synchronous semantics |
| `Modifier.xxx()` | `Modifier::xxx()` → `.modifier(m)` | chained API |
| `Column { }` | `Column::new().build(ctx, \|ctx\| { })` | needs the `.build()` terminator |
| `LaunchedEffect` | `ctx.launch_effect(key, ...)` | based on async/await |
| `@Composable` functions | plain Rust functions taking `&mut ComposeCtx` | no special marker |
| The Snapshot system | a simplified version (single-threaded, no MVCC) | no concurrent snapshot isolation needed |

### 3.8 ScrollState — scroll control

**Analogy**: Compose's `ScrollState`

`ScrollState` is the state handle for scrollable containers in Winia. It stores the current scroll offset and provides programmatic scrolling.

```rust
/// Creates a ScrollState (must be kept with remember inside a composable)
let scroll_state = ctx.remember(|| ScrollState::new()).get();

/// Applies to a scrollable container
Column::new()
    .modifier(Modifier::new()
        .size(200.0, 150.0)
        .vertical_scroll(scroll_state))  // ← binds the ScrollState
    .build(ctx, |ctx| {
        for i in 0..30 {
            Text::new(format!("Line {}", i)).build(ctx);
        }
    });
```

**Core fields**:
| Field | Type | Description |
|------|------|------|
| `offset` | `State<f32>` | the current scroll offset (pixels), readable and writable |
| `is_scroll_in_progress` | `State<bool>` | whether scrolling is in progress |

**Methods**:
- `ScrollState::new()` — creates a scroll state with offset 0
- `scroll_to(value, max_offset)` — jumps to the given position immediately (automatically clamped to `[0, max_offset]`)

**Notes**:
- `ScrollState` is not a `State`; it is a container that internally holds a `State<f32>`. Use `ctx.remember().get()` to get the clone (a cheap Arc clone).
- The scroll offset is updated automatically by `MouseWheel` events; no manual management needed.
- Rendering automatically applies `canvas.translate(0, -offset)` to translate the viewport.
- Hit testing (`hit_test`) automatically adds the scroll offset so click coordinates map correctly.

### 3.9 remember and remember_at_key — state persistence

**Analogy**: Compose's `remember { mutableStateOf(...) }`

`remember` is the core primitive for persisting state across compositions in Winia. Each `compose()` call matches keys in the slot system and returns the same instance from last time.

```rust
// basic usage
let count = ctx.remember(|| 0i32);

// state management
let show_window = ctx.remember(|| false);
let scroll_state = ctx.remember(|| ScrollState::new()).get();
let focus_req = ctx.remember(|| FocusRequester::new()).get();
```

**Internal mechanism**:
1. `remember` assigns an incrementing `remember_counter` as the slot key for each call
2. Look the key up in the SlotTable → if it exists, return the existing `State<T>`
3. If not, run `init` to create a new `State<T>` and store it in the slot
4. The slot persists across composes until the corresponding composable is removed

**The cross-branch persistence trap**:

`remember`'s key is decided by `remember_counter`. If the same composable calls `remember` a different number of times in different branches (such as `if`/`else`), the keys shift in later composes and state is lost.

```rust
// ❌ broken code: the show_alt branch changes remember_counter
let show_window = ctx.remember(|| false);
if show_alt.get() {
    ctx.remember(|| "alt");  // ← consumes one key
} else {
// the else branch has no remember, so one key fewer is used
    Button::new()...build(ctx, |ctx| { ... });  // Button contains a remember internally
}
// here the key of ctx.remember(|| 0u64) depends on show_alt →
// result: every time show_alt changes, this remember gets a different key,
// so the old State cannot be found and its value resets to 0!
```

**The solution: `remember_at_key`**

```rust
// ✅ fixed-key storage, unaffected by branches
let created_id = ctx.remember_at_key(u64::MAX, || 0u64);
```

`remember_at_key(key, init)` stores the state under the given fixed key instead of the auto-incrementing `remember_counter`. It suits key values that need stable persistence across branches, such as window handles and component IDs.

**When to use which**:
| Scenario | Use |
|------|------|
| Ordinary state (counters, toggles) | `ctx.remember(|| ...)` |
| Stable persistence across branches | `ctx.remember_at_key(fixed_key, || ...)` |
| Referencing an external State | pass `State::new(...)` directly |


---

## 4. Module directory structure

```
winia/
├── Cargo.toml
├── src/
│   ├── lib.rs                    # public re-exports
│   │
│   ├── core/                     # runtime core
│   │   ├── mod.rs
│   │   ├── state.rs              # State<T>, derive(), dependency tracking
│   │   └── composer.rs           # ComposeCtx, Composer, SlotTable
│   │
│   ├── modifier/                 # modifier system
│   │   ├── mod.rs                # Modifier chain, ModifierNode trait
│   │   ├── layout_modifier.rs    # size, padding, margin, fillMax...
│   │   ├── draw_modifier.rs      # background, border, clip, shadow
│   │   └── input_modifier.rs     # clickable, focusable, scrollable
│   │
│   ├── layout/                   # layout system
│   │   ├── mod.rs
│   │   ├── constraints.rs        # Constraints
│   │   ├── node.rs               # LayoutNode
│   │   ├── policy.rs             # MeasurePolicy trait
│   │   ├── column.rs             # Column
│   │   ├── row.rs                # Row
│   │   ├── box.rs                # Box
│   │   └── lazy_column.rs        # LazyColumn (virtual scrolling)
│   │
│   ├── ui/                       # UI components (composable functions)
│   │   ├── mod.rs
│   │   ├── text.rs               # Text
│   │   ├── button.rs             # Button, OutlinedButton, TextButton
│   │   ├── text_field.rs         # TextField
│   │   ├── checkbox.rs           # Checkbox (new in v2)
│   │   ├── switch.rs             # Switch (new in v2)
│   │   ├── slider.rs             # Slider
│   │   ├── icon.rs               # Icon
│   │   ├── image.rs              # Image
│   │   ├── divider.rs            # Divider
│   │   ├── progress.rs           # LinearProgress, CircularProgress
│   │   └── scaffold.rs           # Scaffold (new in v2)
│   │
│   ├── input/                    # input system
│   │   ├── mod.rs
│   │   ├── event.rs              # UiEvent enum
│   │   ├── hit_test.rs           # hit testing
│   │   ├── gesture.rs            # GestureDetector trait
│   │   └── focus.rs              # FocusManager
│   │
│   ├── render/                   # rendering
│   │   ├── mod.rs
│   │   ├── skia.rs               # Skia drawing pipeline
│   │   └── damage.rs             # dirty-region tracking
│   │
│   ├── theme/                    # theming
│   │   ├── mod.rs
│   │   ├── colors.rs             # based on material_color_utilities
│   │   ├── typography.rs         # TypeScale
│   │   └── shapes.rs             # Shape definitions
│   │
│   ├── animation/                # animation
│   │   ├── mod.rs
│   │   ├── core.rs               # animateFloatAsState, Animation<T>
│   │   └── transition.rs         # AnimatedVisibility, enter/exit transitions
│   │
│   └── app/                      # app shell
│       ├── mod.rs
│       ├── window.rs             # winit Window wrapper
│       └── runtime.rs            # run_app() entry point
```

---

### 3.8 Incremental recomposition (v2 latest)

**Analogy**: Compose's Positional Memoization

```
State:count.set(1) → notify_state_changed
  → Composer.compose() consumes PENDING_STATES
  → looks up slot_deps[state_id] → marks SlotTable.dirty_keys
  → during recomposition start_slot checks dirty → clean skips composable execution
```

**Three layers of dirty tracking**:

| Layer | Location | Description |
|----|------|------|
| Global dirty flag | `State::notify → set_global_dirty` | an AtomicBool, a fast check |
| State→Slot dependencies | `get() → registrar → record_dep` | knows which slot read which state |
| Slot skipping | `SlotTable::start_slot` checks `dirty_keys` | the clean branch does not execute |

### 3.9 The focus system (v2 latest)

- **FocusRequester** — `ctx.remember(|| FocusRequester::new()).get()`; `request_focus()` requests focus
- **Modifier.focus_requester(&fr)** — consumes no ownership (`From<&FocusRequester>`)
- **Tab traversal** — `focus_next()` depth-first + the `focus_next` event
- **Focus persistence** — `AppState.focused_id: Option<u64>` persists across composes; after compose, `focus_by_id` restores it

### 3.10 The animation system (v2 latest)

- `animate_as_state(initial, target, duration, easing)` → `State<f32>`, automatically interpolated every frame
- `animate_to(state, target, duration, easing, on_finish)` — changes the target + a completion callback
- 5 easings + a global animation list + `tick()` advancing each frame + automatic request_redraw

### 3.11 DevTools (v2 latest, optional feature)

- The `debug-server` feature flag, off by default
- A local HTTP server at `http://localhost:9999`
- `/screenshot` BMP screenshot on demand, `/tree` component-tree JSON, `/click?x&y` simulated click
- `/shutdown` graceful exit, `/event?type=...` generic event
- EventLoopProxy wakeup + ControlFlow::Poll response

---

## 5. Development roadmap

> Status: **historical — this is the v1 plan, kept for its reasoning, NOT a backlog.** Every phase below
> has shipped: `Text`/`Button`/`Column`/`Row`/`Box`, the modifier chain, `LazyColumn`, the animation
> system, the theme, the examples, the benchmark. The unchecked boxes are the plan as it was written —
> most predate the code that closed them. Do not read an empty box here as outstanding work: the live
> backlog is `docs/state-architecture-progress.md`, plus the per-area gap docs
> (`docs/semantics-gap.md`, `docs/animation-review.md`, `docs/shared-element-gaps.md`).
>
> Companions: `docs/architecture-audit.md` (current structural review) and `docs/benchmarks.md`
> (measured state of the frame).

### Phase 1 — State + ComposeCtx core ✅ in progress

- [x] `State<T>` reactive container (read tracking, write notification, PartialEq dedup)
- [x] the `ComposeCtx` + `Composer` skeleton (SlotTable, key management)
- [ ] `ctx.remember()` feature complete
- [ ] unit tests: State read/write notification, remember persisting across recompositions

### Phase 2 — the Modifier chain

- [ ] the `Modifier` chained structure
- [ ] `LayoutModifier`: size, padding, margin, fillMaxWidth/Height
- [ ] `DrawModifier`: background, border, clip
- [ ] `PointerInputModifier`: clickable

### Phase 3 — Layout

- [ ] the `Constraints` constraint model
- [ ] `LayoutNode` + `MeasurePolicy`
- [ ] `Column` / `Row` / `Box`
- [ ] the complete Measure → Place → Draw pipeline

### Phase 4 — base components

- [ ] `Text`
- [ ] `Button`
- [ ] `Column` / `Row` / `Box` integration
- [ ] the first runnable example (Counter)

### Phase 5 — input events

- [ ] the unified `UiEvent` enum
- [ ] hit testing
- [ ] event dispatch (bubbling/capture)
- [ ] gesture detectors

### Phase 6 — more components + theme

- [ ] `TextField`, `Slider`, `Checkbox`, `Switch`
- [ ] `Scaffold`, `LazyColumn`
- [ ] full Material Theme integration
- [ ] the animation system

### Phase 7 — cleanup and stabilization

- [ ] delete the v1 legacy code
- [ ] documentation polish
- [ ] example projects
- [ ] performance benchmarks

---

## 6. Key design decision log

| Decision | Choice | Rationale |
|------|------|------|
| No macro DSL | ✅ | proc-macros expand poorly in IDEA; plain Rust Builders are readable enough |
| The Builder pattern as the mainstay | ✅ | perfect IDE completion, clear compile errors, zero learning cost |
| thread_local dependency tracking | ✅ | avoids adding extra parameters to composable function signatures |
| RwLock over Mutex | ✅ | States are read-heavy, where RwLock performs better |
| No Snapshot/MVCC needed | ✅ | a single-threaded UI needs no concurrent snapshot isolation, simplifying the implementation |
| SlotTable starts on a Vec | ✅ | get the logic working first, upgrade to a Gap Buffer later |
| No tokio dependency (default) | ✅ | keeps the binary small; async is an optional feature |

---

## 7. Workspace structure

```
D:\Projects\winia\          # workspace root
├── Cargo.toml              # [workspace] configuration
├── docs/                   # this documentation directory
├── winia/                  # UI framework core library
├── skiwin/                 # Skia rendering backend (copied from v1)
├── proc-macro/             # proc macros (copied from v1)
└── material_color_utilities/  # Material Design color utilities (copied from v1)
```

### Dependency graph

```
winia ──→ proc-macro (path)
     ├──→ skiwin (path, features: vulkan/gl)
     └──→ skia-safe, parking_lot, log, thiserror

skiwin ──→ skia-safe, winit, softbuffer, ash/vulkano/glutin (optional)
```
