# Winia v2 Developer Guide

> ⚠ Some content is outdated (project structure / dependency versions / debug channels are subject to the current code).
> A hands-on document to get newcomers up to speed quickly. Assumes the reader already knows Rust; does not assume GUI framework experience.
>
> Applicable version: 0.1.0 · Last updated: 2026-07-21

---

## 1. Project Structure in One Minute

```
D:\Projects\winia\
├── winia/            ← the UI framework core library
│   ├── src/
│   │   ├── lib.rs        # public re-exports
│   │   ├── app.rs        # entry point + event loop
│   │   ├── core/
│   │   │   ├── composer.rs  # Composer + SlotTable + ComposeCtx
│   │   │   └── state.rs     # State<T> reactive values
│   │   ├── modifier.rs   # Modifier chain + FocusRequester + ScrollState
│   │   ├── layout.rs + layout/*.rs  # layout engine + 3 layout strategies
│   │   ├── ui.rs + ui/    # Window / Button / Text / Column / Row / Stack
│   │   ├── render.rs + render/  # Skia Graphite pipeline + wgpu window backend
│   │   ├── animation.rs  # animation system
│   │   ├── input.rs + input/focus.rs  # focus management
│   │   └── debug.rs      # DevTools HTTP server (optional feature)
│   └── examples/counter.rs  # the main example
│
└── docs/             ← documentation
```

**Core dependencies**:
- `winit 0.31` — window creation and event loop.
- `skia-safe 0.158` with `wgpu` — Skia Graphite rendering into wgpu textures.
- `wgpu 30` — re-exported by `skia_safe::wgpu`; no separate dependency is declared.

---

## 2. Core Concepts

### 2.1 What is a Composable?

A Composable is just **an ordinary Rust function that takes `&mut ComposeCtx`**, with no special marker:

```rust
fn counter_ui(ctx: &mut ComposeCtx) {
    let count = ctx.remember(|| 0i32);
    Text::new(format!("Count: {}", count.get())).build(ctx);
}
```

- Composables **re-execute** on every state change (recomposition)
- State is **persisted** across recompositions via `ctx.remember()`
- Components are finalized with a Builder + `.build(ctx)`

### 2.2 Three-Stage Rendering Pipeline

Each frame executes in order:

```
compose()  →  layout()  →  render()
   ↑              │            │
   └── State.set() marks dirty  │
                                ▼
                          Skia Canvas
```

1. **Compose** — run the user composable functions, building the SlotTable + LayoutNode tree
2. **Layout** — recursively measure/position LayoutNodes (`measure_node`)
3. **Render** — walk the LayoutNode tree and draw with the Skia Canvas

### 2.3 State — Reactive State

```rust
// create (must be persisted via ctx.remember)
let count = ctx.remember(|| 0i32);

// read — auto-tracks dependencies
let v = count.get();

// write — marks dirty, recomposes next frame
count.set(42);
count.update(|v| *v += 1);
```

**Key mechanisms**:
- `State::get()` uses a thread-local to record "who read this value"
- `State::set()` sets the global dirty flag + records the changed state id
- `Composer::compose()` consumes the dirty set → marks the corresponding slots → during recomposition only dirty slots re-execute

---

## 3. Rendering Pipeline in Detail

### 3.1 The Complete Frame Flow

Starting from the winit event:

```
winit: RedrawRequested
  │
  │  app.rs L181
  ▼
pw.composer.compose(|ctx| (pw.content)(ctx))
  │  composer.rs L331
  │  1. slot_table.reset() + clear layout_nodes
  │  2. consume PENDING_STATES → mark dirty slots
  │  3. execute content(ctx) — the user composable runs
  │  4. slot_table.truncate() — cleans up unvisited slots
  ▼
pw.composer.layout(Constraints::new(0, w, 0, h))
  │  composer.rs L381
  │  measure_node(root, constraints)
  │  → walk the modifier → recurse children → set measured_size + position
  ▼
sw.draw(|surface| {
    canvas.clear(WHITE);
    canvas.scale(sf, sf);          // HiDPI scaling
    render::render(root, canvas);   // single-pass rendering
})
  │  render.rs L34
  │  BackdropBlur snapshots→blurs→draws back just before the node content (draw_backdrop_blur)
  │  the rest: background → border → text → focus ring → children
  ▼
check DevTools events / animation tick / pending close
```

### 3.2 How Layout Works

Core function: `measure_node` (`layout/column.rs L178`)

```
input: LayoutNode + Constraints
                  │
  walk modifier.elements() handling:
  ┌── Size:      constraints.tighten_width/height(value)
  │── Padding:   constraints.offset(-pad*2) + record pad_x/pad_y
  │── FillMax:   constraints.min_width = constraints.max_width
  └── Scroll:    give the child infinite constraints
                  │
  ↓ has measure_policy? ──→ policy.measure(children, inner)
        │                      ↓
        │               policy.place(children, placements)
        │                      ↓
        │               add the padding offset
        │                      ↓
        └──→ set node.measured_size
```

**Column layout strategy**:
1. Child constraints: `max_width = inner_max`, `max_height = remaining`
2. First pass measures each child
3. Compute the total main-axis height → spacing
4. Second pass sets placement (x, y)

### 3.3 How Render Draws

```
render(root, canvas)
  │
  └─ render_pass1: recursively walk the LayoutNode tree
       │
       ├── take the scroll offset → canvas.translate(0, -dy)
       ├── handle Background → draw_background()
       ├── handle Border → draw_border()
       ├── record TextContent → draw the text
       ├── record Blur → saveLayer + blur paint
       ├── record BackdropBlur → handled just before node content (draw_backdrop_blur)
       ├── draw the focus ring → draw_focus() blue outline
       ├── scroll clip → canvas.clipRect
       └── recurse into children
            │
  └─ draw_backdrop_blur: node-level immediate snapshot → blur → draw back
       │
       ├── node corners through the canvas matrix → on-screen physical AABB + 3σ expansion (clamped to the surface)
       ├── surface.image_snapshot_with_bounds(IRect)
       ├── CropRect bounds the filter output = the snapshot size
       ├── clip to the node rect (only the node interior shows)
       └── inverse matrix + scale(1/scale) + draw_image — draws back 1:1 on the pixel grid
```

---

## 4. Event Handling

### 4.1 Event Flow

```
winit WindowEvent
    │
    ├── PointerButton ──→ hit_test → find the Clickable → on_click()
    │                          │
    │                          └── count.update() → set_global_dirty()
    │                              request_redraw() → ControlFlow::Poll
    │                              sync focused_id
    │
    ├── KeyboardInput(Tab) ──→ focus_next() → request_redraw() + Poll
    │
    ├── MouseWheel ──→ apply_scroll_delta() → request_redraw()
    │
    ├── RedrawRequested ──→ compose → layout → render → DevTools
    │
    ├── CloseRequested ──→ on_close() → remove → exit if last
    │
    ├── ScaleFactorChanged ──→ pw.scale_factor = new
    │
    └── SurfaceResized ──→ pw.width/height = new
```

### 4.2 DevTools Events (debug-server feature)

DevTools events are injected through an HTTP interface:

```
HTTP /click?x=100&y=50
  │
  └→ simulate_native_click() → QUEUED_EVENTS.push
     → wake() → proxy_wake_up → request_redraw()
     → RedrawRequested → take_queued_events()
     → hit_test(root, x/sf, y/sf) → find the Clickable → on_click()
```

### 4.3 The hit_test Algorithm

```rust
fn hit_test_recursive(node, x, y, parent_x, parent_y, path) {
    let nx = parent_x + node.position.x;
    let ny = parent_y + node.position.y;
    // reject points outside the bounds
    if x < nx || x > nx + nw || y < ny || y > ny + nh { return false; }

    path.push(node);

    // compute the scroll offset
    let (scroll_dx, scroll_dy) = scroll_offset_for_node(node);

    // depth-first: check the children
    for child in &node.children {
        if hit_test_recursive(child, x, y, nx - scroll_dx, ny - scroll_dy, path) {
            return true;  // ← return on the first match!
        }
    }
    true
}
```

**Key pitfall**: hit_test returns `true` as soon as it finds the first matching child and never checks later siblings. So a click on the **edge** of a button may hit the previous sibling. Real mouse clicks (button centers) do not run into this.

---

## 5. State Updates and Recomposition

### 5.1 The Complete Update Chain

```
User clicks button
    │
    ▼
on_click() runs
    │  ├── count.set(10) → notify()
    │  │     ├── notify_state_changed(state_id)
    │  │     ├── set_global_dirty()
    │  │     └── walk the subscribers, invoking the callback
    │  │
    │  └── btn2.request_focus() → directly modifies LayoutNode.focused
    │
    ▼
request_redraw() → switch to ControlFlow::Poll
    │
    ▼
RedrawRequested fires
    │
    ▼
Composer::compose()
    ├── consume_global_dirty() → take_pending_states()
    ├── via state_id → slot_deps → mark_dirty(key)
    ├── run the user composable
    │   ├── dirty slot → re-run the composable
    │   └── clean slot → skip
    └── record the new dependencies into slot_deps
    │
    ▼
focus_by_id(root, pw.focused_id) restores focus
    │
    ▼
layout() + render()
```

### 5.2 Incremental Recomposition

```
State::get()
    │
    ├── register_dependency(state_id)
    │       →
    │   thread_local ACTIVE_SLOT_KEY → records (state_id, slot_key)
    │       →
    │   RECORDED_DEPS.push((state_id, slot_key))
    │
State::set(value)
    │
    ├── notify()
    │   ├── notify_state_changed(state_id) → PENDING_STATES.push
    │   └── set_global_dirty()
    │
Composer::compose()
    ├── take_global_dirty() → any changes?
    ├── take_pending_states() → iterate state_id
    ├── slot_deps.get(state_id) → get the slot_key list
    ├── mark_dirty(slot_key) → mark the dirty slot
    ├── run the user composable:
    │     start_node(key):
    │       slot.dirty? → re-run
    │     clean → skip
    └── take_recorded_deps() → update slot_deps
```

### 5.3 Stable Keys — the Lifeline of remember and Node Reuse

**How keys are generated** (`composer.rs` `next_group_key` / `next_remember_key`):

- **base = statement id**: the `#[composable]` macro injects statement numbers based on source structure at compile time (`STMT_STACK`) — keys at the same call site do not drift when structure changes (mirroring the Compose compiler's call-site keys).
- **counter**: the Nth call with the same base (for-loop iterations / multiple calls in one statement) is disambiguated by an intra-frame counter — **reset every frame**, so keys stay constant across frames for the same structure.
- **Group keys and remember keys use independent counters** (`path_counters` vs `remember_path_counters`).

**⚠ Fatal pitfall for non-macro components**: components such as `TextField::build` are **not** `#[composable]` functions; the base of their internal `ctx.next_key()` / `ctx.remember()` calls comes from the **call site** (the statement id of the outer macro function) — all internal calls share one base and are distinguished only by the **counter**. **Toggling a conditional branch (if) shifts the counter stream**:

```rust
// ❌ when show_placeholder changes, all later key indexes shift
if show_placeholder {
    ctx.remember(|| State::new(0.0));   // consumes an index
    ctx.start_restartable_group(ctx.next_key(), ...);  // consumes an index
}
ctx.start_restartable_group(ctx.next_key(), ...);  // ← the key differs when show_placeholder toggles!
```

Consequences of key drift: remember state misalignment (you get a different State) and node-reuse mixups (a node from the wrong slot is reused — **the collapsed measure cache returns the old size and the render becomes invisible**).

**✅ Fix: explicit `ctx.key(id, f)`** — inside the closure, the base of all keys is pinned to the hash of id:

```rust
ctx.key(TextFieldSlotRole::Placeholder, |ctx| {
    let alpha = ctx.remember(|| State::new(0.0)).get();  // key is stable
    ctx.start_restartable_group(ctx.next_key(), ...);    // key is stable
});
```

**Hard-won lesson** (text-field-v2): toggling the placeholder's `show_placeholder` condition shifted the counter stream → slot group keys drifted → the placeholder group reused the empty-input node's `[0,0]` measure cache → after quick focus switches the placeholder rendered invisibly. Fix: wrap **every slot** inside TextField (label/placeholder/prefix/suffix/leading/trailing/input) with `ctx.key(role, ...)`.

**Rules**:
1. Inside non-macro components, always wrap `next_key`/`remember` calls that may vary with conditionals in `ctx.key(id, ...)`
2. When a State remembered inside a branch must survive across branches, the remember call site must be position-stable (not wrapped in an if) or carry an explicit key
3. Plain sequential calls inside macro functions (`#[composable]`) need no explicit key (statement ids are already stable)

---

## 6. Window Management

### 6.1 Declarative Windows

```rust
let show_window = ctx.remember(|| false);

// the window's lifetime is controlled by the if condition
if show_window.get() {
    Window::new()
        .size(250.0, 180.0)
        .title("Sub Window")
        .on_close({ let s = show_window.clone(); move || { s.set(false); } })
        .build(ctx, |ctx| {
            Text::new("Hello from sub window").build(ctx);
        });
}
```

### 6.2 The Window Close Mechanism

```
if show_window.get() becomes false
    │
    ▼
Window::build does not run → its slot is truncated
    │
    ▼
the on_remove callback fires → PENDING_REMOVE_ID = window_id
    │
    ▼
after compose → has_pending_close() returns true
    │
    ▼
APP_PROXY.wake_up() → proxy_wake_up
    │
    ▼
process_detached() → finds the matching window → runs on_close → removes it
```

### 6.3 Multiple Windows

- The main window is created by `run_app` in `can_create_surfaces`
- Child windows are created via `Window::build` → `open_window_with_close` → `GLOBAL_PENDING` → `process_pending_windows`
- `parent_window_id` identifies the main window (used for DevTools event routing and close behavior)
- `PerWindow.created_id` associates the declarative Window id with the OS WindowId

---

## 7. Focus System

### 7.1 How It Works

```
Tab key → focus_next(root) → finds the next Focusable node
  → sets LayoutNode.focused = true
  → updates pw.focused_id (persisted across composes)
  → request_redraw()
  → render() sees focused == true → draw_focus() draws the blue outline

mouse click → hit_test → matches the Clickable → on_click()
  → if there is a FocusRequester.request_focus() → modifies LayoutNode.focused
  → syncs pw.focused_id = get_focus_id(root)
  → request_redraw() + ControlFlow::Poll
```

### 7.2 FocusRequester

```rust
let btn1 = ctx.remember(|| FocusRequester::new()).get();
let btn2 = ctx.remember(|| FocusRequester::new()).get();

Button::new()
    .modifier(Modifier::new().focusable().focus_requester(&btn1))
    .on_click({ let b = btn2.clone(); move || { b.request_focus(); } })
    .build(ctx, |ctx| { Text::new("Button 1").build(ctx); });
```

- `FocusRequester` is Clone-able (internally Arc<AtomicU64>)
- `&FocusRequester` implements `Into<FocusRequester>`, so `focus_requester(&btn)` does not consume ownership
- `request_focus()` uses the thread-local `SLOT_FOCUS` to find the current composable's slot → sets focus on the LayoutNode

---

## 8. How to Add a New Component

Take adding a `Divider` component as an example:

### 8.1 Define the Component

```rust
// ui/divider.rs
pub struct Divider {
    thickness: f32,
    color: Color,
}

impl Divider {
    pub fn new() -> Self { ... }
    pub fn thickness(mut self, v: f32) -> Self { self.thickness = v; self }
    pub fn color(mut self, c: Color) -> Self { self.color = c; self }

    pub fn build(self, ctx: &mut ComposeCtx) {
        let key = ctx.next_key();
        let modifier = Modifier::new()
            .fill_max_width()
            .height(self.thickness)
            .background(self.color, Shape::Rectangle)
            .clickable(|| {});  // is an empty clickable needed? not required
        ctx.start_leaf(key, modifier);
        ctx.end_node();
    }
}
```

### 8.2 Register It in the Module

```rust
// ui.rs or lib.rs
pub mod divider;
pub use divider::Divider;
```

### 8.3 Usage

```rust
Divider::new().thickness(2.0).color(Color::GRAY).build(ctx);
```

### 8.4 Testing

```rust
#[test]
fn a_divider_takes_its_thickness_and_colour() {
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        Divider::new().thickness(2.0).color(Color::GRAY).build(ctx);
    });
    let root = composer.layout_root().unwrap();
    // assert the root's modifier carries the size and the background
    assert!(...);
}
```

**The animation lock is mandatory, and the library suite runs serially.** A test that pushes an animation
(reaches `push_animatable`, `update_animations` or `clear_all_animations`) must hold
`crate::animation::tests::TEST_SERIAL` and clear the registry — see `docs/shared-element-usage.md:357` and
`docs/navigation-drawer.md:182` for the pattern. The lock only works if EVERY such test takes it: measured
2026-10-11, roughly 70 animation-driving tests in the crate do not (73 by one scan, 76 by another), so a parallel `cargo test -p winia --lib` lets one
of them clear an animation another test is driving — the failure moves from test to test between runs (the
locked ones are the victims, not the cause). Run the library suite with `--test-threads=1`, as every
verification run in this repo does.

---

## 9. Debugging Tips

### 9.1 Enable DevTools

```bash
cargo run -p winia --example counter --features debug-server
```

Open `http://localhost:9999/tree` to inspect the component tree.

### 9.2 Simulate a Click

```bash
# physical coordinates (divided by scale_factor)
curl "http://localhost:9999/click?x=150&y=350"
```

### 9.3 Inspect stderr

The framework emits `eprintln!` output on critical paths (removed in release builds). You can temporarily add:

```rust
eprintln!("[tag] value={}", value);
```

### 9.4 Common Issues

| Symptom | Likely cause |
|------|---------|
| Clicks do nothing | Wrong coordinates (see the tree's pos) or a hit_test boundary issue |
| Window does not close | The `has_pending_close()` + `wake_up()` chain is broken |
| Focus ring not drawn | `pw.focused_id` out of sync, or ControlFlow::Wait |
| State not persisted | remember key drift → pin the key with `remember_at_key` |
| Misaligned layout | padding constraints + the `tighten_width` clamp produce wrong sizes |

---

## 10. Key Code Quick Reference

| Feature | File | Line |
|------|------|------|
| Event loop entry | `app.rs` | `run_app` L379 |
| Rendering pipeline | `app.rs` | `RedrawRequested` L181 |
| Composer::compose | `core/composer.rs` | L331 |
| measure_node | `layout/column.rs` | L178 |
| hit_test | `layout/node.rs` | L180 |
| State::get/set | `core/state.rs` | L98 / L108 |
| render | `render.rs` | L34 |
| backdrop blur | `render.rs` | L1045 (draw_backdrop_blur) |
| Window::build | `ui/window.rs` | L91 |
| process_detached | `ui/window.rs` | L65 |
| modifier chain | `modifier.rs` | L164 |
| FocusRequester | `modifier.rs` | L462 |
| ScrollState | `modifier.rs` | L433 |
| animation tick | `animation.rs` | L130 |
| devtools click | `debug.rs` | L160 |
