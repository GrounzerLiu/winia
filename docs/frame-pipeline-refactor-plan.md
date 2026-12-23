# Frame pipeline refactor: design and delivery plan

Baseline: `v2` at `e00ea01` (`e00ea015ad7c644d3c60fb0588ae98209d1c73f1`).
Current status (2026-12-22, `v2@bb8ebf7` plus follow-up probes): Phase 0, A1-A5, and B1-B5 are merged on `v2` (including post-review fixes `e83fcdb`, `ctx.key` relative counter fix `85d5a7d`, and `fps::draw` font cache fix). Phase C1-C5 are partially landed; remaining structural items are tracked in §4 below. Phase D has not started.
Companions: [`frame-pipeline.md`](frame-pipeline.md) describes how a frame works today;
[`retained-runtime-design.md`](retained-runtime-design.md) and
[`retained-runtime-plan.md`](retained-runtime-plan.md) record the previous runtime migration.
This document turns the six-subsystem read-only audit (recomposition, materialization, layout,
drawing, frame scheduling, presentation) into a concrete target design and phased delivery plan.

## 1. Goals and non-goals

### Goals

1. **Restore correctness and atomicity** across slot lifetimes, compose/layout rollback,
   concurrent state updates, subcomposition invalidation, lazy keys/intrinsics, drawing clip and
   border merging, and frame deadline scheduling.
2. **Align frame timing with real display frames**: one unified `frame_now` timestamp, no skipped
   animation deadlines, no throttle bypass on `force_redraw`, and no synchronous GPU-idle
   `Surface::configure` storms while dragging a window edge.
3. **Remove whole-tree / whole-dataset work from hot paths**: turn scrolling, single-node updates,
   and paint-only frames into work proportional to the affected owners and visible nodes.
4. **Keep public APIs compatible**: preserve `#[composable]`, `remember`, `State`, `Modifier`,
   and `skia-safe` Graphite/wgpu without introducing a parallel UI tree or rewriting text shaping.

### Non-goals (deliberately not pursued here)

- **Universal subtree Skia `Picture` caching**: measured in
  [`frame-pipeline.md`](frame-pipeline.md) at only ~11% replay gain (3.18 ms record vs 2.83 ms
  replay on 1400 nodes) because Graphite still walks the ops to emit GPU commands.
- **Full React-style interruptible rendering / JS lane scheduling**: conflicts with synchronous
  desktop rendering and current invariants.
- **Replacing Skia with a custom compute rasterizer (Vello) or SDF engine (Makepad)**, or
  **multi-process Chromium Viz compositing**.
- **Sharing one `wgpu::Device` across Graphite contexts**: `winia/src/render/wgpu.rs:439-441`
  documents that closing one window invalidates Graphite resources on a shared device.
- **Porting Compose gap-buffer `SlotTable` before atomicity and lifetime sweeping land**.

## 2. Verified problem baseline (`v2@e00ea01`)

Every item below was verified against source at `e00ea01`. Runtime performance estimates are
marked as needing measurement before final sizing.

### 2.1 Recomposition, state, and materialization

| ID | Finding | Evidence | Impact |
| --- | --- | --- | --- |
| R1 | `remember` and `remember_on_forget` never sweep entries unused in the current pass | `winia/src/runtime/composer/slot_table.rs:170-198`, `932-949` | Conditional branch re-entry resurrects stale `State`; forgotten callbacks leak |
| R2 | Non-movable `end_scope` does not prune unvisited child slots | `winia/src/runtime/composer/slot_table.rs:1257-1264` | Dead slots stay live in memory and walks; stale state revives |
| R3 | Compose rollback is partial and drops concurrent external notifications | `winia/src/runtime/composer/transactions.rs:648-659`, `engine.rs:1368-1387` | `pending_states.drain()` wipes writes from other threads after a panic; `Slot`/`arena` mutations remain |
| R4 | `State` lacks snapshot isolation; `update_reactive` can lose updates | `winia/src/runtime/state.rs:531-547` | Lockless `read().clone()` -> closure -> write lock overwrite drops concurrent writes |
| R5 | `ComposeDependencyTransaction::new` eagerly deep-clones 6 dependency/signal maps | `winia/src/runtime/composer/transactions.rs:599-621` | O(all slots + edges) heap churn on every compose pass |
| R6 | `State::get` takes locks and runs `retain` twice per read; `push_dependency_frame` clones all `signal_ids` | `winia/src/runtime/state/deps.rs:255-276`, `state.rs:93-107,307-332,486-505` | High per-read overhead on compose/layout passes |
| R7 | `materialize()` unconditionally bumps `STRUCTURE_EPOCH`, and `register_modifier_deps_recursive` calls a no-op | `winia/src/runtime/materialize.rs:76`, `engine.rs:1621-1623`, `winia/src/modifier/query.rs:981-983` | Forces full reuse-index rebuild after every compose; pointless full-tree DFS |
| R8 | `pending_states.enqueue` and `write_batch` deduplicate linearly (`O(P^2)`); `same_position` uses `key >> 32` | `winia/src/runtime/state.rs:162-172,932-939`, `slot_table.rs:855-877` | Quadratic batching; low-probability slot identity aliasing under `mix_key` |

Note: `ComposeCtx::independent_label` and `place_dirty` / `replay_place_from_recipe` already exist;
however `rebuild_layout_reverse_deps` (`winia/src/runtime/composer/engine.rs:1094-1114`) still
merges `place_slot_reads` into `layout_deps`, and placement-only replay still dirties ancestors
so the walk can reach the target (`engine.rs:1925-1958`).

### 2.2 Layout, transactions, and lazy containers

| ID | Finding | Evidence | Impact |
| --- | --- | --- | --- |
| L1 | Subcomposition inner `State` writes never notify the host `Composer` | `winia/src/layout/subcompose.rs:210-225` | Inner-only state inside `BoxWithConstraints` / `TabRow` stalls while host stays `layout_valid` |
| L2 | Lazy containers miss payload updates and have key-identity gaps | `winia/src/layout/lazy/list.rs:659-664,716-723`, `grid.rs:77-88,291-306,471-473`, `staggered.rs:655-657` | Same-key payload updates Skip; `LazyGrid` lacks per-cell `ctx.key`; `LazyStaggeredGrid` calls `ctx.next_key()` inside the loop |
| L3 | `LazyListPolicy` / `StaggeredPolicy` run side-effecting `measure` during intrinsic queries | `winia/src/layout/node/measure/policy.rs:55-113`, `winia/src/layout/lazy/policy.rs:171-506` | Intrinsic queries pollute height cache, `viewport`, `offset`, `jump_request`, and schedule extra compose |
| L4 | Layout rollback drops `subcomposition_cache` and skips external `State` writes | `winia/src/layout/subcompose.rs:213-215`, `winia/src/runtime/composer/transactions.rs:110-150`, `geometry_journal.rs:75-104` | Panic mid-measure discards inner `Composer`s; `geometry_journal` does not verify owning arena |
| L5 | Sticky headers pull the entire section from `pin` back into the composed window | `winia/src/layout/lazy/list.rs:871-912` | `start = start.min(p)` defeats laziness for long sections |
| L6 | Per-scroll/per-layout `O(total)` rebuilds and deep clones | `winia/src/layout/lazy/interval.rs:89-111`, `list.rs:338-360,404-427,793`, `lazy/policy.rs:211,236-244`, `staggered.rs:470-560` | Rebuilds `key_index`, clones `ItemHeightCache`, sorts `recent_median` inside `coverage_height`, unbounded staggered `keyed` map |
| L7 | Whole-arena scans persist even on paint-only frames; epochs are thread-local globals | `winia/src/runtime/composer/transactions.rs:205-224`, `engine.rs:2266-2270,2372-2397` | `dispatch_layout_callbacks` scans all nodes twice per layout; windows/overlays invalidate each other |
| L8 | Single-slot `cached_constraints` and no `relayoutBoundary` | `winia/src/layout/node/arena.rs:319`, `engine.rs:2475-2509` | FlexBox probe/tight/stretch passes evict each other; dirty leaves re-run ancestor policies |

### 2.3 Drawing and GPU resources

| ID | Finding | Evidence | Impact |
| --- | --- | --- | --- |
| D1 | `BackgroundBrush` never clears `last_background` | `winia/src/render/paint.rs:516-556` | `background(X) -> backgroundBrush(grad) -> border(X)` silently drops the border |
| D2 | Uncached text fallback clips differently from the cached path | `winia/src/render/pass.rs:1062-1071` vs `winia/src/render/text_field.rs:454-460` | Fallback clips outer box and paragraph height instead of content box |
| D3 | Fixed `CULL_MARGIN = 128.0` subtree cull can clip overflowing draws | `winia/src/render/pass.rs:261-270` | Unclipped `TextOverflow::Visible`, large `graphics_layer` translations, custom `DrawNode`, or wide shadows can vanish |
| D4 | Six `save_layer` calls omit local bounds; identity `graphics_layer` still saves/transforms | `winia/src/render/pass.rs:484,569-595,923`, `paint.rs:966`, `helpers.rs:100`, `app/overlay_host/render.rs:125` | Full-window offscreens for small elements; redundant save + 5 transforms + restore on Cards/Buttons/Chips |
| D5 | `Modifier::shadow` allocates a raster surface and new `Image` every frame | `winia/src/render/paint.rs:313-329,458`, `wgpu.rs:648-693` | Guaranteed `CachingImageProvider` miss + GPU upload per frame; linear `O(n)` LRU with no byte budget |
| D6 | 13-15 modifier-chain scans per plain text node plus dead `_rich_paint_dy` call | `winia/src/render/pass.rs:222-1821`, `pass.rs:1206` | Repeated enum scans and redundant `line_geometry` work on every visible node |
| D7 | Focused `TextField` calls `find_node_by_id` (cloning `children` per level); `VISUAL_EPOCH` is global | `winia/src/layout/node/focus.rs:58-69`, `winia/src/runtime/state.rs:567-573,841` | Multi-pass DFS + heap churn per frame; one window's visual write repaints all windows and invalidates all exit pictures |
| D8 | `CompositingStrategy::ModulateAlpha` is unimplemented | `winia/src/graphics/layer.rs:69-73,85-86`, `paint.rs:121-126` | Fades and alpha modifiers always pay an offscreen `save_layer` |

Note: `debug-server` / `accessibility` builds also run `debug::build_tree_json` (~4 ms on
`date_picker_demo`), `semantics_tree` (`winia/src/semantics/tree.rs:82` clones `children` per node),
and `UIA notify` inside `draw_fn`. Pure `--features fps` builds exclude those.

### 2.4 Frame scheduling and presentation

| ID | Finding | Evidence | Impact |
| --- | --- | --- | --- |
| P1 | Multiple `ControlFlow::WaitUntil` writes overwrite each other instead of taking `min` | `winia/src/app/app_state/handlers.rs:459,484,521,669` | A 300 ms pending tap can overwrite a 3.3 ms animation wake-up and stall frames by ~297 ms |
| P2 | `force_redraw` bypasses frame throttling; two deadline formulas coexist | `winia/src/app/app_state/handlers.rs:424-438,1751-1767` | Early wheel/resize/pointer `RedrawRequested` renders ahead of `next_frame_deadline` |
| P3 | Every `SurfaceResized` calls `Surface::configure` unconditionally | `winia/src/app/app_state/handlers.rs:1509-1521`, `winia/src/render/wgpu.rs:595-602`, `wgpu-31.0.1/src/api/surface.rs:103-106` | Re-configuring a live surface waits for GPU idle on every ~125 Hz drag event |
| P4 | Animations and `frame_tick` advance before throttling and read independent `Instant::now()` | `winia/src/app/app_state/handlers.rs:379,1546-1547,1574`, `animation/motion.rs:297` | Throttled/non-presented passes still mutate animations and fire callbacks; `render_disabled` (`:1747-1749`) does not halt scheduling |
| P5 | `update_animations` leaves global `ACTIVE_ANIMATIONS` empty while running callbacks, and drives every window | `winia/src/animation/engine.rs:39-73,354-356`, `handlers.rs:386-400` | `is_animating`/`cancel_animation` see a fake empty table during callbacks; one animating window wakes static windows at their refresh rate |
| P6 | `refresh_frame_interval` drops trailing moves and keeps old phase; fallback is 16 ms instead of 16.667 ms | `winia/src/app/per_window/core.rs:598-622`, `app.rs:386`, `helpers.rs:237` | Window moved across monitors in <300 ms stays on old refresh rate |
| P7 | `Mailbox` is hardcoded without `desired_maximum_frame_latency`, battery/background policy, or `Occluded` recovery | `winia/src/render/wgpu.rs:237-242,315-318,576-582` | Defaults to latency 2 (3 images on Vulkan); occluded window can miss self-recovery; no present feedback or async init for normal windows |
| P8 | Wheel/pointer input is not coalesced; leftover `ControlFlow::Poll` | `winia/src/app/app_state/handlers.rs:782-896,1170,1296` | Extra event-loop turns and redundant hit-tests under high-rate input |

## 3. Target design (aligned with SOTA engines)

```mermaid
---
title: target incremental frame architecture
---
flowchart TB
    subgraph sched["Per-window frame scheduler (Choreographer / BeginMainFrame)"]
        ev["coalesced input + pending resize"]
        dl["single WakeupDeadline = min(anim, retry, tap, long_press)"]
        tick["frame_now snapshot (once per committed frame)"]
    end
    subgraph rt["Retained runtime & layout"]
        snap["atomic compose tx + versioned State writes"]
        sub["owner-scoped invalidation + live slot/remember sweep"]
        lay["per-composer epochs + subcompose host bridge + O(visible log n) Lazy"]
        bnd["relayoutBoundary + multi-slot constraint cache + pure intrinsics"]
    end
    subgraph ren["Draw & presentation"]
        plan["per-node PaintPlan + bounded save_layer + ModulateAlpha"]
        cache["draw-time/cached shadow + O(1) byte-budgeted image LRU"]
        sw["size-deduped configure + explicit latency/present policy"]
    end
    ev --> dl --> tick --> snap --> sub --> lay --> bnd --> plan --> cache --> sw
```

### 3.1 Scheduling and presentation contract

- **Single wake-up arbiter**: every pass accumulates candidate deadlines (animation, retry,
  pending tap, long press, refresh-rate trailing check) into one `Option<Instant>` via `min`,
  writing `event_loop.set_control_flow(...)` exactly once before returning.
- **Strict throttle gate**: separate *render owed* (`dirty_render: bool`) from *bypass throttle*
  (`immediate: bool`, reserved for explicit non-drag recovery if ever needed). Ordinary
  `force_redraw` must still respect `next_frame_deadline` so early OS redraws cannot break pacing.
  All retry checks read `next_frame_deadline`.
- **Frame-bound animation & effect clock**: advance animations, `frame_tick`, and
  `FrameClock::for_window` only inside the throttle-admitted render path with one shared
  `frame_now: Instant` (later upgraded to DWM/PresentWait/Wayland/Choreographer frame timestamps).
  If `render_disabled`, clear pending flags and schedule no animation redraws.
- **Per-window animation ownership**: tag active animations with owning `WindowId` (or derive it
  from subscribed composers) and keep per-window `was_animating`, so one window animating never
  repaints static windows. Keep an `in_flight` flag/slot during `update()` instead of `mem::take`
  emptying the table.
- **Coalesced resize and explicit swapchain policy**: `SurfaceResized` stores `pending_size` only;
  `RedrawRequested` calls `resize()` once before `draw()`, and `GpuSurface::resize` returns early
  when `(width, height)` is unchanged. Expose explicit `PresentPolicy` (`Auto`, `LowLatency`, `PowerSave`, `Mailbox`, `Fifo`,
  `FifoRelaxed` via `WINIA_PRESENT_POLICY`, plus `WINIA_MAX_FRAME_LATENCY` queue-depth override;
  automatic background/battery downgrade remains future work).
  Track `occluded` separately from permanent renderer failure so visibility restoration always
  requests a recovery frame.

### 3.2 Recomposition, materialization, and state contract

- **Pass-scoped lifetime sweeping**: track a `used_pass: u64` stamp per `remembered` entry and
  `remember_on_forget` entry inside each `Slot`; on Enter commit, run forgets in reverse order
  for unused entries and delete them. Prune unvisited children in every `end_scope`, not only
  movable composition.
- **Atomic rollback without dropping concurrent work**: replace `pending_states.drain()` on
  compose rollback with an undo journal that records only edges/pending ids consumed by the failed
  pass, preserving external writes arriving mid-pass. Snapshot or journal `Slot` and `arena`
  structural edits (or build a staged edit list before committing).
- **Safe concurrent `State` writes**: add a version counter per `StateInner`; `update_reactive`
  retries on version mismatch (CAS loop) so concurrent writers never lose updates. Define
  `write_batch` isolation clearly (staged overlay map flushed under lock, or documented as
  notification-coalescing only with a separate atomic transaction API).
- **Incremental dependency graph & hot-path reads**: replace `ComposeDependencyTransaction`
  deep clones with touched-entry undo logs (matching `LayoutTransaction`'s journal pattern).
  In `record_dep`, subscribe each signal at most once per pass per composer using a dense
  pass-stamp/set instead of locking `subscribers` + `signals` twice per `get()`. Replace
  `Vec::contains` in pending/batch queues with a `HashSet` / generation-stamped set.
- **Per-composer epochs & real structural tracking**: move `STRUCTURE_EPOCH` / `DIRTY_EPOCH` onto
  `Composer`. Bump structure epoch only when child lists, slot keys, or arena membership actually
  change (not unconditionally at `materialize.rs:76`). Delete the dead
  `register_modifier_deps_recursive` walk until a modifier actually requires compose-time
  subscription. Remove `key >> 32` `same_position` aliasing.
- **Scoped `changed` safety**: wrap parameter staging in an RAII guard bound to the next group
  key (debug-asserting empty remainder on scope exit) and avoid cloning unchanged large params.

### 3.3 Layout, subcomposition, and lazy container contract

- **Subcomposition host bridge & rollback**: connect each inner `Composer` subscription queue to
  its host `NodeHandle` so an inner-only `State` write marks that subcomposing node dirty in the
  host. Keep removed `Box<Composer>` entries parked in the transaction until commit so a panic
  restores them.
- **Pure intrinsics**: implement all four intrinsic methods on `LazyListPolicy` and
  `StaggeredPolicy` without writing cache/viewport/offset/snap/`jump_request`. Add a debug
  assertion forbidding state writes and `request_compose_after_layout` while `INTRINSIC_PROBE` is
  active.
- **Lazy identity and content versioning**:
  - Require or accept an explicit content revision (`data_version` or `Arc` pointer identity) so
    same-key payload edits invalidate active items.
  - `LazyGrid`: wrap every cell in `ctx.key(item_key, ...)` and include full line item/span
    identity in line invalidation.
  - `LazyStaggeredGrid`: hoist `item_base = ctx.next_key()` outside the loop and mix with
    `item_key`, matching `LazyList`, and prune dead entries from `keyed`.
- **O(log n + visible) lazy layout**:
  - Store `ItemHeightCache` behind `Arc` / COW with a Fenwick tree for prefix sums and
    `anchor_from_offset`; maintain running `total_extent` and cached `recent_median`.
  - Build `IntervalList::key_index` lazily only on data change and binary-search `starts` in
    `locate` / `key_of`.
  - Separate sticky pinned headers (Compose `PinnableContainer` style) from the contiguous
    `start..end` item window, eliminating `start = start.min(pin)`.
  - Convert `LazyStaggeredGrid` from per-frame `O(total * lanes)` to cached lane prefixes extended
    on demand.
- **Scoped invalidation and layout caching**:
  - Replace full-arena scans in `LayoutTransaction::new`, `dispatch_layout_callbacks`,
    `reindex_selection_registrars`, and `collect_layout_bubble` with dirty lists and registered
    capability sets (position callbacks, bring-into-view, selection registrars).
  - Separate `place_deps` from `layout_deps` so place-only states do not enter measure paths.
    Done (conservative `relayoutBoundary`): `can_be_relayout_boundary` stops `layout_dirty_keys`
    propagation at the nearest strict-descendant node (`b != root_idx`) holding finite tight width
    and height constraints in the same `LayoutDirection` without `subcomposed`, `flight_measure`,
    `WrapContent`, `AlignmentLineValue`, `align_by`, or `minimum_interactive_size`; `Composer::layout`
    re-measures those boundaries in place when `layout_valid`, root constraints are unchanged, no
    compose-dirty nodes are pending, and `place_dirty` did not fall back, falling back to full
    root measurement if `measured_size` or `alignment_lines` change. Done (FlexBox multi-slot probe cache): `FlexBox` now probes `max-content` lazily
    (skipping `FlexBasis::Dp` and bounded `FlexBasis::Percent`), and clean non-subcomposed,
    non-flight children reuse a boxed 4-slot LRU `ConstraintProbeCache` via
    `measure_node_for_probe` across Phase 1 and pre-stretch Phase 3a while keeping final child
    geometry in `cached_constraints` (cleared on dirty re-measure and layout rollback).
  - Done (checked session guard): `NodeArena::arena_id` and `(composer_id, arena_id)` identity checks on `geometry_journal` frames prevent foreign-arena writes (such as subcomposition `inner.compose()` allocating into its private arena while an outer layout pass is active) from corrupting outer rollback state; `LAYOUT_HOST` now stores a `LayoutHostSession { ptr: NonNull<Composer>, composer_id, arena_id }` with LIFO drop assertions. A full explicit `LayoutCtx` parameter refactor across all 178 `measure_node` call sites remains optional long-term work.

### 3.4 Drawing and GPU resource contract

- **Correctness first**: clear `last_background = None` on `BackgroundBrush`; unify fallback
  text clipping with the cached content-box clip; cull subtrees only when `clips_children` holds
  or against conservative `subtree_paint_bounds` (covering visible overflow, transforms, custom
  draws, and shadow outset).
- **Bounded layers and identity skip**: pass explicit local bounds (`paint_rect`, lerped morph
  rect, content box, icon/SVG dst, overlay box) to all six `save_layer` sites. Skip `save` /
  `apply_gl_transform` / `restore` when a `graphics_layer` needs no layer, clip, or shadow and
  its transform is identity. Implement `CompositingStrategy::ModulateAlpha` for simple fills and
  images where per-draw alpha is exact.
- **Per-node `PaintPlan`**: pre-resolve modifier paint concerns (shadows, clip, border,
  inner shadow, ripple, text-field container, focusable, draw node slices) once per Enter/update
  into compact flags/indices, collapsing 13-15 chain scans per node into 1 pass and removing dead
  `_rich_paint_dy`.
- **Shadow, text, and image cache hygiene**:
  - Replace `Modifier::shadow` per-frame raster `Surface` + new `Image` with draw-time Skia
    blur/shadow or a keyed GPU cache.
  - Upgrade `CachingImageProvider` to an O(1) LRU with a byte budget (not only 256 entries).
  - Cache `parent_idx` (or `id -> idx` map) to remove `find_node_by_id` `children.clone()` on
    focused `TextField`s; skip `para.layout` when width is unchanged; skip
    `get_rects_for_placeholders()` when `placeholders.is_empty()`; cache supporting-text
    paragraphs.
- **Per-window paint invalidation & telemetry separation**: scope `VISUAL_EPOCH` / `PAINT_REDRAW`
  per window and move `capture_item` after culling. Move `debug::build_tree_json`,
  `semantics_tree` (eliminating per-node `children.clone()`), and `UIA notify` out of the `paint`
  timing interval and gate UIA notifications on active listeners.

### 3.5 Reference comparison summary

| Engine | Adopt | Do not copy |
| --- | --- | --- |
| Jetpack Compose | Scope-driven invalidation, minimal snapshot/CAS semantics, `PinnableContainer`, `Modifier.Node` `PaintPlan`, `CacheDraw`, `ModulateAlpha` | Gap-buffer `SlotTable` before rollback/sweep land; manual `$changed` bitmask |
| Flutter | Conservative `relayoutBoundary`, explicit opt-in `RepaintBoundary`, eventual UI/Raster split | Heavy per-node `Widget/Element/RenderObject` heap hierarchy; universal `Picture` caching |
| Android Choreographer / Chromium cc | Single `frame_now` / vsync timestamp, platform frame callbacks, per-window damage, present feedback | Multi-process Viz compositor; JS interruptible lanes |
| SwiftUI AttributeGraph / Taffy / React Fiber | Dirty-set scheduling, multi-slot constraint cache, atomic commit/rollback | Black-box implicit graph evaluation; preemptive async layout |
| Bevy / wgpu pipelining | Explicit `PresentMode` + `desired_maximum_frame_latency`, per-composer change ticks | Full ECS rewrite; shared `Device` across Graphite contexts |

## 4. Phased delivery plan

Work on a dedicated branch per phase (or one small commit per slice) so every behavioral change
can be measured A/B and reverted cleanly. Run focused unit suites per slice; reserve full `--lib`
and `ui_test` for pre-merge checks.

| Phase | Slice scope | Key files | Effort | Exit gate & verification |
| --- | --- | --- | --- | --- |
| **Phase 0: Instrumentation** | **Done (`4a544f4`, plus `[spike]` in `e83fcdb` and `[draw-spike]` + `Font` cache in `fps.rs`).** `WINIA_FRAME_STATS=1`, `WINIA_MAX_FRAME_LATENCY`, `WINIA_FPS_LOG=1` phase breakdowns. Remaining telemetry polish: track true `WaitUntil` overrides separately from call counts | `fps.rs`, `app/per_window/core.rs`, `render/wgpu.rs`, `render/pass.rs`, `layout/lazy/*` | S | Verified on release `date_picker_demo` (300 Hz scroll, `latency` 1 vs 2, drag-resize), `bottom_sheet_demo`, and CPU `LazyColumn` 1k/5k/10k probe |
| **Phase A: Low-risk bugs & pacing** | **Done (`4eccdf0`, `5337315`, `d46db77`).** All A1-A5 slices landed, including initial `GpuSurface::configured` guard (`4a544f4`) and unbounded `save_layer` for `OverlayClip::None` (`d46db77`) | `app/app_state/handlers.rs`, `app/per_window/core.rs`, `app.rs`, `render/wgpu.rs`, `render/paint.rs`, `render/pass.rs`, `render/helpers.rs`, `render/text_field.rs`, `app/overlay_host/render.rs`, `layout/node/focus.rs`, `layout/lazy/grid.rs`, `layout/lazy/staggered.rs`, `runtime/composer/engine.rs` | S-M | Verified via focused suites and drag-resize probe (50 `SetWindowPos`, 38 rendered frames, `cfg=36`, 0 on unchanged size) |
| **Phase B: Correctness & frame clock** | **Done (`5336940`, `e83fcdb`, `85d5a7d`).** All B1-B5 slices landed, plus `UpdateGuard` `Drop` safety and real `on_finish` reentrancy/panic tests, non-zero `graphics_layer` translation culling, `capture_item` after cull, `staggered.rs` `content_version` propagation + same-count key prune (`e83fcdb`), and `ctx.key` relative counter isolation (`85d5a7d`) | `runtime/composer/slot_table.rs`, `runtime/composer/ctx.rs`, `layout/subcompose.rs`, `layout/lazy/{policy,list,grid,staggered}.rs`, `layout/node/measure/{engine,policy}.rs`, `animation/{engine,motion}.rs`, `app/app_state/handlers.rs`, `render/pass.rs` | M | Full `--lib` 2871/2871 (`e83fcdb`), UI suites green, `ctx.key` fix 440/440 (`85d5a7d`) |
| **Phase C: Incremental runtime & draw** | **Partial (`978401d`, `21884e4`, `457c5eb`, `bbc618f`, `c5dc4b4`, plus `PaintPlan`/`ModulateAlpha`/dep-undo (`f981afa`/`ccdca8f`) staggered-prefix/`place_deps` (`df02152`/`26ee004`), direct placement-only replay (`ab2575d`), move-only `SlotTable` compose rollback (`60c2b44`), panic-safe `free_node_skip_collect` (`de80b6b`), and `v2@49c90a6` release acceptance re-check).** Landed: fine-grained `ComposeDependencyTransaction` undo log (moves old `compose_slot_reads` entries, captures `slot_deps` only when `changed`, tracks added/removed `signal_handles`, records only newly inserted `layout_dirty_keys`/`removed_slot_keys`, stores `baseline_signal_ids` without cloning `Arc<StateSignal>`) preserving concurrent external pending writes; move-only `SlotTable` undo log (`SlotTarget` + `SlotUndo`) rolling back child push/truncate/reorder/prune, `remember`/`remember_handle`, `remember_on_forget`, `sweep_unused`, `movable_store`/`movable_frame`/`movable_ref`, `dirty`/`key`/`is_scope`, and `frame_no` with deferred `forget` extraction only on `commit_tx` (zero-alloc on clean frames); O(1) pending/batch sets, `FRAME_SUBSCRIBED`, `StateInner::version` + public `State`/`Reactive::update_cas` wired across `app/wheel.rs` and all 17 snapshot sites in `app/window_state.rs` (`update_reactive` remains `FnOnce` for API compatibility); per-arena epochs, conditional `mark_structure_changed`, conditional `prune_stale_child_links`; `NodeArena` feature sets (`position_callback_nodes`, `bring_into_view_nodes`, `registrar_nodes`) and dirty sets (`layout_dirty_nodes`, `dirty_nodes` + `propagate_dirty_up_parents`) replacing the 4 full-arena scans on common incremental frames with safe fallbacks; `Arc`/COW Fenwick `ItemHeightCache` with incremental `bit_ensure_len` growth, binary-search `IntervalList::locate`, cached `key_index`, interval-walking `data_sig` (O(intervals) for unkeyed intervals) + single-pass `build_keys_and_index` (single `locate` per visible item), decoupled `sticky_base` headers; `CachedStaggeredPlan` lane-assignment cache in `LazyStaggeredGrid` keyed by `(lanes, count, spacing, keys_sig, heights_rev)` with flat `cursors_after` prefix reuse via `assign_lanes_from_prefix` (0 lane work on stale-key prune); separate `place_deps` reverse table from measure-only `layout_deps` (with independent `rebuild_place_reverse_deps`, `LayoutTransaction` / `ComposeDependencyTransaction` rollback tracking, direct `consume_layout_pending` routing, and direct `replay_place_only_node` pass in `Composer::layout` skipping ancestor `measure` when only `place_dirty_keys` fires and alignment lines are unchanged); zero-clone `children.as_slice()` walk in `semantics_tree`; O(1) 128 MiB `CachingImageProvider` LRU, 64-entry / 16 MiB `SHADOW_MASK_CACHE`, 64-entry per-thread LRU `AUX_PARAGRAPH_CACHE` for `draw_text_field_aux_text`, `Paragraph::last_layout_width` + empty `placeholders` skip, 2-byte `paint_flags` extended across bits 10-15 (`BACKDROP_BLUR`, `MAIN_PASS`, `TEXT_FIELD`, `NO_FOCUS_RING`, `FOCUSABLE`, `CUSTOM_DRAW`) gating all 6 unconditional `modifier.elements()` scans in `render_pass1`, `ModulateAlpha` per-draw alpha modulation with safe `can_modulate_alpha_subtree` fallback, per-window `PAINT_REDRAW`/`VISUAL_EPOCH`, `after_draw` outside `sw.draw`.<br>**Still open**: post-content `materialize` arena rollback (`free_node_skip_collect` now finishes freeing/untracking all dead nodes before running `on_remove` via `run_cleanups`, closing the slot-leak and partial-drain bugs while keeping transaction rollback on `on_remove` panic); keyed `LazyList` `data_sig` still walks key closures (unless callers track a version token); full `PaintPlan` (per-node compiled draw list replacing the remaining `MAIN_PASS` element loop and `ModulateAlpha` paragraph support — `SkParagraph::paint` takes no external opacity override today) | `runtime/composer/{transactions,engine,slot_table,geometry_journal}.rs`, `runtime/{state,materialize}.rs`, `runtime/state/deps.rs`, `layout/node/arena.rs`, `layout/subcompose.rs`, `layout/lazy/*`, `app/{wheel,window_state}.rs`, `render/{paint,pass,wgpu,helpers,text_field}.rs`, `graphics/layer.rs`, `semantics/tree.rs` | M-L | Verified: targeted `--lib` 295/295 (6.57s) + `ui_date_picker_test`; prior full `--lib` 2878/2878 (`bbc618f`); probes: `LazyColumn` 1k/5k/10k scroll avg 102.2 / 108.5 / 133.0 us; `bottom_sheet_demo` 297 fps `raster=0`; `date_picker_demo` `latency=2` 261/298/300 fps, `latency=1` 297/286/292 fps; `fps::draw` `Font` cache eliminated 40-150 ms steady-state spikes |
| **Phase D: Long-term (opt-in, gated by Phase C data)** | D1: **Deferred (measured on `v2@c1bf255`, release).** `LayoutNode = 2096 B`, `HashMap<u64, (u64, Box<dyn Any>)> = 48 B` inline. At 1k/5k/10k flat slots (`rem=false`/`true`): `cold_c` 7.5/41.4/128.0 vs 7.8/48.8/120.4 ms (`rem4`: 8.8/62.2/177.3 ms), `skip_p50` 0.65/8.2/21.8 vs 0.56/6.7/28.2 ms, `leaf_p50` 0.66/11.1/21.8 vs 0.61/11.0/32.9 ms, `drop` 2.4/14.3/27.4 vs 3.1/14.8/40.9 ms, `noop` 0.1-0.2 us; nested 10x100/50x100/100x100 (`rem=false`/`true`): `cold_c` 6.6/33.5/71.5 vs 7.5/42.7/87.6 ms, `skip_p50` 0.27/1.60/10.59 vs 0.28/2.40/9.66 ms, `leaf_p50` 0.32/2.22/9.44 vs 0.32/2.73/6.56 ms, `idle_l` 0.0-0.1 us, `drop` 1.3/9.9/21.3 vs 2.0/9.7/28.4 ms; `flat_unskipped` 1.7/13.4/28.5 ms. Because virtualized 300 Hz apps keep steady `noop`/scroll cheap (`p50=0.87-1.53 ms`), defer full flat-arena `SlotTable` + RAII `ParamScope` rewrite; prefer narrow wins first — landed: nested `ctx.key` full-stack hash (`52e3707`), compact lazy `RememberedStore` (`Empty`/`Small(Vec<=8)`/`Map(Box<HashMap>)`, 32 B inline vs 48 B `HashMap`) + panic-safe `LazySlotTarget` deferring `self.path.clone()` until undo emission. Re-measured after `RememberedStore` + `LazySlotTarget` (release): flat 1k/5k/10k `rem=false` `cold_c` 6.7/34.8/98.4 ms, `skip_p50` 0.46/6.4/17.2 ms, `drop` 1.6/10.2/20.2 ms; `rem=true` `cold_c` 6.1/42.6/99.3 ms (`rem4`: 7.5/52.0/127.5 ms, -28% at 10k), `skip_p50` 0.52/4.2/15.5 ms (-45% at 10k), `drop` 1.9/12.1/20.0 ms (-51% at 10k); nested 10x100/50x100/100x100 `rem=false` `cold_c` 6.6/25.8/54.7 ms (-24% at 10k), `skip_p50` 0.16/1.29/6.17 ms (-42% at 10k), `drop` 1.1/7.8/19.0 ms; `rem=true` `cold_c` 5.2/31.1/70.5 ms (-20% at 10k), `skip_p50` 0.17/1.41/7.61 ms, `drop` 1.0/10.2/23.8 ms. Subsequently boxed cold `LayoutNode` fields (`transition`, `item_paint`, `cached_paragraph`), shrinking `size_of::<LayoutNode>()` from `2096 B` to `792 B` (`-62.2%`, driven mainly by `TransitionVisual::bounds_fx` `800 B` and `Option<Paragraph>` `264 B`). Release re-check: flat 1k/5k `rem=false` `cold_c` 5.2/31.3 ms, `cold_l` 0.86/4.75 ms, `skip_p50` 0.38/4.58 ms, `drop` 1.66/8.51 ms; `rem=true` `cold_c` 5.6/41.1 ms, `cold_l` 0.81/9.21 ms, `skip_p50` 0.38/5.56 ms, `drop` 1.38/12.1 ms Median 10k re-check (`v2@12d1f31`, 3 runs for cold/drop, 20 for skip; remaining sizes `Modifier = 80 B`, `RefCell<Option<Box<Paragraph>>> = 16 B`, `SelectionRegistrar = 8 B`, `FocusState = 3 B`, `Color = 4 B`): flat 10k `rem=false` `cold_c` 84.4 ms (-34% vs `8c2cc4b`), `cold_l` 15.8 ms (-36%), `skip_p50` 17.7 ms (-19%), `drop` 17.1 ms (-38%); flat 10k `rem=true` `cold_c` 102.8 ms (-15%), `cold_l` 17.2 ms (-22%), `skip_p50` 20.3 ms (-28%), `drop` 23.1 ms (-44%); nested 100x100 `rem=false` `cold_c` 56.5 ms (-21%), `cold_l` 12.6 ms (-28%), `skip_p50` 8.10 ms (-24%), `drop` 16.7 ms (-22%); nested 100x100 `rem=true` `cold_c` 70.0 ms (-20%), `cold_l` 14.9 ms (-40%), `skip_p50` 9.19 ms (-5%), `drop` 20.2 ms (-29%).<br>D2: (Landed: `NodeArena::arena_id` + `(composer_id, arena_id)` checks on `geometry_journal`, checked `LayoutHostSession` guard replacing raw `LAYOUT_HOST`, lazy `FlexBox` Phase 1 probes, boxed 4-slot `ConstraintProbeCache` / `measure_node_for_probe`, and conservative `relayoutBoundary` in `Composer::layout`.) Remaining: optional explicit `LayoutCtx` replacing TLS (`LAYOUT_HOST`, `INTRINSIC_PROBE`, `geometry_journal`).<br>D3: (Landed: explicit `PresentPolicy` in `render/wgpu.rs` with `WINIA_PRESENT_POLICY` and unconditional `WINIA_MAX_FRAME_LATENCY`.) Remaining: platform vsync (`DWM`/`PresentWait`, Wayland frame callback, Android Choreographer), async renderer init for normal windows, automatic battery/background downgrade, UI/Raster thread split, opt-in `RepaintBoundary` | `runtime/composer/*`, `layout/node/measure/*`, `layout/flexbox/*`, `render/wgpu.rs`, `app/*` | L | Each slice requires its own A/B benchmark win including p95/p99, power/latency telemetry, and pixel-parity tests before retiring the old path |

## 5. Acceptance metrics and risk guardrails

1. **Correctness gates** (every phase):
   - Differential tests comparing incremental paths against full recompute/remeasure where applicable.
   - Panic-injection tests verifying `pending_states` retention, geometry restoration, and
     `subcomposition_cache` survival.
   - Existing visual-regression / `ui_test` parity (especially `date_picker`, `lazy_grid`,
     `box_with_constraints`, `bottom_sheet`, `tab_row`, `text_field`).
2. **Performance gates** (release, `--features fps` only, never `debug-server`):
   - **300 Hz `date_picker_demo`**: keep sec 2-3 sustained 300/300 fps; cut sec 4 (`DateRangePicker`
     scroll) p95 below 3.33 ms and eliminate >15 ms post-startup spikes; cut `paint` p50 below
     0.82 ms baseline.
   - **Drag-resize probe**: `Surface::configure` at most once per rendered frame (0 when size is
     unchanged).
   - **Scaling probe (1k -> 10k lazy items)**: scroll frame time stays roughly constant instead of
     growing linearly with `total`.
   - **Shadow-heavy screen (`BottomSheet`/`NavigationDrawer`/`Snackbar`)**: 0 per-frame raster
     shadow allocations in steady state.
3. **Operational guardrails**:
   - Keep `geometry_snapshot_oracle` in tests/bench until Phase C1 lands and passes fuzz/panic runs.
   - 300 Hz `date_picker_demo` measured `latency=2` ahead of `1` (`251/282/288` fps, `paint p50 0.65-0.68 ms` vs `265/285/273` fps, `0.81-0.82 ms`); benchmark `desired_maximum_frame_latency` 1 vs 2 on 60 Hz displays too before
     changing the default from `wgpu`'s 2.
   - Never delete a fallback path (e.g. legacy materialize, full-tree dirty walk) until differential
     tests prove parity with the replacement.

## Close-out status (2026-12-23, `v2@be61352`)

Phase 0, A, B, and all planned Phase C slices (plus D1/D2/D3 measurements and narrow wins —
`RememberedStore`, `LazySlotTarget`, `LayoutNode` `2096 B -> 792 B`, `Modifier::paint_flags` `u32`,
and `PresentPolicy`) are landed and pushed on `v2`. Steady-state 300 Hz release probes hold
297-300 fps (`bottom_sheet_demo` `p50=0.53-0.65 ms`, `date_picker_demo` `p50=1.17-1.94 ms`,
`save_layer=0`, `para_layout=0`). Remaining items are intentionally deferred until a real workload
needs them: full flat-arena `SlotTable` rewrite (D1), 60 Hz display `PresentPolicy::LowLatency` vs
`Auto` check (D3), and occasional 4-8 ms `date_picker_demo` tail frames.

## 6. Recommended first PRs

1. **PR 1 (Phase A1 + A2)**: scheduler `min` deadline, strict `force_redraw` gate, `render_disabled`
   stop, coalesced `SurfaceResized`, `Occluded` recovery, trailing refresh-rate check.
2. **PR 2 (Phase A3 + A4 + A5)**: `BackgroundBrush` border fix, text clip parity, remove dead
   `_rich_paint_dy` and empty `register_modifier_deps_recursive`, bounded `save_layer`, identity
   `graphics_layer` skip, `find_node_by_id` no-clone, `LazyGrid`/`LazyStaggeredGrid` keys.
3. **PR 3 (Phase 0)**: lightweight counters so Phase B/C trade-offs are driven by release data
   rather than static estimates.

## 7. Open questions to resolve before Phase C/D

- **Content revision API for Lazy containers**: should `items` / `items_from` accept an explicit
  `content_key` / `version: u64`, or use `Arc::ptr_eq` on `Arc<Vec<T>>` (plus opt-in version)?
- **Color management**: is non-sRGB `Bgra8Unorm` with `color_space = None` intentional for winia,
  or should wide-gamut/HDR targets opt into explicit `ColorSpace`?
- **Power vs latency policy on laptops**: should `Mailbox` remain default on AC/300 Hz and fall
  back to `Fifo` / `FifoRelaxed` on battery or background windows?
- **Single-window vs multi-window `Device` lifetime**: track upstream `skia-safe` Graphite updates
  to confirm whether shared `Device` support arrives before investing in cross-window texture
  sharing.
