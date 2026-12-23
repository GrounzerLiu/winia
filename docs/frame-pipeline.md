# The frame: recomposition, layout, drawing

This page is the current map of one frame in winia: what each phase is allowed to do, how a frame
decides to skip or replay work, how frames are paced to the display refresh rate, and what the
phases cost on measured demos. Read it before changing anything that decides *when* work runs — a
`State` read, a layout cache, a scroll offset, a paint-time value, or swapchain pacing.

| if you are asking | read |
| --- | --- |
| why does my component recompose every frame? | [§2 Recomposition](#2-recomposition) and [§9 Traps](#9-traps-for-the-next-change) |
| why does layout run when nothing changed? | [§4 Layout](#4-layout) |
| why is a frame still expensive when nothing changed? | [§5 Drawing](#5-drawing) |
| why is scrolling below the panel refresh rate? | [§6 Frame pacing and presentation](#6-frame-pacing-and-presentation) |
| how do I measure any of this? | [§8 Measuring](#8-measuring-it) |
| what is the refactor design and plan? | [`frame-pipeline-refactor-plan.md`](frame-pipeline-refactor-plan.md) |

Unless noted otherwise, the latest measurements are from `examples/date_picker_demo.rs` — five
cards (including `DateRangePicker`), a `TextField`, and `LazyRow`/`LazyColumn` pickers — in a
1500x1500 physical window on an RTX 5060 Laptop GPU (Vulkan, 2560x1600 @ 300 Hz, 3.33 ms budget).
Older baseline comparisons (4-card demo, synthetic 300/900-row probes) are labelled explicitly.
Treat the numbers as ratios rather than constants: a dev build is roughly 3-4x slower than release.

## 1. One frame at a glance

```mermaid
---
title: one frame
---
%% See docs/frame-pipeline.md. The loop lives in PerWindow::recompose_layout_render
%% (winia/src/app/per_window/core.rs) and is paced by AppState (handlers.rs).
flowchart TB
    ev["input / animation / timer<br/>routed in handlers.rs"]
    st["State::set<br/>marks dependent scopes pending"]
    lbl["independent_label<br/>owned reader restarts in place"]
    pv["paint-only write<br/>Visual::set, caret, plain scroll offset"]
    inv["measure / place write<br/>layout_dirty_keys / place_dirty_keys"]
    rec["recompose_until_stable<br/>up to 16 passes/frame"]
    mat["materialize<br/>reuses LayoutNode arena by slot key"]
    lay{"Composer::layout<br/>fast path valid?"}
    orig{"origin-only move<br/>with clean root?"}
    skip["keep cached geometry"]
    pl["replay cached place only"]
    mp["journaled measure + place"]
    loop{"take_compose_after_layout?<br/>up to 8 extra rounds"}
    ovh["sync + layout overlays<br/>poll shared flights + focus"]
    drw["render_pass1<br/>cull, clip, paint nodes + overlays"]
    pres["Graphite submit + present<br/>prefer PresentMode::Mailbox"]
    ev --> st
    ev --> pv
    st --> lbl --> mat
    st --> rec --> mat --> lay
    inv --> lay
    lay -- "same constraints + origin" --> skip --> ovh
    lay -- "origin moved only" --> orig
    orig -- "yes" --> skip
    orig -- "no" --> mp
    lay -- "place-dirty only" --> pl --> ovh
    lay -- "invalid / measure-dirty" --> mp --> loop
    loop -- "yes" --> rec
    loop -- "no" --> ovh
    pv --> drw
    ovh --> drw --> pres
    mp -. "layout-time writes" .-> st
```

The per-frame loop lives in `PerWindow::recompose_layout_render`
(`winia/src/app/per_window/core.rs:1490-1772`), driven by `AppState` in
`winia/src/app/app_state/handlers.rs`.

All timings below come from `--features fps` **without** `--features debug-server`. Enabling
`debug-server` calls `debug::build_tree_json` in `after_draw` on every frame (see
[§8](#8-measuring-it)), adding roughly 4 ms on this demo — never measure frame cost with it on.

| phase | entry point | what makes it run | release cost (`date_picker_demo`) |
| --- | --- | --- | --- |
| compose | `recompose_until_stable` | a tracked compose `State` was written (or `independent_label` fast path) | 0.14-0.33 ms on outer scroll / anim frames (was 1.42-1.90 ms before scroll-offset unsubscription) |
| materialize | `Composer::materialize` | compose ran (index retained across skips when root claimed all nodes) | inside compose |
| layout | `Composer::layout` | compose ran, `layout_dirty_keys` / `place_dirty_keys` non-empty, constraints / direction changed, or origin moved with a dirty root | 0.00 ms on outer scroll / paint-only frames; 0.18-0.29 ms when outer compose ran; 0.39-1.73 ms on heavy startup / structural frames |
| overlays + flights | `sync_overlays`, `layout_overlays`, `poll_shared_flights` | every frame (overlay retain gated on `any_composed`) | small (~0.03-0.06 ms in prior `lazy_column_demo` probe) |
| paint | `render_pass1` (`winia/src/render/pass.rs`) | every drawn frame | p50 0.82 ms, p95 1.36 ms (warm, n=1257) |
| acquire | `surface.get_current_texture()` | every drawn frame | p50 0.03 ms, p95 0.07 ms with `Mailbox` (vs 2.21-4.66 ms stalls under 300 Hz `Fifo`) |
| submit | Graphite recording + `queue.submit` | every drawn frame | p50 0.48 ms, p95 0.85 ms |
| present | `queue.present` | every drawn frame | p50 0.16 ms, p95 0.49 ms |

Three distinct invalidation buckets drive the frame, and they are NOT interchangeable:

- a **composition write** (`State::set` / `Animating::set`) marks scopes that read that state
  during compose (or schedules an owned `independent_label` directly);
- a **measure / place write** (`DepMode::Measure` / `DepMode::Place`, or `Backchannel` read inside
  layout) dirties `layout_dirty_keys` or `place_dirty_keys` without forcing composition;
- a **paint-only write** (`Visual::set`, the caret `Arc<AtomicBool>`, plain `VerticalScroll` /
  `HorizontalScroll` offsets) calls `request_paint_redraw()` (or relies on input-driven
  `request_redraw()`) and changes nothing about composition or layout.

Putting a value in the wrong bucket is the single most expensive mistake in this area: a caret
blink read in composition cost 9.4 ms per frame before it moved to paint, and plain scroll offsets
subscribed by `Modifier::register_state_deps` cost 1.42-1.90 ms compose + 0.18-0.29 ms layout in
release on every wheel tick — pushing every outer scroll frame past the 3.33 ms 300 Hz budget.

## 2. Recomposition

```mermaid
---
title: a State write, and the scopes it schedules
---
%% See docs/frame-pipeline.md section 2.
flowchart LR
    subgraph compose["during compose"]
        read["State::get() / remember().get()"]
        reg["compose_slot_reads<br/>slot_key -> StateId"]
        rec["reconcile_compose_deps<br/>rebuilds reverse graph only when changed"]
    end
    write["State::set(id)"]
    sub["pending_states<br/>+ composer request epoch"]
    owned{"owned plain label<br/>(independent_label)?"}
    fast["re-run label reader only<br/>patch leaf text in place"]
    pass["recompose_until_stable<br/>walk from root, Skip clean scopes"]
    mat["materialize<br/>reuse nodes, keep index if all skipped"]
    read --> reg --> rec
    rec -. "slot_deps" .-> sub
    write --> sub --> owned
    owned -- "yes" --> fast --> mat
    owned -- "no" --> pass --> mat
```

A composable body is a **scope** entered through `ctx.start_restartable_group`. Every tracked
read inside it records `slot_key -> StateId` in `Composer::compose_slot_reads`. When compose ends,
`Composer::reconcile_compose_deps` (`winia/src/runtime/composer/engine.rs:1245-1288`) diffs only
the entered slots plus any residual `reads_by_slot`, and rebuilds the reverse map (`slot_deps`),
prunes signal subscriptions, and runs `debug_assert_dependency_graphs()` **only when `changed` is
true**. (Previously, any non-empty residual `reads_by_slot` set `changed = true` unconditionally,
forcing a reverse-graph rebuild and debug graph assertion on every outer scroll frame.)

Key properties of the current engine:

1. **A Skip is not free.** Unless a fast path applies, a dirty scope still walks from the root via
   `SlotTable::mark_dirty_path_scope`: ancestor lambdas re-run and clean children are visited and
   **Skipped** rather than re-executed.
2. **Per-composer request epoch and convergence cap.** Enqueuing a pending request bumps a
   per-composer epoch; a compose pass snapshots it before draining and acknowledges it only on
   commit, so a write landing mid-pass leaves a newer request pending.
   `PerWindow::recompose_until_stable` (`winia/src/app/per_window/core.rs:1368-1373`) caps
   convergence at `MAX_COMPOSE_PASSES_PER_FRAME = 16`; remaining requests stay queued for the next
   frame rather than spinning.
3. **Same-frame layout-to-compose convergence.** After `Composer::layout`,
   `recompose_layout_render` checks `take_compose_after_layout()` up to 8 extra rounds
   (`core.rs:1576-1585`). This lets a `LazyColumn` / `LazyRow` whose viewport grew fill its newly
   exposed area in the same frame instead of waiting a frame — gated on the explicit request, not
   on generic pending states (which anchors write on every scroll frame).
4. **Independent plain labels (`ComposeCtx::independent_label`).** A plain label whose reader owns
   its reads (`winia/src/runtime/composer/ctx.rs:568-595`) stages a `PendingLabel` committed into
   the runtime so writes to those states re-run only the label reader and patch the leaf text in
   place without restarting ancestors.
5. **Lazy list key stability.** `LazyList` (`winia/src/layout/lazy/list.rs:647-678, 1051-1066`)
   caches `keys` / `key_set` behind `Arc` via `remember_backchannel` keyed by `data_sig`, seeds
   `cache_ref.uniform` from `item_main_size` before frame-0 range calculation, and derives each
   visible item slot key from one loop-invariant `item_base = ctx.next_key()` plus
   `mix_key(item_base, item_key)` wrapped in `ctx.key(ik, ...)` so shifting the window skips
   unchanged items without shifting sibling `path_counters` (`[dup-key]`). `LazyGrid::shape_key`
   (`winia/src/layout/lazy/grid.rs:77-86`) folds `first` through the FNV prime and shift before
   `items`, preventing raw XOR cancellation (e.g. `0 ^ 4 == 7 ^ 3`) across span rechunking.
   Inside `ctx.key`, `key_override_stack` stores `(key_hash, entry_depth)` and `try_stable_base()`
   folds `SlotTable::relative_position(entry_depth)` (`winia/src/runtime/composer/slot_table.rs:514-530`,
   `engine.rs:630-650`) so outer sibling reorders remain invariant while skipped siblings inside
   a keyed item (e.g. `month_grid` rows on a Light-theme pass) cannot shift later descendant keys.
   `LazyList` sticky headers stay decoupled from `[start, end)` under a dedicated `sticky_base`
   namespace, and `ItemHeightCache` uses `Arc`/COW with a 1-indexed Fenwick tree and cached median.
6. **Slot lifetime sweep and runtime isolation (Phase B/C).** Entered slots sweep unused
   `remember` / `remember_on_forget` entries by `frame_no` and prune unvisited children in every
   `end_scope`. Subcompositions bridge inner `State` writes to the host slot and retain removed
   `Box<Composer>` instances until commit. `STRUCTURE_EPOCH` / `DIRTY_EPOCH` live on `NodeArena`,
   `PAINT_REDRAW` / `VISUAL_EPOCH` are scoped per window (with global `0` fallback), and
   `update_animations()` protects `UPDATE_IN_FLIGHT` / `IN_FLIGHT_STATE_IDS` with an RAII
   `UpdateGuard` `Drop` guard.

### What one pass costs (historical synthetic probe)

From the earlier probe (a `Column` of N `Text` rows with one `State` read inside a single
restartable group, written every 16 ms; times in ms):

| tree | walk (component bodies + plumbing) | materialize | dep reconcile | tail | total |
| --- | --- | --- | --- | --- | --- |
| 300 rows, dev | 5.2 | 0.3 | 1.5 | 0.25 | 7.2 |
| 300 rows, release | 0.8-1.2 | 0.12 | 0.09 | 0.10 | 1.1-1.4 |
| 900 rows, dev | 19-26 | 1.4-2.4 | 0.5 | 6.1 | 27-35 |
| 900 rows, release | 2.3-3.3 | 0.3-0.5 | 0.3 | 0.5 | 3.2-4.2 |

With raw leaves (`ctx.start_leaf`) instead of `Text` rows, 300 rows cost 0.32 ms in release
(~0.85 us/node of plumbing) and 2.4 ms in dev. Component bodies dominate root-restart passes;
see [`scoped-recomposition.md`](scoped-recomposition.md) and
[`retained-runtime-design.md`](retained-runtime-design.md) for the broader design trade-offs.

### The skip whitelist

A component parameter participates in skipping only if the build declares it with
`ctx.changed(&param)`. An undeclared parameter is not compared: a Clean slot skips past it and
silently keeps the old value. Conversely, a paint-only value must not be read or declared inside
composition, or every write schedules the scope that read it.

### Worked examples: paint-only values

1. **TextField caret blink.** Held as `Arc<AtomicBool>` (`ctx.remember(|| Arc::new(AtomicBool::new(true))).get()`),
   stored on `NodeDesc::cursor_visible_visual` (copied on skip) and `LayoutNode::cursor_visible_visual`
   (deliberately not cleared by the materialize reset). `render_pass1` loads it at paint time, and
   the blink timer calls `request_paint_redraw()`. Result on the 4-card demo: idle recomposition
   23/28 frames -> 0; compose 9.4 ms -> 0.8 ms (dev).
2. **Plain scroll offsets (`VerticalScroll` / `HorizontalScroll`).**
`Modifier::register_state_deps` (`winia/src/modifier/query.rs:974-984`) intentionally omits
   `state.offset`: `render_pass1` (`winia/src/render/pass.rs:715, 724`) and `semantics_tree`
   (`winia/src/semantics/tree.rs:80`) read it directly at paint/export time, while `LazyList` and
   `Scrollbar` subscribe inside their own `build`. Programmatic writes in
`ScrollState::scroll_by` and `ScrollState::scroll_to` (`winia/src/scroll/state.rs:160, 240`)
   call `request_paint_redraw()` so a repaint still runs when no compose scope subscribes.
   `register_modifier_deps_recursive` (`winia/src/runtime/composer/engine.rs:2903-2911`) also
   iterates child indices instead of cloning child `Vec`s. Result on release outer wheel frames
   (`date_picker_demo`): compose 1.42-1.90 ms -> 0.14-0.33 ms, layout 0.18-0.29 ms -> 0.00 ms.
   (This supersedes the earlier Dec 11 revert `0ca17ce` / `cb1b2a6`, which happened while caret
   blink still forced per-frame composition and before `plain_scroll_offset_stays_paint_only_and_wakes_redraw`
   replaced `test_modifier_scroll_dep_registered`.)

## 3. Materialize

`Composer::materialize` turns the slot tree into the `LayoutNode` arena. Nodes are reused by
stable slot key (with allocation identity validation), removed nodes run `on_remove`, and entered
descriptors (`NodeDesc`) patch the node. An all-skipped tree keeps its reuse index across composes
without requiring a layout pass in between: if a single descriptor claims the existing root and
the distinct claimed count equals the index size, the map is moved past removal and republished
after commit without a refill walk.

Because a Skipped group does not re-run its body, a descriptor is only re-applied on Enter frames.
Any handle that must survive a Skip (a draw handle, caret visual, registrar) is either copied on
the skip path in `slot_table.rs` or deliberately preserved by the reset in `materialize.rs`.

## 4. Layout

```mermaid
---
title: when layout can be skipped
---
%% See docs/frame-pipeline.md section 4. Checks run before opening the layout
%% transaction, so a panic cannot lose the invalidations it would roll back.
flowchart TB
    ent["Composer::layout(constraints)"]
    v1{"layout_valid,<br/>no rootless stale reads,<br/>direction current?"}
    v2{"no pending layout_deps,<br/>layout_dirty_keys & place_dirty_keys empty,<br/>same constraints?"}
    v3{"same screen_origin?"}
    v4{"clean root & no pending<br/>label / removed / scroll work?"}
    v5{"node clean, same constraints,<br/>only place_dirty?"}
    done["return: paint-only frame"]
    reuse["origin-only reuse<br/>update last_layout_origin"]
    pl["replay cached place recipe"]
    run["open journaled transaction<br/>(geometry, scroll limits, allocs,<br/>child links, lazy layout_deps)<br/>measure + place"]
    ent --> v1
    v1 -- "no" --> run
    v1 -- "yes" --> v2
    v2 -- "no" --> v5
    v5 -- "yes" --> pl
    v5 -- "no" --> run
    v2 -- "yes" --> v3
    v3 -- "yes" --> done
    v3 -- "no" --> v4
    v4 -- "yes" --> reuse
    v4 -- "no" --> run
```

`Composer::layout(constraints)` (`winia/src/runtime/composer/engine.rs:1847-2233`) separates
measurement and placement reads with `DepMode::Measure` and `DepMode::Place`
(`winia/src/runtime/state/deps.rs` / `DepMode` enum):

- **Measure reads** populate `layout_slot_reads` / `layout_deps`; a change marks `layout_dirty_keys`.
- **Placement reads** populate `place_slot_reads` (`engine.rs:129`); a state read only by `place`
  classifies as place-dirty (`place_dirty_keys`), so when the node is clean and its constraints
  match, `measure_node` replays `place` from its cached placement recipe without re-measuring.
- **Built-in placement writes** go through `layout::node::apply_placement`. Flex measurement skips
  the weighted second pass and `allocated_main` allocation when no child has weight.

### Fast path and origin-only reuse

Before opening a layout transaction or consuming pending invalidations, `Composer::layout` checks
whether the last pass can be reused (`engine.rs:1863-1910`):

| condition | why it is required |
| --- | --- |
| `layout_valid` is true (last pass completed and nothing composed since) | compose can add, remove, or re-parameterize nodes |
| `!rootless_with_stale_reads` | a rootless tree holding stale layout/place reads must clear them |
| `root_direction_is_current` | a cached measurement produced under another `LayoutDirection` is invalid |
| no pending id in `layout_deps` | a measure-time `State` moved |
| `layout_dirty_keys` and `place_dirty_keys` are empty | no scroll, flight, placement, or explicit invalidation is owed |
| same `Constraints` | a resize re-measures |
| same `screen_origin` (or origin-only reuse with clean root and no pending labels / removed slots / bring-into-view) | position callbacks report window coordinates |

Two ordering constraints are load-bearing:

- the guard runs **before** opening the layout transaction and **before** consuming pending
  invalidations, so a panic mid-measure cannot drop the retry;
- a panic or early exit leaves `layout_valid == false`, so the next frame measures again.

### Journaled layout transactions

`LayoutTransaction` (`winia/src/runtime/composer/transactions.rs`) no longer clones the full
arena geometry, scroll-limit scan, or free lists up front. Instead, first-write pre-images are
recorded in `geometry_journal` (`winia/src/runtime/composer/geometry_journal.rs`) and undo logs:
geometry (`record_geometry_preimage`), scroll limits (`record_scroll_limit_preimage`, restored via
raw backchannel write), arena/policy free-list mutations (`AllocationOp`), parent child links, and
`place_slot_reads_undo`. `layout_deps` is copied lazily via `capture_layout_deps` only when the
pass actually rebuilds the reverse layout table. See
[`retained-runtime-design.md`](retained-runtime-design.md) for the full rollback and oracle
design (the old whole-tree snapshot survives only behind `geometry_snapshot_oracle` in tests/bench).

## 5. Drawing

`render::render` / `render_pass1` (`winia/src/render/pass.rs`) walks the arena and paints into a
Skia Graphite canvas backed by `wgpu`:

1. **Cull.** Each node box is checked against `canvas.local_clip_bounds()` with `CULL_MARGIN = 128.0`
   (`pass.rs:261-270`, covering elevation shadows and focus rings). Out-of-clip subtrees return
   immediately. (On the earlier 4-card demo this cut 2994 nodes down to 435.)
2. **Clip, scroll translate, and background.** Scroll containers read `state.offset.get()` at
   paint time (`pass.rs:715, 724`), clip to the container (`clip_scrollable_vertical` preserves
   cross-axis elevation slack), and translate by `-offset`.
3. **Content and custom draws.** `draw_node` / `draw_wrap_node`, text (`Paragraph::paint`),
   icons, images, and `TextField` caret.
4. **Children and effects.** Borders, shadows (`draw_shadow_layer`), focus rings, and ripples.
5. **Overlays.** Rendered on top by `render_overlays`, each from its own `Composer`.

### Paint-only frames

A frame with no compose and no layout still has to draw. `request_paint_redraw()` (drained by
`AppState` in `winia/src/app/app_state/handlers.rs:640`) turns a draw-layer write — `Visual::set`,
caret blink, or programmatic `ScrollState::scroll_by` / `scroll_to` — into a redraw request.

### What has been ruled out

Caching a subtree as a Skia `Picture` and replaying it was measured and rejected: on a 1400-node
probe (rounded rects + text), recording cost 3.18 ms/frame and replay 2.83 ms/frame (~11%),
because Graphite still walks the picture ops to emit GPU commands. Real frames paint ~0.82 ms
median in release (~2 us/node), so further wins must come from painting fewer nodes or cutting
submit work, not caching the same ops.

## 6. Frame pacing and presentation

Winia derives `frame_interval` from the window monitor refresh rate (`current_monitor()` ->
`current_video_mode()` -> `refresh_rate_millihertz()`, falling back to 16 ms only when unknown;
`winia/src/app/app_state/helpers.rs:230-237` and `refresh_frame_interval` in `core.rs:598-622`).
On Windows, `winit-win32` already uses `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`, so low frame rates
were caused by pacing logic and swapchain blocking rather than a 15.6 ms OS timer.

### Phase-locked animation scheduling

`FrameClock::next_frame_deadline` (`winia/src/app.rs:376, 391`) phase-locks animation and redraw
throttling in `winia/src/app/app_state/handlers.rs:384-408, 1751-1884`:

- On each rendered frame, `next_due = prev + frame_interval` when `now.duration_since(prev) <
  frame_interval`, preventing ~0.4 ms OS wakeup overshoot from drifting a 300 Hz loop down to
  ~265 fps (`avg gap=3.77 ms`). If a stall falls behind by a full frame or more, `next_due` resets
  to `now + frame_interval` so the loop does not burst catch-up frames.
- Post-render animation continuation checks `after >= due` instead of calling `request_redraw()`
  unconditionally. Previously, unconditional requests collided with the frame-start throttle and
  triggered hundreds of `[pace] skip` double-waits (295 skips in 3.6 s, halving 300 Hz output to
  114-155 fps).
- When animations stop (`was_animating` -> idle), `next_frame_deadline` resets to `None` and a
  final frame is forced.

### Swapchain present mode

`GpuSurface::from_surface_cancellable` (`winia/src/render/wgpu.rs:576-582`) selects
`wgpu::PresentMode::Mailbox` over the default `Fifo` when the adapter offers it. On a 300 Hz
Windows Vulkan swapchain (RTX 5060 Laptop GPU, `modes=[Fifo, FifoRelaxed, Mailbox, Immediate]`),
`Fifo` stalled `get_current_texture()` for 2.21-4.66 ms under scroll load, while `Mailbox` kept
acquire tear-free and non-blocking (p50 0.03 ms, p95 0.07 ms) without `Immediate` tearing.

| mode (identical 300 Hz wheel stream, release) | per-second fps (4 s) | acquire p50 / p95 (last 250 frames) |
| --- | --- | --- |
| `Fifo` | 244 / 240 / 217 / 216 | 0.03 / 0.06 ms (up to 2.21-4.66 ms under contention) |
| `Mailbox` | 233 / **300 / 299** / 208 | 0.03 / 0.06 ms |
| `Immediate` | 275 / 299 / 301 / 277 | 0.02 / 0.05 ms |

Use `PresentPolicy` (`WINIA_PRESENT_POLICY=auto|low-latency|power-save|mailbox|fifo|fifo-relaxed`)
to override swapchain presentation explicitly; `Auto` keeps `Mailbox`-over-`Fifo` and `wgpu`'s
default `desired_maximum_frame_latency` of `2`, while `LowLatency` defaults queue depth to `1`.
`WINIA_MAX_FRAME_LATENCY` overrides queue depth on all builds. On `date_picker_demo` (release, 1000x1000,
300 Hz background wheel stream), both `1` and `2` sustained near-300 fps steady scroll:
`latency=2` hit 261 / 298 / 300 fps (`p50=1.60-1.78 ms`, `p95=2.50-2.75 ms`, `paint=0.56-0.59 ms`),
while `latency=1` hit 297 / 286 / 292 fps (`p50=1.55-1.88 ms`, `p95=2.52-2.86 ms`, `paint=0.61-0.69 ms`).
60 Hz comparison remains open.

## 7. Where the time goes today

Latest release `date_picker_demo` (`--features fps`, 5 cards incl. `DateRangePicker`, 1500x1500,
RTX 5060 Vulkan @ 300 Hz):

| scenario | result |
| --- | --- |
| startup + initial scroll (sec 1) | 242 fps (`p50=2.52 ms`, `p95=6.33 ms`, `max=26.52 ms`) |
| sustained 300 Hz outer scroll (sec 2-3) | **300 / 300 fps** (`p50=1.77-1.79 ms`, `p95=2.73-2.87 ms`, `p99=3.10-3.11 ms`) |
| jump to bottom + `DateRangePicker` scroll (sec 4) | 255 fps (`p50=2.39 ms`, `p95=5.45 ms`, `max=14.54 ms`) |
| warm `draw` split (n=1257) | `acquire` 0.03 / 0.07, `paint` 0.82 / 1.36, `submit` 0.48 / 0.85, `present` 0.16 / 0.49, `total` 1.53 / 2.61 ms (p50 / p95) |

Post-Phase-C probes on `v2` (`--features fps`, 1000x1000 background wheel / resize, RTX 5060):

| probe | result |
| --- | --- |
| `date_picker_demo` `latency=2` (steady sec 2-4) | 261 / 298 / 300 fps (`p50=1.60-1.78 ms`, `p95=2.50-2.75 ms`, `raster=0`, `cache_clone=0`, `key_rebuild=0` in steady scroll; `para_layout=0` in sec 4) |
| `date_picker_demo` `latency=1` (steady sec 2-4) | 297 / 286 / 292 fps (`p50=1.55-1.88 ms`, `p95=2.52-2.86 ms`, `max=5.60-13.68 ms`) |
| `bottom_sheet_demo` (steady sec 2-3) | 297 / 297 fps (`p50=0.94-1.01 ms`, `p95=1.41-1.53 ms`, `raster=0`, `para_layout=0`) |
| `date_picker_demo` drag-resize (50 `SetWindowPos`, 10 unchanged) | 38 rendered frames, `cfg=36` (<= 1 configure/frame, 0 on unchanged size) |
| `LazyColumn` scroll scaling (release CPU, 120 steps) | `1k`: 102.2 us avg (p50 87.9, p95 166.4); `5k`: 108.5 us avg (p50 100.8, p95 167.1); `10k`: 133.0 us avg (p50 122.3, p95 220.6) |

Follow-up acceptance re-check on `v2@49c90a6` (release `--features fps`, RTX 5060, hidden-window background `WM_MOUSEWHEEL` / `SetWindowPos`):

| probe | result |
| --- | --- |
| `date_picker_demo` `latency=2` (300 Hz wheel, sec 2-4) | 251 / 282 / 288 fps (`p50=1.93-2.01 ms`, `p95=3.17-3.40 ms`, `max=5.30-14.07 ms`, `paint=0.65-0.68/1.07-1.11 ms`, `raster=0`, `unbounded=0`, `para_layout=0`, `cache_clone=0`, `key_rebuild=0`, `save_layer=8/frame` of `576 px^2`) |
| `date_picker_demo` `latency=1` (300 Hz wheel, sec 2-4) | 265 / 285 / 273 fps (`p50=2.14-2.47 ms`, `p95=2.85-3.78 ms`, `paint=0.81-0.82/1.19-1.22 ms`, `raster=0`, `unbounded=0`, 1 outlier `max=94.79 ms` where `[draw-spike]` was `16.11 ms` vs `draw=93.87 ms`) |
| `bottom_sheet_demo` (300 Hz wheel, sec 2-4) | 283 / 297 / 299 fps (`p50=1.03-1.13 ms`, `p95=1.45-1.56 ms`, `paint=0.32-0.34/0.55-0.64 ms`, `raster=0`, `unbounded=0`, `para_layout=0`) |
| `date_picker_demo` drag-resize (50 `SetWindowPos`, 10 unchanged) | 27 + 28 rendered frames (`cfg=26`, `cfg=25`, `<=1` configure/frame; 0 on unchanged size) |
| `LazyColumn` scroll scaling (release CPU, 120 steps) | `1k`: 110.5 us avg (p50 104.0, p95 146.6); `5k`: 115.3 us avg (p50 105.4, p95 163.3); `10k`: 146.6 us avg (p50 121.7, p95 231.5) |

Follow-up finding: the steady `save_layer=8/frame` (`area=576 px^2`, i.e., `24x24`) on `date_picker_demo` came from SVG icon tinting via `save_layer` + `color_filter` in `winia/src/render/paint.rs:1129`, not from shadow or graphics layers; `raster=0` and `unbounded=0` held across all three windows.

After adding the bounded `TINTED_SVG_CACHE` (128 entries / 4 MiB / `<=256 px` axis-aligned transforms, keyed by monotonic `DecodedIcon::Svg::id`, device pixel size, and `ColorFilter`, with `alpha` applied on the outer draw paint):

| probe | result |
| --- | --- |
| `date_picker_demo` `latency=2` (300 Hz wheel, sec 2-4) | 238 / 287 / 294 fps (`p50=1.58-1.65 ms`, `p95=2.26-2.47 ms`, `paint=0.55-0.57/0.85-0.93 ms`, `sub=0.29-0.33/0.43-0.49 ms`, `save_layer=0`, `area=0`, `raster=0` in steady sec 3-4) |
| `date_picker_demo` `latency=1` (300 Hz wheel, sec 2-4) | 250 / 298 / 296 fps (`p50=1.42-1.51 ms`, `p95=2.37-2.52 ms`, `max=7.63-9.98 ms` in sec 3-4, `paint=0.47-0.54/0.93-0.97 ms`, `sub=0.23-0.25/0.45-0.53 ms`, `save_layer=0`, `area=0`, `raster=0` in steady sec 3-4) |
| `bottom_sheet_demo` (300 Hz wheel, sec 2-4) | 294 / 295 / 299 fps (`p50=0.93-0.97 ms`, `p95=1.34-1.51 ms`, `paint=0.30-0.33/0.50-0.53 ms`, `sub=0.26-0.28/0.43-0.54 ms`, `save_layer=3/frame` down from `5/frame`, `area=400 px^2/layer`, `raster=0`) |

Note: eliminating the 8 per-frame SVG `save_layer` passes cut Graphite `submit` p50 roughly in half (`0.55-0.75 ms` down to `0.25-0.33 ms`) and dropped `date_picker_demo` `p95` well below the `3.33 ms` 300 Hz budget (`2.26-2.52 ms`). With `save_layer=0`, `latency=1` edged ahead of `latency=2` on 300 Hz (`298/296` vs `287/294` fps, `p50=1.42-1.47` vs `1.58-1.65 ms`); 60 Hz measurement is still required before changing the default from `wgpu` `2`.

Follow-up finding on `bottom_sheet_demo`: the remaining `save_layer=3/frame` (`area=400 px^2`, i.e., `20x20`) came from collapsed `Checkbox` SVG glyphs (`CHECKBOX_SIZE = 20.0`) whose `graphics_layer` had `scale_x == 0.0` / `scale_y == 0.0` (1 dash on the checked row, 2 glyphs on the unchecked row), which bypassed `TINTED_SVG_CACHE` and fell through to `draw_svg_dom_uncached`. Skipping zero-scale shadowless `graphics_layer` subtrees in `render/pass.rs` (restoring `tf_layered`/`tf_saved`) and degenerate zero-scale CTM draws in `draw_svg_dom` eliminates all steady `save_layer` calls:

| probe | result |
| --- | --- |
| `bottom_sheet_demo` (300 Hz wheel, sec 2-4) | 247 / 298 / 298 fps (`p50=0.85-0.90 ms`, `p95=1.26-1.38 ms`, `max=7.28-9.47 ms` in sec 3-4, `paint=0.25-0.27/0.46-0.49 ms`, `sub=0.26/0.41-0.46 ms`, `save_layer=0`, `area=0`, `raster=0`; 1 early sec-2 outlier `157.11 ms` with `submit=133.04 ms`) |
| `date_picker_demo` `latency=1` (300 Hz wheel, sec 2-4) | 266 / 298 / 299 fps (`p50=1.63-1.65 ms`, `p95=2.41-2.49 ms`, `max=4.66-6.93 ms`, `paint=0.58-0.62/0.88-0.95 ms`, `sub=0.28-0.33/0.44-0.49 ms`, `save_layer=0`, `area=0`, `raster=0` in steady sec 3-4) |

Post-D2 regression check on `v2@a7be453` (after `6a5c7da` checked `geometry_journal` / `LayoutHostSession`, `a15d6a2` `ConstraintProbeCache` / lazy `FlexBox` probes, and `dc4507e` conservative `relayoutBoundary`; release `--features fps`, RTX 5060 300 Hz, 1381 wheel events):

| probe | result |
| --- | --- |
| `date_picker_demo` `latency=2` (steady sec 3-5) | 299 / 300 / 292 fps (`p50=1.32-1.53 ms`, `p95=2.15-2.49 ms`, `p99=2.48-3.14 ms`, `max=2.80-4.10 ms`; sec 2 startup outlier `max=63.91 ms`, 223 fps) |
| `date_picker_demo` `latency=1` (steady sec 3-5) | 298 / 299 / 296 fps (`p50=1.31-1.42 ms`, `p95=2.18-2.25 ms`, `p99=2.40-2.76 ms`, `max=3.24-9.47 ms`) |
| `bottom_sheet_demo` `latency=2` (steady sec 2-5) | 298 / 298 / 300 / 299 fps (`p50=0.87-0.93 ms`, `p95=1.38-1.51 ms`, `p99=1.68-1.88 ms`, `max=2.82-8.51 ms`) |

No regression across any D2 slice; `date_picker_demo` steady-state `p50` (`1.31-1.53 ms` vs `1.63-1.65 ms`) and `p95` (`2.15-2.49 ms` vs `2.41-2.49 ms`) remained tightly inside the `3.33 ms` 300 Hz budget.

Post-slimming regression check on `v2@12d1f31` (after `52e3707` nested `ctx.key` full-stack hash, `1c307c1` `RememberedStore` + `LazySlotTarget`, and `cdc22b0` `LayoutNode` `2096 B -> 792 B`; release `--features fps`, RTX 5060 300 Hz, 1381 wheel events):

| probe | result |
| --- | --- |
| `date_picker_demo` `latency=2` (steady sec 3-5) | 297 / 300 / 299 fps (`p50=1.77-1.89 ms`, `p95=2.70-2.92 ms`, `p99=3.10-3.25 ms`, `max=4.24-7.86 ms`, `save_layer=0`, `para_layout=0`, `cache_clone=0`, `key_rebuild=0`, `paint=0.82-0.84/1.32-1.39 ms`, `sub=0.32-0.34/0.51-0.55 ms`, `pres=0.16-0.17/0.29-0.32 ms`) |
| `date_picker_demo` `latency=1` (steady sec 3-5) | 298 / 299 / 298 fps (`p50=1.71-1.81 ms`, `p95=2.54-2.76 ms`, `p99=3.24-3.43 ms`, `max=5.80-8.39 ms`, `save_layer=0`, `para_layout=0`, `cache_clone=0`, `key_rebuild=0`, `paint=0.83-0.85/1.23-1.34 ms`, `sub=0.31-0.33/0.46-0.51 ms`, `pres=0.16-0.17/0.29-0.35 ms`) |
| `bottom_sheet_demo` `latency=2` (steady sec 2-5) | 283 / 298 / 300 / 298 fps (`p50=0.85-0.89 ms`, `p95=1.21-1.31 ms`, `p99=1.32-1.54 ms`, `max=2.67-9.25 ms`; sec 2 `16.09 ms` draw spike; `save_layer=0`, `para_layout=0`, `paint=0.33-0.36/0.53-0.60 ms`, `sub=0.25-0.27/0.39-0.42 ms`, `pres=0.17/0.26-0.34 ms`) |

Both demos sustained 298-300 fps steady scroll inside the `3.33 ms` budget with `save_layer=0` and `para_layout=0`. Note: `date_picker_demo` still logged `mod_scan=163k-173k/s` (~550 scans/frame), indicating the remaining `MAIN_PASS` modifier loop is the main uncached paint-side CPU work.

After widening `Modifier::paint_flags` from `u16` to `u32` (still `80 B` inline) to gate `is_visible()`, `item_animation_host()`, `clip_scrollable_vertical()`, and `text_transform()` (`PAINT_FLAG_HAS_VISIBLE`, `PAINT_FLAG_ITEM_HOST`, `PAINT_FLAG_CLIP_SCROLLABLE`, `PAINT_FLAG_TEXT_PAINT`), and reusing `last_ripple_shape_idx` / `last_focus_shape_idx` from the `MAIN_PASS` loop instead of reverse-scanning in `draw_ripple` and focus-ring painting (release `--features fps`, RTX 5060 300 Hz, 1381 wheel events):

| probe | result |
| --- | --- |
| `bottom_sheet_demo` `latency=2` (steady sec 2-5) | 297 / 298 / 300 / 300 fps (`p50=0.53-0.65 ms`, `p95=1.00-1.17 ms`, `p99=1.14-1.36 ms`, `max=1.28-12.37 ms`, `mod_scan=33/frame`, `paint=0.18-0.20/0.37-0.52 ms` vs `0.33-0.36 ms`, `sub=0.18-0.20/0.32-0.39 ms`, `pres=0.12-0.15/0.21-0.40 ms`) |
| `date_picker_demo` `latency=2` (idle re-check, steady sec 3-5) | 299 / 296 / 300 fps (`p50=1.17-1.92 ms`, `p95=2.03-2.86 ms`, `p99=2.48-3.57 ms`, `max=4.00-7.58 ms`, `mod_scan=408/frame`, `paint=0.44-0.69/0.69-1.06 ms`, `sub=0.25-0.41/0.45-0.63 ms`, `pres=0.13-0.22/0.24-0.49 ms`) |
| `date_picker_demo` `latency=1` (idle re-check, steady sec 3-5) | 298 / 294 / 298 fps (`p50=1.58-1.94 ms`, `p95=2.69-3.15 ms`, `p99=3.64-4.12 ms`, `max=4.40-7.24 ms`, `mod_scan=408/frame`, `paint=0.55-0.63/0.94-1.20 ms`, `sub=0.31-0.39/0.57-0.71 ms`, `pres=0.17-0.21/0.35-0.52 ms`; earlier run hit `p50=1.21-1.56 ms`, `paint=0.44-0.53 ms`) |

The uncounted per-node scans (`is_visible`, `item_animation_host`, `text_transform`) and reverse ripple/focus shape lookups are now gated or O(1), cutting `bottom_sheet_demo` steady `paint` by ~44% (`0.33-0.36 -> 0.18-0.20 ms`) and `p50` by ~30% (`0.85-0.89 -> 0.53-0.65 ms`) at identical `mod_scan=33/frame`. The 4 counted `note_modifier_scan()` sites (`SHADOW`, `MAIN_PASS`, `INNER_SHADOW`, `RIPPLE`) were unchanged; the `date_picker_demo` counted delta (`549-572 -> 408/frame`) reflects sample/state differences rather than removing those sites.

Note on the 1-second `fps` overlay spikes: `[draw-spike]` and `[fps-draw-spike]` pinpointed the
40-150 ms steady-state `paint` spikes to `winia/src/fps.rs::draw` calling
`FontMgr::default().legacy_make_typeface` on every FPS label change (and holding `STATE` across
stderr logging). Caching `Font` by device pixel size and moving `eprintln!` outside the mutex
eliminated those spikes on `latency=1` and `bottom_sheet_demo` (`max=5.60-13.68 ms`); redirected
PowerShell stderr I/O or first-run DirectWrite glyph shaping can still produce an occasional
single ~45 ms outlier.

Dev builds spend 4.8-6.6 ms in `draw` alone (`paint` 1.43-2.15 ms, `submit` 2.51-3.60 ms,
`present` 0.18-1.56 ms), which physically cannot hit 300 Hz. Judge smoothness in `--release`.

## 8. Measuring it

Measure frame cost with `fps` and **without** `debug-server`:

```
cargo build --release -p winia --example date_picker_demo --features fps
WINIA_FPS_TRACE=1 WINIA_FPS_LOG=1 target/release/examples/date_picker_demo
```

`--features debug-server` rebuilds the whole tree as JSON on every frame (`debug::build_tree_json`
in `winia/src/app/app_state/handlers.rs:1790`, ~4 ms per frame on this demo). Use it for
inspection and capture, never for frame timing.

| switch | what it prints | feature gate |
| --- | --- | --- |
| `WINIA_FPS_TRACE=1` | `[draw] acquire= paint= submit= present= total=` (always with `fps`); `[frame] total= compose= layout= draw=` (via `debug_log!`, requires `debug-server` too) | `fps` (+ `debug-server` for `[frame]`) |
| `WINIA_FPS_LOG=1` | one `[fps]` line per second with `p50/p95/p99/max`, plus `>=16 ms` `[spike]` and `[draw-spike]` phase breakdowns | `fps` |
| `WINIA_FRAME_STATS=1` | one `[stats]` line per second (`save_layer`, `unbounded`, `area`, `raster`, `para_layout`, `mod_scan`, `cfg`, `cf`, `wait_until`, `anim_tick`, `cache_clone`, `key_rebuild`, and `acq/paint/sub/pres` p50/p95) | `fps` |
| `WINIA_PRESENT_POLICY` | swapchain mode policy: `auto`, `low-latency`, `power-save`, `mailbox`, `fifo`, `fifo-relaxed` (default `auto`: prefer `Mailbox`, latency 2) | always |
| `WINIA_MAX_FRAME_LATENCY` | override `desired_maximum_frame_latency` (positive integer; overrides policy default) | always |
| `WINIA_RECOMPOSE_TRACE=1` | `[recompose] pending= needs= -> COMPOSE/SKIP` and triggering states | `debug-server` |

The debug stdin (`r` captures the last committed frame, `save <path>` writes PNG, `px x y` reads
one pixel) re-publishes the last frame rather than forcing a render. Verify paint-only updates by
frame count or paint-side logging. At startup, check the `[wgpu] adapter` line (`debug-server`):
if `device_type` is not `DiscreteGpu`, numbers reflect software/integrated rendering.

## 9. Traps for the next change

- **A value read in composition is a value that recomposes.** If it changes faster than the
  component content (caret blink, hover, plain scroll offset), keep it off composition: put it in
  a paint-layer handle plus `request_paint_redraw()`.
- **Declare every parameter with `ctx.changed`**, or a Skipped group silently keeps the old value.
- **Separate measure reads from place reads.** Do not read layout-time values in composition; use
  `Backchannel` for layout write-backs that should not recompose.
- **Any geometry invalidation outside compose must clear `layout_valid` or dirty the right key
  set** (`layout_dirty_keys` for measure, `place_dirty_keys` for place).
- **Use `layout::node::apply_placement` and journaled pre-images** when mutating arena geometry,
  scroll limits, or free lists inside layout so rollback remains exact.
- **The skip path does not re-run build bodies.** Handles that must outlive a Skip must be copied
  on the skip path or preserved by the materialize reset.
- **In `LazyList` / `LazyGrid`, keep slot keys loop-invariant and collision-free.** Hoist
  `item_base` out of item loops, isolate items in `ctx.key(ik, ...)`, and mix every field through
  the FNV prime before XOR-ing the next (never raw-XOR `first ^ items`).
- **Do not re-introduce unconditional `request_redraw()` or `last_render_time + interval` in the
  animation loop**, or you re-create the double-wait halving and wakeup drift.
- **Measure before optimizing paint**, and measure in `--release` without `debug-server`.
