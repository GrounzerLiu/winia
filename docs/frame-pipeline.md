# The frame: recomposition, layout, drawing

This page is the map of one frame in winia: what each phase is allowed to do, how a frame
decides to skip a phase, and what the phases cost on a measured demo. Read it before changing
anything that decides *when* work runs — a `State` read, a layout cache, a paint-time value.

| if you are asking | read |
| --- | --- |
| why does my component recompose every frame? | [§2 Recomposition](#2-recomposition) and [§8 Traps](#8-traps-for-the-next-change) |
| why does layout run when nothing changed? | [§4 Layout](#4-layout) |
| why is a frame still expensive when nothing changed? | [§5 Drawing](#5-drawing) |
| how do I measure any of this? | [§7 Measuring](#7-measuring-it) |

Everything below is measured on `examples/date_picker_demo.rs` — four cards, one TextField, two
date pickers — in a 1500x1500 window on an RTX 5060 (Vulkan). Treat the numbers as ratios, not
as constants: a dev build is roughly three times slower than a release build for the same work.

## 1. One frame at a glance

```mermaid
---
title: one frame
---
%% See docs/frame-pipeline.md. The loop lives in PerWindow::recompose_layout_render.
flowchart TB
    ev["input event<br/>pointer / key / wheel"]
    st["State::set<br/>schedules every scope that read it"]
    pv["paint-only write<br/>Visual::set, caret blink, hover"]
    inv["layout invalidation<br/>a state that measure read"]
    rec["Composer::recompose<br/>pending scopes, repeated until stable"]
    mat["materialize<br/>slot tree becomes the LayoutNode arena"]
    lay{"Composer::layout<br/>is the last pass still valid?"}
    skip["return: the tree keeps its geometry"]
    paint["measure + place the dirty path"]
    drw["render::render<br/>cull, then paint each node"]
    pres["Graphite submit + present"]
    ev --> st
    st --> rec --> mat --> lay
    inv --> lay
    pv --> drw
    lay -- "valid" --> skip --> drw
    lay -- "invalid" --> paint --> drw
    drw --> pres
    pres -. "layout-time writes" .-> st
```

All costs below are a quiet window at rest, built with `--features fps` only. The `debug-server`
feature adds a full tree-to-JSON pass per frame (see [§7](#7-measuring-it)) which showed up as
about 4 ms of "paint" on this demo — never measure frame cost with it enabled.

| phase | entry point | what makes it run | dev cost | release cost |
| --- | --- | --- | --- | --- |
| compose | `Composer::recompose` | a tracked `State` read by a scope was written | 0.7-1.0 ms | 0.2-0.3 ms |
| materialize | `Composer::materialize` | compose ran | inside compose | inside compose |
| layout | `Composer::layout` | compose ran, or a layout dependency moved, or the window changed | 0.01-0.04 ms idle, 5-6 ms after a change | ~0 idle, 0.7 ms after a change |
| paint | `render_pass1` | every frame that is drawn at all | 1.9 ms | 1.1 ms |
| submit + present | `wgpu.rs` | every drawn frame | 3.5 ms | 0.9 ms |

Three different kinds of change drive the loop, and they are NOT interchangeable:

- a **composition write** (`State::set`) schedules every scope that read that state;
- a **layout write** (a state read inside `measure`/`place`) marks the path dirty and re-measures;
- a **paint-only write** (`Visual::set`, the caret handle, a hover colour expressed as a draw value)
  asks for a frame and changes nothing about composition or layout.

Getting a value into the wrong bucket is the single most expensive mistake in this area: a
paint-only value read during composition costs a page recomposition per change (measured:
9.4 ms per caret blink before the fix in [§2](#2-recomposition)).

## 2. Recomposition

```mermaid
---
title: a State write, and the scopes it schedules
---
%% See docs/frame-pipeline.md section 2.
flowchart LR
    subgraph compose["during compose"]
        read["ctx.remember(..).get()"]
        reg["tracked read<br/>slot_key -> StateId"]
    end
    write["State::set(id)"]
    sub["pending ids"]
    pass["recompose pass<br/>re-runs ONLY the scopes that read it<br/>(a restartable group body)"]
    mat["materialize<br/>nodes reused by slot key"]
    read --> reg
    reg -. "read graph" .-> sub
    write --> sub --> pass --> mat
```

A composable's body is a **scope**. It is entered through `ctx.start_restartable_group`, and every
tracked read inside it (`State::get`, `remember(..).get()`, a Modifier query that reads state)
records an edge `StateId -> slot_key` in `Composer::slot_deps`. When a state is written, the
composer collects the ids into `pending_states`, and `recompose` re-runs the scopes whose keys
are reachable from those ids — the rest of the tree is visited and **Skipped** (the slot is
restored from cache instead of re-running the body).

Two consequences explain most surprises:

1. **A Skip is not free.** The pass still walks the tree: a 300-row probe below costs 7.2 ms in
   dev and 1.1-1.4 ms in release for a single dirty scope. Fewer recompositions matter as much as
   cheaper ones.
2. **`recompose` is called in a loop** until `pending_states` is empty (`recompose_until_stable`),
   because a compose can dirty another composable. That is one frame, not two.

### What one pass costs

Measured with a probe: a `Column` of N `Text` rows, and one `State` read inside a single
restartable group of its own, written every 16 ms. One pass per write; times in ms:

| tree | walk (component bodies + plumbing) | materialize | dep reconcile | tail | total |
| --- | --- | --- | --- | --- | --- |
| 300 rows, dev | 5.2 | 0.3 | 1.5 | 0.25 | 7.2 |
| 300 rows, release | 0.8-1.2 | 0.12 | 0.09 | 0.10 | 1.1-1.4 |
| 900 rows, dev | 19-26 | 1.4-2.4 | 0.5 | 6.1 | 27-35 |
| 900 rows, release | 2.3-3.3 | 0.3-0.5 | 0.3 | 0.5 | 3.2-4.2 |

With raw leaves (`ctx.start_leaf`) instead of `Text` rows, the same 300-row release pass costs
0.32 ms and the dev pass 2.4 ms. Two conclusions follow.

1. **The framework plumbing is cheap**: about 0.85 us per node in release, which is
   `start_slot`/`start_node`, the entered-key set and the descriptor that feeds materialization.
2. **The component bodies are the cost**, and they run because of how invalidation works. A
   `State` write marks the whole path from the root down to the scope that read it
   (`SlotTable::mark_dirty_path_scope`), so every ancestor's content lambda re-runs — and
   re-running a container re-creates its children, each of which runs its own build body again
   even though its slot is Clean and nothing about it changed. In the probe, one row's tick
   rebuilt 300 `Text` bodies (~3 us each in release).

That is the structural limit of this engine: it re-enters from the root, so the cost of one
dirty scope is proportional to the tree it lives in. Compose does not pay it because it stores
each restartable group's lambda and re-invokes only the dirty one; reproducing that here needs
stored, re-callable content closures, which a Rust closure that captures its surroundings cannot
give us without a different composition model. Two cheaper directions exist and are recorded
here so the next change can pick deliberately:

- a **leaf early-out**: a component declares its parameters before doing any work and, when they
  are unchanged and its slot is Clean, claims the previous frame's node instead of rebuilding the
  descriptor; this saves the plumbing half, not the body half.
- **paint-layer values** for anything that changes more often than the content does (see the
  caret example below) — the only way to take a per-frame update out of the pass entirely.

The full design space for closing that gap is in [`scoped-recomposition.md`](scoped-recomposition.md).

### The skip whitelist

A component parameter participates in skipping only if the build declares it with
`ctx.changed(&param)`. A parameter that is not declared is not compared: a Clean slot skips past
it and the new value silently never executes. A paint-only value must not be declared at all — if
it is read anywhere in the body, every write recomposes the scope that reads it.

### Worked example: the caret

The blinking caret used to be a `State<bool>` read in the TextField's container group, so each
flip (twice a second) re-ran the page that owns the field. The fix moves the value to the paint
layer end to end:

| step | what carries it |
| --- | --- |
| component | `ctx.remember(|| Arc::new(AtomicBool::new(true))).get()` — no composition read |
| build hands it to the leaf | `ctx.set_current_node_cursor_visual(handle)` after `start_leaf` |
| descriptor | `NodeDesc::cursor_visible_visual`, copied by `start_slot` and by the skip path |
| node | `LayoutNode::cursor_visible_visual`, deliberately **not** cleared by the skip reset |
| paint | `render_pass1` reads `load(Relaxed)` when the handle is present |
| repaint | the blink loop calls `request_paint_redraw()`; the app loop turns that into `request_redraw()` on every window |

Measured: page recomposition 23 of 28 frames -> 0 frames while idle; compose 9.4 ms -> 0.8 ms
per frame.

## 3. Materialize

`materialize` turns the slot tree into the `LayoutNode` arena. Nodes are reused by stable slot
key, removed nodes run `on_remove`, and each node's descriptor (`NodeDesc`, produced by the build
body) is applied to the node. This is where a component hands anything the later phases need —
modifier, policy, registrar, cursor data, draw-layer handles — to the node.

Because a Skipped group does not re-run its body, the descriptor is only re-applied on the frames
where the group Entered. A value that must survive a Skip (a draw handle, the registrar) is either
copied through the skip path in `slot_table.rs` or deliberately left alone by the reset in
`materialize.rs`.

## 4. Layout

```mermaid
---
title: when layout can be skipped
---
%% See docs/frame-pipeline.md section 4. The check runs before the layout transaction,
%% so a panic cannot lose the invalidations it would roll back.
flowchart TB
    ent["Composer::layout(constraints)"]
    v1{"last pass still valid?"}
    v2{"any pending id<br/>with a layout dependency?"}
    v3{"layout_dirty_keys empty?"}
    v4{"same constraints<br/>and same window origin?"}
    run["open the transaction,<br/>consume invalidations,<br/>measure + place"]
    done["return: a paint-only frame"]
    ent --> v1
    v1 -- "no" --> run
    v1 -- "yes" --> v2
    v2 -- "yes" --> run
    v2 -- "no" --> v3
    v3 -- "no" --> run
    v3 -- "yes" --> v4
    v4 -- "no" --> run
    v4 -- "yes" --> done
```

`Composer::layout(constraints)` runs measure + place over the arena. Each node caches its
measurement, so an unchanged subtree is not re-measured — but the **walk itself** was paid on
every frame until the fast path landed: 5-6 ms per frame on this demo, in dev, while the tree had
not changed at all.

The fast path (section 4 of this repo's history: `perf(layout): skip the measure walk on a frame
that changed nothing`) returns before the walk when all of these hold:

| condition | why it is required |
| --- | --- |
| the last pass completed and nothing composed since | compose is what can add, remove or re-parameterize nodes |
| no pending id has a layout dependency | a measure-time `State` moved |
| `layout_dirty_keys` is empty | a scroll, a flight, an explicit invalidation |
| same `Constraints` | a resize re-measures everything |
| same window origin | position callbacks re-fire with window coordinates |

Two ordering constraints are load-bearing:

- the check runs **before** the layout transaction and **before** `consume_layout_pending`, because
  the pending invalidations are the transaction's to roll back; consuming them before the guard
  existed lost the retry after a panic mid-measure.
- a panic mid-measure (and any other early exit) leaves `layout_valid == false`, so the next frame
  measures again.

Measured A/B, back to back on the same demo: frame 20.3 ms -> 14.0-16.6 ms; layout 5.5-6.2 ms ->
0.01-0.04 ms. Release did not change (0.7 ms either way).

## 5. Drawing

`render::render` walks the arena and paints. Per node:

1. **Cull.** The node's box is compared with `canvas.local_clip_bounds()`; anything more than
   `CULL_MARGIN` (128 px, to cover elevation shadows and focus rings) outside the clip returns
   immediately. On this demo the cull takes 2994 painted nodes down to 435.
2. **Clip and background** — save, clip, the background brush, restore.
3. **Content** — text (`Paragraph::paint`), images, canvas drawing, depending on the node.
4. **Children**, then effects (border, shadow, decorations) and, for a TextField, the caret.
5. **Overlays** paint on top, each from its own composer.

The draw phase is timed in four pieces (`WINIA_FPS_TRACE`):

| piece | what it covers | dev | release |
| --- | --- | --- | --- |
| acquire | getting the swapchain texture | 0.2 ms | 0.1 ms |
| paint | recording the tree's draw calls into the Skia/Graphite canvas | 1.9 ms | 1.1 ms |
| submit | Graphite recording submission + GPU submit | 3.3 ms | 0.8 ms |
| present | `queue.present` | 0.2 ms | 0.1 ms |

### Paint-only frames

A frame with no compose and no layout still has to paint. `request_paint_redraw()` (a process-wide
flag drained by the app loop, `app/app_state/handlers.rs`) is what turns a draw-layer write into a
frame; `Visual::set` calls it for you. Without it a paint-only value moves and no frame ever reads
it — which is exactly what happened before the caret work.

### What has been ruled out

Caching a subtree as a Skia `Picture` and replaying it was measured and rejected: on a probe of
1400 nodes (rounded rects plus text) recording costs 3.18 ms/frame and replaying the same picture
2.83 ms/frame — 11%, because Graphite still walks the picture's ops to build GPU commands. The
real pass paints 435 nodes in 1.1 ms (release), i.e. about 2.5 us/node, which is the same order as
the probe's 2.3 us/op: the pass is not doing anything anomalous per node. Any further win has to
come from painting fewer things or from the submit stage, not from caching the same calls.

## 6. Where the time goes today

| | compose | layout | paint | submit+present | frame |
| --- | --- | --- | --- | --- | --- |
| dev, idle (caret blink only) | 0.7-1.0 | 0.01 | 1.9 | 3.5 | ~6 ms |
| dev, with a real change | 1-3 | 5-6 | 1.9 | 3.5 | 12-14 ms |
| release, idle | 0.2 | 0.0 | 1.1 | 0.9 | ~2.4 ms |

A release build sits at a few hundred frames per second on this demo; the dev build pays 3-4x for
the same work in the Skia-facing code. When the question is smoothness, run the demo with
`--release`.

## 7. Measuring it

Frame cost is measured with the fps feature and **without** the debug server:

```
cargo build --release --example date_picker_demo --features fps
WINIA_FPS_TRACE=1 target/release/examples/date_picker_demo
```

`--features debug-server` is what the debug commands below need, but it also builds the whole tree
as JSON on every frame (`debug::build_tree_json` in `debug/server.rs`, called from the frame's
`after_draw`). On this demo that was about 4 ms per frame — four times the paint it was supposed to
measure. Use it for capture, never for timing.

| switch | what it prints |
| --- | --- |
| `WINIA_FPS_TRACE=1` | `[frame] total= compose= layout= draw=` per frame, and `[draw] acquire= paint= submit= present=` |
| `WINIA_RECOMPOSE_TRACE=1` | `[recompose] pending= needs= -> COMPOSE/SKIP` and the states that triggered a pass |
| `WINIA_FPS_LOG=1` | one line a second with the frame-time histogram |

The demo's debug stdin (attach with a pipe or the debug server): `r` captures the last committed
frame, `save <path>` writes it as PNG, `px x y` reads one pixel. Note that `r` re-publishes the
last frame rather than forcing a render, so two captures of an idle app are identical even when a
paint-only value is flipping — verify such values by logging them at paint, or by frame counts.

`winia/src/render/wgpu.rs` logs the adapter once at startup: if that line does not say
`device_type=DiscreteGpu`, every number above is a software-rendering number.

## 8. Traps for the next change

- **A value read in composition is a value that recomposes.** If it changes more often than the
  component's content changes (a blink, a hover, a pointer position), make it a paint-layer value:
  a draw handle on the node plus `request_paint_redraw()`.
- **Declare every parameter with `ctx.changed`**, or a Skipped group will silently keep the old
  value. The whitelist is not a hint; it is the skip contract.
- **Do not read a layout-time value in composition**, and do not write a composition `State` from
  `measure` unless the next frame must recompose (that is what `Backchannel` is for).
- **Anything that invalidates geometry must clear `layout_valid`** (compose does; a window origin
  move does; a constraint change does). If a new mechanism can change a node's size or position
  outside compose, it needs its own invalidation.
- **The skip path does not re-run build bodies.** A handle that must outlive a Skip must be copied
  by the skip path or left untouched by the materialize reset.
- **Measure before optimizing paint.** The picture-cache result above is the recorded example:
  intuitive, 11% at best, and it would have added a whole cache-invalidation surface.
- **Run the demo in release when judging smoothness**, and keep the dev numbers for ratios.

