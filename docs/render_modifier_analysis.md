# winia render.rs / modifier.rs In-Depth Analysis Report

> ⚠ **Historical record — the round of 2026-08-31, kept as written.** A snapshot log of one pass, not a description of the tree today: the file paths predate the `ui/` → `components/` restructure (`core/` is `runtime/`, `ui/` is `components/`) and the counts are from then.

- Analysis targets: `winia/src/render.rs` (1926 lines), `winia/src/modifier.rs` (2839 lines), plus the call sites `winia/src/app.rs` and the `skiwin` backend
- Conclusion: this is a **UI rendering pipeline with Compose semantics**: immutable enum-based chained Modifiers → a single-phase depth-first traversal of the LayoutNode tree drawn onto a Skia Canvas, backed by skiwin Vulkan (with GL/CPU/D3D alternatives)

---

## render.rs — Skia rendering pipeline

### 1. Top-level entry and the call sites in app.rs

```rust
// render.rs:20-22
pub fn render(nodes: &[LayoutNode], root_idx: usize, canvas: &Canvas) {
    render_pass1(nodes, root_idx, root_idx, canvas, 0.0, 0.0);
}
```

- Single-function entry, forwarding to the depth-first `render_pass1` (render.rs:597).
- Call sites (app.rs, three places):
  - **Main loop** `recompose_layout_render` (app.rs:328): inside `RedrawRequested`, compose loop → layout → overlay sync → draw (app.rs:403-413):
    ```rust
    sw.draw(|surface| {
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::from_argb(bg.a, bg.r, bg.g, bg.b));
        canvas.save();
        canvas.scale((sf, sf));            // HiDPI: logical → physical
        render::render(nodes, root_idx, canvas);
        canvas.restore();
        render_overlays(&self.overlays, canvas, sf, (self.width, self.height));
        after_draw(nodes, root_idx, surface);
    });
    ```
  - **First frame** (app.rs:1388-1391, open_window); **debug/unit-test path** (app.rs:2049).
  - Density injection: `crate::unit::with_density(Density::from_density(sf))` (app.rs:337/1363) covers the whole compose+layout+draw flow, so `Dimension::Px/TextUnit::Px` use the window scale_factor.
- **Decision + reason**: render only receives `&Canvas`; the surface lifetime is managed by the backend's `sw.draw(|surface|…)` — the renderer is fully decoupled from the backend/window system.

### 2. Coordinate accumulation (render.rs:597-611)

```rust
fn render_pass1(nodes, root_idx, idx, canvas, parent_x, parent_y) {
    let node = &nodes[idx];
    let x = parent_x + node.position.x;
    let y = parent_y + node.position.y;
    let w = node.measured_size.width;
    let h = node.measured_size.height;
    if w <= 0.0 || h <= 0.0 { return; }
    let rect = Rect::new(x, y, x + w, y + h);
```
- Children recurse via `render_pass1(nodes, root_idx, child, canvas, x, y)` (render.rs:1020-1022) — `node.position` is parent-relative and absolute coordinates accumulate layer by layer through the parameters; zero-size nodes prune the whole subtree.

### 3. Scroll clip + translate (render.rs:975-1028)

- Entered only when a vertical/horizontal scroll offset exists (render.rs:976-1017):
  ```rust
  let clip_rect = Rect::new(x, y, x + cw, y + ch);
  let dx = -scroll_offset_h.unwrap_or(0.0);
  let dy = -scroll_offset_v.unwrap_or(0.0);
  canvas.save();
  canvas.clip_rect(clip_rect, None, Some(false));
  canvas.translate((dx, dy));
  scrolled = true;
  ...
  if scrolled { canvas.restore(); }
  ```
- Where the visible size `cw/ch` comes from (render.rs:978-1009): first scan the `Size{Fixed}` / `FillMax*` modifiers; **then override with the measure-phase-written-back `node.scroll_viewport_height/width`** — since `measured_size` is the full content height, using it directly would stretch the clip rect to the end of the content and let scrolled content overdraw later siblings (e.g. a Scaffold bottom bar). **Decision + reason**: the viewport is the single source of truth from the layout phase.
- reverseLayout (LazyColumn reverse, render.rs:697-712): `off = (content - viewport - offset).max(0.0)` — content coordinates are laid out from the bottom upward.

### 4. Skia Canvas / Surface lifetime

- The main Surface is provided entirely by the backend (skiwin `SkiaWindowTrait::draw(&mut self, impl FnOnce(&mut Surface))`, skiwin/src/lib.rs:25); render only consumes it.
- Offscreen surfaces are self-created in only two places: the shadow layer `surfaces::raster_n32_premul` (render.rs:204) and test rasters (render.rs:1601 etc.).
- backdropBlur uses `unsafe { canvas.surface() }` to read the main canvas snapshot (render.rs:1224, 1589) — the only unsafe.
- save/restore are strictly paired, in the order: gl_saved → scrolled → clipped → blur → (the reverse of the render-phase stack order, render.rs:1027-1041).

### 5. Modifier draw order (render_pass1 main loop, render.rs:675-796)

Per-element scan order (the element chain order decides layering):
1. **Shadow drawn first** (render.rs:675-679 pre-scan loop, before the background is drawn):
   ```rust
   for el in node.modifier.elements() {
       if let ModifierElement::Shadow { params, shape, .. } = el {
           draw_shadow_layer(canvas, rect, shape, params);
       }
   }
   ```
   **Decision + reason**: a Compose shadow is an independent graphicsLayer layer (drawn beneath); the old implementation wrongly placed it after the main loop → the shadow was drawn on top of the background → cards got darkened (green card ×(1-0.43)≈0.6, an observed bug).
2. Collect `blur_radius` / `clip_shape` / scroll offsets (render.rs:684-712).
3. `TextFieldVisual`: the M3 Filled/Outlined container + supporting text + the Outlined label notch cutout (render.rs:713-758; the cutout is positioned with the node's absolute coordinates, not parent_x — using the wrong one draws the notch offset).
4. `CustomDraw` closures `f(canvas, rect)` (render.rs:760-762).
5. `DrawIcon` / `ImageContent` draw into the **content area inset by padding** (render.rs:763-780).
6. `render_modifier_element` (render.rs): Background/BackgroundBrush/Border/TextContent.
   - **Background**: `color_fn()` evaluated at render time; records `*last_background = Some((color, shape))`.
   - **Border**: the stroke is drawn only `if *last_background != Some((*color, shape))` — **Decision + reason**: when the border color and shape equal the container's, they merge into a pure fill (M3 drawBox semantics); layering a semi-transparent same-color stroke would double-blend and make the border visibly darker than the interior.

### 6. background / border / clip drawing primitives

- `draw_background` (render.rs:1311-1328): Color4f + anti_alias, dispatched by Shape.
- `draw_border` (render.rs:1455-1478): centered stroke (`inset = width/2`), corner radius `corner_radius - inset`; for the Pill path the corner radius is `w.min(h)/2 - inset` (**do not subtract twice**, otherwise the outer edge insets 1px at the rounded corners).
- clip: `canvas.save()` + clip_rect/rrect/oval + content + restore (render.rs:806-824).
- `draw_focus` (render.rs:1482-1542): focus ring width 3, lying entirely outside the component (gap=2), fading in with a 1.15× scale settling.

### 7. Shadows (three systems)

| System | Entry | Implementation |
|---|---|---|
| drop_shadow/ShadowParams | `draw_shadow_layer` render.rs:186-286 | offscreen surface = **content size**; white shape (spread outer-ring stroke, Fill+Stroke two passes) → `SrcIn` tint (color×alpha) → main canvas `draw_image` + `ImageFilter::blur` **applied at draw time** (avoids the offscreen clamp) + CropRect bounding the blur input (content ±pad). `sigma = radius×0.57735` (/√3); `pad = radius*2+spread*2` |
| shadow(elevation) | modifier.rs:849-875 | expands into **two layers, ambient+spot**: ambient with no offset, blur=e, alpha 0.18×strength; spot with offset (0,e×0.5), blur=e×0.25, alpha 0.30. `strength=(elevation/12).min(1.0)`; `elevation<=0 && !clip` returns early (Compose early-return) |
| graphicsLayer.shadowElevation | `draw_elevation_shadow` render.rs:181-195 | `SkShadowUtils::draw_shadow` with true ambient+spot; `light_pos=(0,-600,600)` (light directly above; the old `(270,0,600)` threw the entire shadow to the left with no skirt underneath — observed in `winia/tests/shadow_direction.rs`), `light_radius=800`; elevation carries Compose Z semantics directly, no manual blur conversion |

### 8. GraphicsLayer (render.rs:621-653)

```rust
let gl_params = node.modifier.graphics_layer_params();
let gl_saved = if let Some(gl) = gl_params {
    if gl.alpha < 1.0 { canvas.save_layer_alpha_f(None, gl.alpha); } else { canvas.save(); }
    if gl.shadow_elevation > 0.0 {
        canvas.save(); apply_gl_transform(...); draw_elevation_shadow(...); canvas.restore();  // the shadow follows the 3D deformation and is not part of the content clip
    }
    if gl.clip { canvas.clip_rect(rect, None, true); }   // clip before the transform
    apply_gl_transform(canvas, &gl, x, y, w, h);
    true
} else { false };
```
- **clip before the transform** (render.rs:645-650): Compose semantics clip to the layer bounds first and transform afterwards; clipping after the transform rotates together with the content and the clip becomes a no-op.
- `apply_gl_transform` (render.rs:50-74) sequence: `translate(translation) → translate(pivot) → [3D or scale+rotate] → translate(-pivot)`; **pivot = node absolute position + the transformOrigin fractional offset** (translating only (px,py) would place the rotation center relative to the window origin).
- 3D matrix `build_gl_3d_matrix` (render.rs:80-126): takes the 3D path only when rotationX/Y are non-zero, otherwise 2D (scale+rotate). Order `P·Rx·Ry·Rz·S`. **Decision + reason**: the camera perspective must be **left-multiplied** — directly `set_rc(3,2)` only touches row w column z, and 2D points have z=0 → the perspective never participates (the root cause of the camera distance being ineffective). **Decision + reason**: effective camera distance `max(camera_distance, max(w,h), 1.0)` — the default 8 is too small for a 170dp card, the near edge's z' exceeds the camera → w goes negative → the card "flies away"; at large Rx+Ry angles the half-size can still exceed bounds, so max(w,h) guarantees w>0 at any angle (⚠ estimated with a center pivot; with a custom transformOrigin the edge distances differ).
- alpha uses `save_layer_alpha_f` (a GPU layer), not per-element recoloring.

### 9. BackdropBlur — immediate snapshot implementation (render.rs:1168-1296)

Call site render.rs:617-619: executed **before any of the node's own content is drawn** — the snapshot only contains already-drawn content "beneath it" (ancestors + earlier siblings), matching Compose semantics. Four steps:
1. **Physical-pixel snapshot region**: `canvas.local_to_device_as_3x3()` maps the node's four corners (including the global HiDPI scale + ancestor scroll/gl/overlay translations) → AABB + `margin = radius×3` (3σ sampling; if too small, Clamp repeats pixels and produces edge streaks), then floor/ceil and clamp to the surface (render.rs:1203-1228). **Decision + reason**: when crossing the top/left edges, anchor at the intersection origin to prevent content shift — the regression point of the old two-phase implementation's `.max(0.0)` semantics (render.rs:1219-1223).
2. `surface_snapshot` (render.rs:1588) = clone surface + `image_snapshot_with_bounds`.
3. `ImageFilter::blur((r,r), Clamp, CropRect=snapshot size)` (render.rs:1243-1249) — CropRect bounds the filter output to prevent out-of-bounds sampling.
4. Draw-back (render.rs:1251-1273): the inverse matrix maps the snapshot origin (physical pixels) back to logical coordinates + `scale(1/matrix scale)` — **snapshot pixels are strictly 1:1 with physical pixels, no sampling rescale** (no flicker while moving); clipped to the node rect, the edge band takes no part in compositing (no white haze bleeding out).
- **Known limitations** (render.rs:1186-1188): the blur is drawn before the graphicsLayer transform/alpha — the node's own alpha/scale/rotation do not apply to the blur layer; under a rotated ancestor the draw-back is only a translate+scale approximation; not covered by the demo.

### 10. HiDPI

- app.rs: after `canvas.scale((sf, sf))` it calls `render::render` (app.rs:406-408, 1390); `sf = winit scale_factor` (app.rs:1341, 1356), and `ScaleFactorChanged` updates it + request_redraw (app.rs:653-657).
- Density is injected via `with_density` (app.rs:337). render.rs works in logical coordinates throughout; only backdropBlur uses `local_to_device_as_3x3` to map physical pixels.
- The `Dimension::Px` conversion reads `current_density()` (modifier.rs:132, 1443 etc.).

### 11. winit / Vulkan-GL-CPU backend integration

- Backend = `skiwin::SkiaWindow` (app.rs:32): it falls back between vulkan → gl → cpu at runtime, and `WINIA_RENDER_BACKEND` can pin one of them (docs/rendering-backends.md); d3d is still an uncompiled stub (skiwin/src/d3d.rs, `// mod d3d;`).
- render.rs is backend-agnostic — it uniformly receives `&Canvas`. `frame_interval` aligns with the display refresh rate (app.rs:1342-1349).

### 12. render-only events: redraw scheduling / pending-frame coalescing

- `RedrawRequested` (app.rs:922-1024): `frame_tick()` (animation clock) → size self-heal → `update_animations()` → consume focus requests → `recompose_layout_render`.
- **Frame throttling** (app.rs:978-989): if less than 16ms since the last render and not force_redraw, the frame is skipped — but **the update is not dropped**: set `force_redraw=true` + `ControlFlow::WaitUntil` (a render debt; the next available frame's new_events re-issues request_redraw) — the original implementation's plain skip would stall a one-shot state change until some external event refreshed it.
- **compose coalescing** (app.rs:343-381): loop recompose until no pending state remains — notifies from concurrent tokio tasks are not lost; the `any_composed` flag prevents wrongly deleting overlays.
- **Panic boundary** (app.rs:979-1016): `catch_unwind` wraps the whole frame; `consecutive_panics` counts, and past the threshold `render_disabled` stops updating while keeping the last picture. After a successful render `force_redraw=false`.
- Animation self-drive: `is_animating() → request_redraw` (app.rs:1022-1024) — winit's `wake_up` is occasionally lost on Windows (a known race), so an explicit request backs it up.
- request_redraw throttling: `should_request_redraw` (app.rs:2849).

---

## modifier.rs — the chained Modifier system

### 1. Core types

- **Dimension** (modifier.rs:22-34): `Fixed(f32)/Dp/Px/Fill/Auto`; in `to_logical_px`, Px needs conversion via `current_density()` (in this project 1dp==1 logical pixel).
- **SizeValue** (modifier.rs:42-45): `Static(Dimension) | Dynamic(Arc<dyn Fn()->f32>)`; `From` covers f32/Dp/Px/`State<f32>`/`DerivedValue`/closures (modifier.rs:47-98) — layout property animations take a State directly.
- **Shape** (modifier.rs:159-170): `RoundedRect{corner_radius}/Pill/Circle/Rectangle`; Pill = half the shorter side (Compose CornerFull, the M3 Button default).
- **Color** (modifier.rs:186-205): r/g/b/a u8 + `overlay()` (modifier.rs:211-220) = the M3 state-layer overlay (hover 8%/press-focus 12%/drag 16% approximations).
- **BlendMode** with 29 values (modifier.rs:325-331, mirroring skia), **ColorFilter** (Tint/Matrix/Lighting, modifier.rs:334-342), **FilterQuality** (None/Low/Medium/High, modifier.rs:345-355).
- **ModifierElement** enum (modifier.rs:367-551); its comment states "enum rather than trait object, so the Layout system can extract by category" — four categories: Layout / Draw / Content / Input.

### 2. Chained composition: the builder pattern (not type-state)

```rust
// modifier.rs:559-562
pub struct Modifier { elements: Vec<ModifierElement> }
// modifier.rs:572-576
pub(crate) fn push(mut self, element: ModifierElement) -> Self {
    self.elements.push(element); self
}
// modifier.rs:589-592  Compose Modifier.then
pub fn then(mut self, other: Modifier) -> Self {
    self.elements.extend(other.elements); self
}
```
- Immutable: each call consumes self, appends an element, and returns a new chain (clone-on-write style, cloning is cheap). Left to right = outer to inner (modifier.rs:5).
- **Decision + reason**: chose enum+Vec (no build-time type-safety constraints, dispatched by runtime match) over type-state — it supports dynamic values (State/closures) and GraphicsLayer merge folding, at the cost that invalid orderings only surface at runtime.

### 3. Layout Modifiers (modifier.rs:608-892)

- `size/width/height`: `width(w)` uses `Auto` as a placeholder for the unconstrained axis (modifier.rs:618-623).
- The padding family (modifier.rs:636-725): `padding/padding_horizontal/padding_vertical/padding_start/end/top/bottom/padding_sides`, each pushing one `PaddingSides`; `get_padding_sides` (modifier.rs:1438-1458) **accumulates all elements** (they stack).
- `fill_max_width/height/size`, `min_width/min_height` (Compose widthIn semantics, only raising the min constraint).
- `offset` (x mirrored under RTL)/`absolute_offset` (not mirrored under RTL).
- `align_self`, `layout_weight` (Row splits width/Column splits height), `aspect_ratio` (asserts ratio>0, Compose's upfront validation), `required_size/width/height` (ignores incoming shrink and may overflow the parent constraints = enforceIncoming=false).
- `test_tag`, `layout_direction` (**a node-level override, not inherited by the subtree** — the subtree uses the `WiniaTheme::with_theme_and_direction` CompositionLocal, modifier.rs:410-413).
- Scrolling: `vertical_scroll/horizontal_scroll` (bind a ScrollState; `offset.get()` at construction registers the dependency), `lazy_scroll`/`is_lazy_scroll_reverse`/`lazy_scroll_reverse` (the reverseLayout marker), `nested_scroll` (the connection is dispatched in the descendant pre/post phases).

### 4. Draw Modifiers (modifier.rs:896-1055)

- `background(color|closure, shape)`: wrapped through `BackgroundColor` (modifier.rs:2080-2105) to unify static Colors and closures; **animation principle** (modifier.rs:913-915): inside the closure read the animated value with `State::peek()` (`get()` would register a dependency and trigger recomposition), combined with `set_visual` (no notify) plus a per-frame request_redraw, achieving zero recomposition.
- `border` (its colour may be a closure, evaluated per paint).
- `clip(shape)`, `blur(radius)` (GPU saveLayer, zero readback), `backdrop_blur(radius)` (frosted glass; a single snapshot shared by multiple nodes).
- `text_content/text_content_full` (a shared SSOT for Text/TextField), `text_field_visual`, `text_field_offset_mapping`.
- Shadows: `shadow(elevation,…)` (expands into the ambient+spot two layers, see the render section), `drop_shadow(shape, params)` (a fully custom single layer, stackable = Compose vararg semantics).

### 5. GraphicsLayer Modifiers (modifier.rs:1240-1381)

- `graphics_layer(Into<GraphicsLayerSpec>)`: static params or an animation closure (modifier.rs:2107-2121).
- Convenience wrappers: `alpha` (**clip=true implied**, Compose semantics), `rotate/scale` (about the center), `rotation_x/rotation_y` (3D+perspective), `camera_distance`, `shadow_elevation`, `shadow_shape`, `ambient_shadow_color/spot_shadow_color` — all routed through `merge_graphics_layer` (modifier.rs:1352-1381): **when a GraphicsLayer element already exists, merge into it (wrapping a params_fn) instead of stacking nested layers**; the implementation uses `mem::take(&mut self.elements)` to sidestep borrow conflicts.
- Read-time folding across multiple elements: `graphics_layer_params` (modifier.rs:1752-1764) + `merge_graphics_params` (modifier.rs:2630-2658): scale/alpha multiply, translation/rotation add, camera distance/origin/shadow override only when non-default, clip OR-merges.
- `GraphicsLayerParams` fields (modifier.rs:1954-1999): scale_x/y, alpha, translation, rotation_z, transform_origin (default CENTER 0.5,0.5), clip, rotation_x/y, camera_distance (default 8), shadow_elevation/shape, and the ambient(0x20)/spot(0x50) colors.
- **Decision + reason** (modifier.rs:1950-1953): GL only affects the drawn appearance and takes no part in layout or hit testing — the hit region is always the layout bounds; the only translation considered for hits is scroll (the layout layer).

### 6. Interaction Modifiers (modifier.rs:1059-1232)

- `clickable` / `clickable_with_source` (the latter **composes push Focusable + Hoverable internally**, mirroring Compose clickable(interactionSource)).
- Gestures: `on_tap` (up without exceeding slop, local coordinates), `on_double_tap` (<300ms & <50px), `on_long_press` (>500ms without moving, **currently judged at up** — differs from Compose's immediate trigger, noted in comments), `on_press` (immediately on down), `on_drag_start/on_drag/on_drag_end/on_drag_cancel`.
- `focusable/focusable_with_source`, `hoverable`.
- Keyboard/pointer: `on_key_event/on_pre_key_event` (KbEvent; **pre = outer→inner pre-interception, normal = inner→outer bubbling**), `on_pointer_event/on_pre_pointer_event` (PointerEvent, same semantics).
- Others: `focus_requester` (FocusRequesterId), `draw` (CustomDraw Canvas primitives), `no_focus_ring` (the component draws its own focus ring), `draw_icon`, `image_content`.
- Routing queries: `has_hoverable/has_gesture/has_drag_gesture/has_double_tap` (used by app.rs gesture/focus routing); `has_double_tap` decides whether onTap is delayed until the double-tap window closes (Compose detectTapGestures semantics).

### 7. Ripple

- API (modifier.rs:1141-1169): `ripple(source, color, bounded)`; `ripple_with_shape` (an explicit clip shape — for Outlined/Text elements with no background you **must** pass the shape explicitly, otherwise the clip falls back to a rectangle). With `shape=None` it is inferred at render time from the nearest Background/Border on the chain (render.rs:1062-1071).
- Rendering (render.rs:1044-1166) is a two-layer model (the old D:\winia ripple.rs):
  - Background state layer: a circle centered on the node (radius = diagonal/2), alpha = `hover_opacity + focus_opacity`.
  - Foreground press layer: a solid circle at the press point (radius = diagonal×progress, diameter = 2×diagonal to guarantee full corner coverage); `layer.center` is in node-local coordinates (already converted from scene coordinates at press time) — ancestor scroll translates and the node's own gl transforms are already applied to the canvas, so the ripple visually follows the node automatically.
  - Clipping: bounded → the node shape (the Circle branch is a fix — it previously fell into `_ => clip_rect` and was clipped to a rectangle, making the ripple of an IconButton's circular container rectangular); unbounded → the background circle.
  - The animated values (progress/opacity) are provided by the MutableInteractionSource, computed from time at render time, with no extra animation state.

### 8. How Modifiers engage in the measure/layout/render phases

- **Measure / layout** (consumed by the layout engine; this file only provides the queries): `get_padding_sides`, `resolved_size` (modifier.rs:1490-1514, **merging every Size element** — taking only the first loses the dynamic height of `width(300).height(dyn)`), `min_size_constraint`, `is_fill_max_width/height`, `get_layout_weight`, `aspect_ratio_constraint` (**intrinsic path only**; measurement goes through the chain-ordered `SizeStep::AspectRatio`), `required_size_constraint`, `get_align_self`, `get_offset/get_absolute_offset`, `image_intrinsic_size`, scroll states, `nested_scroll_connection`. **A dynamic SizeValue is evaluated during measure — `State::get()` registers a layout dependency, so an animation writing the State re-measures the node without recomposing it**.
- **Composition phase**: `register_state_deps` (modifier.rs:1837-1848) registers the State→Slot dependency for scroll offsets (new State-carrying variants must add their branch in sync).
- **Render phase**: render.rs matches and draws directly via `elements()`; `graphics_layer_params`, `backdrop_blur_radius`, `get_padding_sides`, `focusable_interaction` (the focus ring alpha).

### 9. The skip_modifier optimization (param_eq)

- `Modifier::param_eq` (modifier.rs:2524-2543) + `element_param_eq` (modifier.rs:2545-2628) + `size_value_eq` (modifier.rs:2660-2667), serving the Skip decision of `start_restartable_group`.
- Rules: **numeric/enum/string/color parameters compare exactly**; **closure-carrying elements are treated as identical** — background colors, click callbacks, GL dynamic params, scroll states, rich-text styles (closures rebuilt on every build cannot be compared; exact comparison would break Skip — every list row would never Skip).
- Semantics: a numeric parameter that changes compares unequal (Enter, the content reruns); a closure parameter compares equal (Skip). A dynamic length (`Dimension::Dynamic`) is treated as the same parameter — the layout dependency re-measures every frame anyway. Interaction-source identity takes part in the comparison (a new source has to re-enter to capture it; `modifier.rs`).

---

## Core summary + currently known risks / TODOs

**Core summary**: winia is a declarative UI pipeline modeled on Jetpack Compose — an immutable enum-based chained Modifier (builder pattern, not type-state) carrying the three element categories layout/draw/input, with drawing done by a single-phase depth-first traversal of the LayoutNode tree; the renderer is fully decoupled from the backend (skiwin Vulkan/GL/CPU/D3D) through `&Canvas`, and HiDPI is handled uniformly on the app.rs side via `canvas.scale(sf)` + Density injection; the three shadow systems (drop_shadow offscreen + draw-time blur, the shadow(elevation) dual layers, and GL shadowElevation via SkShadowUtils), backdropBlur's immediate snapshot, and the GraphicsLayer 2D/3D perspective transforms are all aligned with Compose semantics. The animation system rides on two tracks: "render-time evaluation + zero recomposition" (`peek()`/closures) and "measure-time `get()` registering a layout_dep".

**Known risks / TODOs**:
1. backdropBlur's known limitations (render.rs:1186-1188): the node's own alpha/scale/rotation do not apply to the blur layer, and the draw-back under a rotated ancestor is only an approximation; not covered by the demo.
2. `on_long_press` is judged at up, which differs from Compose's immediate-trigger semantics (modifier.rs:490-491).
3. `aspect_ratio` and friends use `assert!` (modifier.rs:802) — release builds panic, which is not graceful error handling.
4. The camera-distance clamp is estimated with a center pivot (render.rs:95); edge distances are unreliable with a custom transformOrigin.
5. The `render.rs` main loop linearly matches every element; long chains (TextFieldVisual/last_background merging etc.) are branch-heavy, and the room for performance optimization (a pre-scan + main-loop double traversal) remains to be evaluated.
6. GraphicsLayer hit testing ignores transforms (modifier.rs:1950-1953) — the visual position and the clickable area can separate after scale/translate; this is a design decision but should be made explicit in the docs/tests.
