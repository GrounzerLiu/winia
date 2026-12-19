//! Benchmarks for the recomposition claims.
//!
//! ```text
//! cargo bench -p winia
//! ```
//!
//! # Why a hand-rolled harness
//!
//! `criterion` would bring a sizable dependency tree (plotters, clap, rayon) into a workspace that has
//! kept its dependencies light, and its statistics are not what these numbers are for. What they are
//! for is answering one question with a reproducible figure: **does a targeted update cost what the
//! updated subtree costs, or what the whole tree costs?** That needs a warmup, a repeatable loop and
//! `black_box` — not confidence intervals.
//!
//! The trade-off is stated plainly: no statistical rigor, and no cross-machine comparison. The figures
//! in `docs/benchmarks.md` carry the machine they were taken on.
//!
//! # Two scenes, because they measure different things
//!
//! * **boxes** — rows of sized containers, no text. This is the framework's own machinery: compose,
//!   Skip, materialize, measure, layout. A row's size never changes, so a targeted update has no
//!   reason to disturb its neighbours.
//! * **text** — the same shape with a `Text` per row. Text shaping dominates (a Skia paragraph is built
//!   per measured text), so these figures say what a realistic app costs; they are NOT the
//!   framework's own overhead, and reading them as such would overstate it.
//!
//! Each scene reports **how many groups actually entered**, which is what makes a fast timing
//! trustworthy: a figure that looks good because nothing ran is visible as such.
//!
//! # What "one row updated" means here
//!
//! One row's state moves; the value is formatted with at least seven digits (`{value:07}`). This limits
//! changes in character count, but proportional fonts can still give different digits different widths.
//! Layout may therefore respond to a text-size change; the benchmark does not guarantee fixed geometry.

use std::hint::black_box;
use std::rc::Rc;
use std::time::{Duration, Instant};

use winia::components::Text;
use winia::composable;
use winia::graphics::{Color, Shape};
use winia::layout::BoxLayout;
use winia::layout::box_with_constraints::BoxWithConstraints;
use winia::layout::constraints::Constraints;
use winia::layout::{Column, Row};
use winia::modifier::Modifier;
use winia::runtime::composer::GroupStatus;
use winia::{ComposeCtx, Composer, State};

/// One measured scene.
struct Result {
    name: String,
    median: Duration,
    entered_per_frame: f64,
}

impl Result {
    fn report(&self) {
        self.report_as("groups entered/frame");
    }

    fn report_as(&self, counter_name: &str) {
        println!(
            "  {:<36} {:>10.3} us/frame   {:>6.2} {}",
            self.name,
            self.median.as_secs_f64() * 1e6,
            self.entered_per_frame,
            counter_name,
        );
    }
}

/// Time `frame` after warming up, returning the median of several samples and the counters it kept.
///
/// The median rather than the mean: on a desktop the outliers are other processes, and they only ever
/// make a run slower. `iters` frames per sample keeps the timer's own overhead out of the per-frame
/// figure.
fn measure(
    name: &str,
    iters: usize,
    samples: usize,
    entries: &Rc<std::cell::Cell<usize>>,
    mut frame: impl FnMut(),
) -> Result {
    for _ in 0..iters {
        frame();
    }
    // Counters accumulated during warmup are not part of the steady state being reported.
    entries.set(0);
    let counted_frames = iters * samples;

    let mut times = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iters {
            frame();
        }
        times.push(start.elapsed() / iters as u32);
    }
    times.sort();
    Result {
        name: name.to_string(),
        median: times[samples / 2],
        entered_per_frame: entries.get() as f64 / counted_frames as f64,
    }
}

// ═══════════════════════════════════════════════════════════
// Scenes
// ═══════════════════════════════════════════════════════════

/// Which shape a row has. Both declare the same param and claim the same subtree, so the framework's
/// work is comparable; only what the content costs differs.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Boxes,
    Text,
    /// The same row with a SUBCOMPOSING component in it: `BoxWithConstraints` composes its content
    /// during measurement, so its node is re-measured (and its content re-composed) whenever the tree
    /// is measured. Compared against `Boxes`, which is the same shape WITHOUT that, the difference per
    /// row is what a measure-time subcomposition costs a frame.
    SubBox,
}

/// A row that READS ITS OWN state, instead of being handed the value.
///
/// This is the difference that decides how a list should be written. With `row(ctx, state.get(), ..)`
/// the read happens in the CALLER's scope, so the caller is the dependent: a change re-runs the whole
/// list's closure and every row takes a Skip decision. Reading the handle inside the row's own
/// `#[composable]` scope makes the row the dependent instead. Compose has the same rule (a read in a
/// composable's body subscribes that composable, not its caller).
#[composable]
fn row_scoped(ctx: &mut ComposeCtx, state: State<i64>, kind: Kind) {
    let key = ctx.next_key();
    let value = state.get();
    ctx.changed(&value);
    match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
        GroupStatus::Skip => {}
        GroupStatus::Enter => {
            ROWS_RUN.with(|cell| cell.set(cell.get() + 1));
            Row::new().build(ctx, |ctx| {
                match kind {
                    Kind::Boxes => {
                        Column::new()
                            .modifier(
                                Modifier::new().size(60.0, 18.0).background(
                                    Color::from_argb(255, 200, 200, 200),
                                    Shape::Rectangle,
                                ),
                            )
                            .build(ctx, |_| {});
                        // The same content as `row`, so the two shapes compare read PLACEMENT rather
                        // than layouts: building less here would make the comparison meaningless.
                        Column::new()
                            .modifier(Modifier::new().size(40.0, 18.0))
                            .build(ctx, |_| {});
                    }
                    Kind::Text => {
                        Text::new(format!("row {value:07}")).build(ctx);
                        Column::new().build(ctx, |ctx| {
                            Text::new("detail").build(ctx);
                        });
                    }
                    Kind::SubBox => {
                        // The ONLY difference from `Kind::Boxes`: the first child composes its content
                        // during measurement. Same size, same count, same tree shape otherwise — so a
                        // difference in the frame's time is the subcomposition's cost per node.
                        BoxWithConstraints::new()
                            .modifier(Modifier::new().size(60.0, 18.0))
                            .build(ctx, |ctx, _scope| {
                                Text::new("sub").build(ctx);
                            });
                        Column::new()
                            .modifier(Modifier::new().size(40.0, 18.0))
                            .build(ctx, |_| {});
                    }
                }
            });
        }
    }
    ctx.end_restartable_group();
}

thread_local! {
    /// Rows that ran, per frame. A thread-local because it is bookkeeping for the benchmark, not part
    /// of the scene: passing it as a parameter would put it in the composition's parameters.

    static ROWS_RUN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many rows ran since the last call, and reset.
fn take_rows_run() -> usize {
    ROWS_RUN.with(|cell| cell.replace(0))
}

/// One row: a container with a declared param, holding a nested leaf.
///
/// The row's `ctx.changed(&value)` is what lets it Skip, and it is explicit because
/// `#[composable]` does NOT declare a function's parameters — the framework's own components call
/// `ctx.changed` themselves (`Button::build` declares its style and enabled flags). Removing this line
/// makes every row Skip forever, which the bench showed as "one row updated: 0 groups entered".
///
/// `#[composable]` itself is what gives `next_key` a stable key; without it the composer refuses to
/// guess (its fail-fast, which this bench hit while being written).
#[composable]
fn row(ctx: &mut ComposeCtx, value: i64, kind: Kind) {
    let key = ctx.next_key();
    ctx.changed(&value);
    match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
        GroupStatus::Skip => {}
        GroupStatus::Enter => {
            ROWS_RUN.with(|cell| cell.set(cell.get() + 1));
            Row::new().build(ctx, |ctx| {
                match kind {
                    Kind::Boxes => {
                        Column::new()
                            .modifier(
                                Modifier::new().size(60.0, 18.0).background(
                                    Color::from_argb(255, 200, 200, 200),
                                    Shape::Rectangle,
                                ),
                            )
                            .build(ctx, |_| {});
                        Column::new()
                            .modifier(Modifier::new().size(40.0, 18.0))
                            .build(ctx, |_| {});
                    }
                    Kind::Text => {
                        // Fixed width on purpose: see the module docs.
                        Text::new(format!("row {value:07}")).build(ctx);
                        Column::new().build(ctx, |ctx| {
                            Text::new("detail").build(ctx);
                        });
                    }
                    Kind::SubBox => {
                        BoxWithConstraints::new()
                            .modifier(Modifier::new().size(60.0, 18.0))
                            .build(ctx, |ctx, _scope| {
                                Text::new("sub").build(ctx);
                            });
                        Column::new()
                            .modifier(Modifier::new().size(40.0, 18.0))
                            .build(ctx, |_| {});
                    }
                }
            });
        }
    }
    ctx.end_restartable_group();
}

/// A `rows`-row tree over a `Vec` of per-row states.
struct Tree {
    composer: Composer,
    states: Vec<State<i64>>,
    kind: Kind,
    /// Read the row's state inside the row's own scope (see [`row_scoped`]) instead of handing the
    /// value down from the list's closure.
    scoped_reads: bool,
    /// The container's own state, read by the container itself. Writing it re-enters the container —
    /// so the row loop runs — while every row's declared parameter keeps its value, so every row
    /// Skips. This is the control that separates "the loop ran" from "a row changed".
    tick: State<i64>,
    tick_reads: bool,
}

impl Tree {
    fn new(rows: usize, kind: Kind, scoped_reads: bool) -> Self {
        Tree {
            composer: Composer::new(),
            states: (0..rows).map(|i| State::new(i as i64)).collect(),
            kind,
            scoped_reads,
            tick: State::new(0),
            tick_reads: false,
        }
    }

    /// One frame: compose the whole tree and lay it out.
    ///
    /// `app_root!` supplies the root scope every composition needs — the wrapper `run_app!` installs
    /// for a real application, and what gives the outermost container a stable key.
    fn frame(&mut self) {
        self.compose_only();
        self.layout_only();
    }

    /// One frame, and how many rows ran in it.
    fn frame_counted(&mut self) -> usize {
        self.frame();
        take_rows_run()
    }

    /// Just the composition half of a frame — no layout.
    fn compose_only(&mut self) {
        let states = self.states.clone();
        let kind = self.kind;
        let scoped = self.scoped_reads;
        let tick = if self.tick_reads {
            Some(self.tick.clone())
        } else {
            None
        };
        self.composer
            .compose(winia::app_root!(move |ctx: &mut ComposeCtx| {
                Column::new().build(ctx, |ctx| {
                    // Read in the CONTAINER's own scope: this is what makes the container the dependent,
                    // so writing the tick re-enters it and the row loop below runs.
                    if let Some(tick) = &tick {
                        black_box(tick.get());
                    }
                    for state in &states {
                        if scoped {
                            row_scoped(ctx, state.clone(), kind);
                        } else {
                            row(ctx, state.get(), kind);
                        }
                    }
                });
            }));
    }

    /// Just the layout half of a frame.
    fn layout_only(&mut self) {
        self.composer
            .layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    }

    /// Lay out with a DIFFERENT constraint, which invalidates every node's fold and forces a real
    /// re-measure of the whole tree. This is the upper bound the "one row updated" figure has to be
    /// read against: if they are equal, one row's update re-measures everything; if the update is far
    /// below it, the fold is doing its job and what remains is the traversal.
    fn layout_forced(&mut self, width: f32) {
        self.composer
            .layout(Constraints::new(0.0, width, 0.0, 400.0));
    }
}

/// How much of the layout cost of "one row updated" is a REAL re-measure, and how much is the walk
/// with per-node folds?
///
/// The fold in `measure_node_inner` returns a cached size when a node is neither dirty nor
/// layout-dirty and its constraints are unchanged, so a walk over unchanged rows should cost a
/// comparison each — small, but not free at 800 rows, and this says which of the two dominates.
fn layout_reality(kind: Kind, label: &str) {
    let rows = 800;
    println!("\n--- what layout actually does ({label}, {rows} rows) ---");

    let mut tree = Tree::new(rows, kind, false);
    tree.frame();
    let entries = Rc::new(std::cell::Cell::new(0));
    let idle = measure("layout, idle (no compose)", 200, 9, &entries, || {
        tree.layout_only();
    });
    idle.report();

    // CONTROL: compose an UNCHANGED tree, then lay it out. If this is as expensive as the
    // one-row update, the cost is not the state change at all — it is something about having
    // composed, and the earlier comparison was measuring two different things.
    let mut tree = Tree::new(rows, kind, false);
    tree.frame();
    let entries = Rc::new(std::cell::Cell::new(0));
    let idle_composed = measure(
        "compose(unclean)+layout, nothing changed",
        200,
        9,
        &entries,
        || {
            tree.compose_only();
            take_rows_run();
            tree.layout_only();
        },
    );
    idle_composed.report();

    // Compose ALONE with one row changed. This is the arm that matters: an earlier version of this
    // scene labelled the next measurement "layout, one row updated" while the timed closure ran
    // `compose_only()` first, so a compose cost was being read as a layout cost and the layout pass was
    // blamed for it (docs/benchmarks.md records the correction).
    let mut tree = Tree::new(rows, kind, false);
    tree.frame();
    let mut moved = 0i64;
    let entries = Rc::new(std::cell::Cell::new(0));
    let compose_one = measure("compose, one row updated", 200, 9, &entries, || {
        moved += 1;
        tree.states[rows / 2].set(moved);
        tree.compose_only();
        entries.set(entries.get() + take_rows_run());
        black_box(moved);
    });
    compose_one.report();

    // The whole frame, for the same change — compose and layout together, which is what an app pays.
    let mut tree = Tree::new(rows, kind, false);
    tree.frame();
    let mut moved = 0i64;
    let entries = Rc::new(std::cell::Cell::new(0));
    let frame_one = measure(
        "frame (compose+layout), one row updated",
        200,
        9,
        &entries,
        || {
            moved += 1;
            tree.states[rows / 2].set(moved);
            tree.compose_only();
            take_rows_run();
            tree.layout_only();
            black_box(moved);
        },
    );
    frame_one.report();

    // A different constraint: every cached constraint differs, so the whole tree re-measures. Nothing is
    // composed in this arm, so it is a pure layout figure.
    let mut tree = Tree::new(rows, kind, false);
    tree.frame();
    let mut width = 400.0f32;
    let entries = Rc::new(std::cell::Cell::new(0));
    let forced = measure(
        "layout only, EVERY size re-measured",
        200,
        9,
        &entries,
        || {
            // Alternating by a pixel invalidates the fold every frame without changing the structure.
            width = if width == 400.0 { 401.0 } else { 400.0 };
            tree.layout_forced(width);
            black_box(width);
        },
    );
    forced.report();
}

fn scaling(kind: Kind, scoped: bool, label: &str) -> Vec<Result> {
    let sizes = [50usize, 200, 800];
    let out = Vec::new();
    println!("--- {label} ---");
    for rows in sizes {
        // Cold: a fresh composer every frame — every group enters, nothing can be skipped.
        let entries = Rc::new(std::cell::Cell::new(0));
        let cold = measure(&format!("cold frame, {rows} rows"), 20, 9, &entries, || {
            let mut fresh = Tree::new(rows, kind, scoped);
            let ran = fresh.frame_counted();
            entries.set(entries.get() + ran);
            black_box(fresh.states.len());
        });
        cold.report();

        // Idle: the same tree, no state moves. `frame_counted` reads the count PER FRAME — a counter
        // read without resetting would report the first frame's count forever (which this bench did
        // while being written).
        let mut tree = Tree::new(rows, kind, scoped);
        let entries = Rc::new(std::cell::Cell::new(0));
        let idle = measure(
            &format!("idle frame, {rows} rows"),
            100,
            9,
            &entries,
            || {
                let ran = tree.frame_counted();
                entries.set(entries.get() + ran);
            },
        );
        idle.report();

        // One row moves. This is the claim: the work should follow the updated row, not the tree.
        let mut tree = Tree::new(rows, kind, scoped);
        tree.frame_counted();
        let entries = Rc::new(std::cell::Cell::new(0));
        let mut moved = 0i64;
        let one = measure(
            &format!("one row updated, {rows} rows"),
            100,
            9,
            &entries,
            || {
                moved += 1;
                tree.states[rows / 2].set(moved);
                let ran = tree.frame_counted();
                entries.set(entries.get() + ran);
                black_box(moved);
            },
        );
        one.report();
    }
    out
}

/// Where a frame's time goes, at one tree size: compose and layout measured separately, idle and with
/// one row updated.
///
/// This exists because the headline numbers raised a question worth answering: at 800 rows an idle
/// frame cost ~3.3 ms and a ONE ROW update ~10.4 ms, so ~7 ms appeared to be spent on a single row's
/// worth of work. Splitting the two halves says which one it is in, and whether it is the update or
/// the frame.
fn breakdown(kind: Kind, scoped: bool, rows: usize) {
    let label = match kind {
        Kind::Boxes => "boxes",
        Kind::Text => "text",
        Kind::SubBox => "subcompose",
    };
    println!("\n--- where the time goes ({label}, {rows} rows) ---");

    let mut idle = Tree::new(rows, kind, scoped);
    idle.frame();
    let entries = Rc::new(std::cell::Cell::new(0));
    let compose_idle = measure("compose only, idle", 100, 9, &entries, || {
        idle.compose_only();
    });
    compose_idle.report();
    let mut idle = Tree::new(rows, kind, scoped);
    idle.frame();
    let entries = Rc::new(std::cell::Cell::new(0));
    let layout_idle = measure("layout only, idle", 100, 9, &entries, || {
        idle.layout_only();
    });
    layout_idle.report();

    let mut one = Tree::new(rows, kind, scoped);
    one.frame();
    let entries = Rc::new(std::cell::Cell::new(0));
    let mut moved = 0i64;
    let compose_one = measure("compose only, one row updated", 100, 9, &entries, || {
        moved += 1;
        one.states[rows / 2].set(moved);
        one.compose_only();
        entries.set(entries.get() + take_rows_run());
        black_box(moved);
    });
    compose_one.report();

    let mut one = Tree::new(rows, kind, scoped);
    one.frame();
    let mut moved = 0i64;
    let entries = Rc::new(std::cell::Cell::new(0));
    // Named for what it times: the WHOLE frame, compose included. Labelling this "layout only" is the
    // mistake an earlier version made, and it read a 5 ms compose cost as a layout cost.
    let frame_one = measure("frame, one row updated", 100, 9, &entries, || {
        moved += 1;
        one.states[rows / 2].set(moved);
        one.compose_only();
        take_rows_run();
        one.layout_only();
        black_box(moved);
    });
    frame_one.report();
}

/// Does the cost of one dirty row depend on WHERE it is in the list?
///
/// If the work is proportional to the row's index, something positional is going on — a rebuild of the
/// slots after the dirty one, say — rather than a per-change cost. If it is flat, the cost is the
/// change itself and the position is irrelevant.
fn dirty_position(rows: usize) {
    println!(
        "
--- where is the dirty row? (boxes, {rows} rows) ---"
    );
    for index in [0usize, rows / 4, rows / 2, rows - 1] {
        let mut tree = Tree::new(rows, Kind::Boxes, false);
        tree.frame();
        let entries = Rc::new(std::cell::Cell::new(0));
        let mut moved = 0i64;
        let r = measure(
            &format!("compose, row {index} dirty"),
            100,
            9,
            &entries,
            || {
                moved += 1;
                tree.states[index].set(moved);
                tree.compose_only();
                entries.set(entries.get() + take_rows_run());
                black_box(moved);
            },
        );
        r.report();
    }
    // And two rows at once, to see whether the cost adds up per dirty row or per neighbor span.
    for count in [2usize, 10] {
        let mut tree = Tree::new(rows, Kind::Boxes, false);
        tree.frame();
        let entries = Rc::new(std::cell::Cell::new(0));
        let mut moved = 0i64;
        let r = measure(
            &format!("compose, {count} rows dirty (adjacent)"),
            100,
            9,
            &entries,
            || {
                moved += 1;
                for i in 0..count {
                    tree.states[rows / 2 + i].set(moved);
                }
                tree.compose_only();
                entries.set(entries.get() + take_rows_run());
                black_box(moved);
            },
        );
        r.report();
    }
}

/// The missing control: what does the row loop cost when NO row changes?
///
/// "One row updated" runs the row loop `rows` times; an idle frame does not run it at all, because the
/// container Skips. So the difference between the two prices the LOOP as if it were the update. Here a
/// state the CONTAINER itself read moves: the container re-enters (the loop runs, every row takes its
/// Skip decision) and no row's declared parameter changed, so no row re-enters. The gap between this
/// and "one row updated" is the update's own cost; this line is the traversal's.
fn container_dirty() {
    println!("--- the row loop with no row changed (boxes) ---");
    for rows in [50usize, 200, 800] {
        let mut tree = Tree::new(rows, Kind::Boxes, false);
        tree.tick_reads = true;
        tree.frame();
        let entries = Rc::new(std::cell::Cell::new(0));
        let mut tick = 0i64;
        let loop_only = measure(
            &format!("compose, container dirty (every row skips), {rows} rows"),
            100,
            9,
            &entries,
            || {
                tick += 1;
                tree.tick.set(tick);
                tree.compose_only();
                entries.set(entries.get() + take_rows_run());
                black_box(tick);
            },
        );
        loop_only.report();

        let mut tree = Tree::new(rows, Kind::Boxes, false);
        tree.frame();
        let entries = Rc::new(std::cell::Cell::new(0));
        let mut moved = 0i64;
        let one = measure(
            &format!("compose, one row dirty (loop + 1 row), {rows} rows"),
            100,
            9,
            &entries,
            || {
                moved += 1;
                tree.states[rows / 2].set(moved);
                tree.compose_only();
                entries.set(entries.get() + take_rows_run());
                black_box(moved);
            },
        );
        one.report();
    }
}

// ═══════════════════════════════════════════════════════════
// Independent labels
// ═══════════════════════════════════════════════════════════

thread_local! {
    /// Label readers that ran, per frame.
    static LABELS_RUN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Root compositions that ran, per frame.
    static ROOTS_RUN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn take_labels_run() -> usize {
    LABELS_RUN.with(|cell| cell.replace(0))
}

fn take_roots_run() -> usize {
    ROOTS_RUN.with(|cell| cell.replace(0))
}

/// A row that FORWARDS its handle instead of reading it.
///
/// The read belongs to the label the row builds, so the row scope never becomes a dependent and a
/// change can be served without re-entering the tree. Compare with [`row_scoped`], which reads in the
/// row body and therefore makes the row — not a single label — the unit of restart.
#[composable]
fn independent_row(ctx: &mut ComposeCtx, state: State<i64>) {
    let key = ctx.next_key();
    match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
        GroupStatus::Skip => {}
        GroupStatus::Enter => {
            ROWS_RUN.with(|cell| cell.set(cell.get() + 1));
            Row::new().build(ctx, |ctx| {
                let read = {
                    let state = state.clone();
                    move || {
                        LABELS_RUN.with(|cell| cell.set(cell.get() + 1));
                        // Fixed width for the same reason as the other scenes.
                        format!("row {:07}", state.get())
                    }
                };
                ctx.independent_label(read);
                Column::new().build(ctx, |ctx| {
                    Text::new("detail").build(ctx);
                });
            });
        }
    }
    ctx.end_restartable_group();
}

/// The same 800-row shape as the other scenes, driven through `recompose` — which is where the
/// independent-label fast path lives.
struct IndependentTree {
    composer: Composer,
    states: Vec<State<i64>>,
}

impl IndependentTree {
    fn new(rows: usize) -> Self {
        IndependentTree {
            composer: Composer::new(),
            states: (0..rows).map(|i| State::new(i as i64)).collect(),
        }
    }

    fn recompose_only(&mut self) -> bool {
        let states = self.states.clone();
        self.composer
            .recompose(winia::app_root!(move |ctx: &mut ComposeCtx| {
                ROOTS_RUN.with(|cell| cell.set(cell.get() + 1));
                Column::new().build(ctx, |ctx| {
                    for state in &states {
                        independent_row(ctx, state.clone());
                    }
                });
            }))
    }

    fn layout_only(&mut self) {
        self.composer
            .layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    }

    fn frame(&mut self) -> bool {
        let composed = self.recompose_only();
        self.layout_only();
        composed
    }
}

/// What an independent label buys, on the scene the other tables use.
///
/// The claim is narrow on purpose: when the changed states are read ONLY by independent labels, the
/// root composition does not run and only those readers do. The last arm prices the fallback on the
/// SAME tree with the same write but forces a full pass. This is a conservative upper-bound control,
/// not a measurement of scheduling alone: forcing the pass changes the amount of executed work.
fn independent(rows: usize) {
    println!("\n--- independent labels ({rows} rows) ---");

    let entries = Rc::new(std::cell::Cell::new(0));
    let cold = measure(&format!("cold frame, {rows} rows"), 20, 9, &entries, || {
        let mut fresh = IndependentTree::new(rows);
        fresh.frame();
        entries.set(entries.get() + take_labels_run());
        take_roots_run();
        black_box(fresh.states.len());
    });
    cold.report_as("label readers/frame");

    let mut tree = IndependentTree::new(rows);
    tree.frame();
    take_labels_run();
    take_roots_run();
    let entries = Rc::new(std::cell::Cell::new(0));
    let idle = measure(
        &format!("idle recompose, {rows} rows"),
        100,
        9,
        &entries,
        || {
            tree.frame();
            entries.set(entries.get() + take_labels_run());
            take_roots_run();
        },
    );
    idle.report_as("label readers/frame");

    let mut tree = IndependentTree::new(rows);
    tree.frame();
    take_labels_run();
    take_roots_run();
    let mut moved = 0i64;
    let entries = Rc::new(std::cell::Cell::new(0));
    let one = measure(
        &format!("one row updated, {rows} rows"),
        100,
        9,
        &entries,
        || {
            moved += 1;
            tree.states[rows / 2].set(moved);
            tree.frame();
            entries.set(entries.get() + take_labels_run());
            take_roots_run();
            black_box(moved);
        },
    );
    one.report_as("label readers/frame");

    let mut tree = IndependentTree::new(rows);
    tree.frame();
    take_labels_run();
    take_roots_run();
    let mut moved = 0i64;
    let entries = Rc::new(std::cell::Cell::new(0));
    let forced = measure(
        &format!("one row updated, full pass ({rows} rows)"),
        100,
        9,
        &entries,
        || {
            moved += 1;
            tree.states[rows / 2].set(moved);
            tree.composer.mark_content_dirty();
            tree.frame();
            entries.set(entries.get() + take_labels_run());
            take_roots_run();
            black_box(moved);
        },
    );
    forced.report_as("label readers/frame");

    // Counters, read once outside the timer: what a frame actually runs.
    let mut tree = IndependentTree::new(rows);
    tree.frame();
    take_labels_run();
    take_roots_run();
    tree.states[rows / 2].set(1);
    tree.frame();
    println!(
        "  one row updated: {} root compose(s), {} label reader(s)",
        take_roots_run(),
        take_labels_run()
    );
    tree.frame();
    println!(
        "  idle:            {} root compose(s), {} label reader(s)",
        take_roots_run(),
        take_labels_run()
    );
}

/// Samples from one arm of the per-frame benchmark.
struct IndependentPhaseSamples {
    tree: IndependentTree,
    forced: bool,
    compose: Vec<Duration>,
    layout: Vec<Duration>,
    combined: Vec<Duration>,
    labels: usize,
    roots: usize,
    rows: usize,
}

impl IndependentPhaseSamples {
    fn new(rows: usize, frames: usize, forced: bool) -> Self {
        let mut tree = IndependentTree::new(rows);
        tree.frame();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Self {
            tree,
            forced,
            compose: Vec::with_capacity(frames),
            layout: Vec::with_capacity(frames),
            combined: Vec::with_capacity(frames),
            labels: 0,
            roots: 0,
            rows: 0,
        }
    }

    fn run_frame(&mut self, frame: usize, record: bool) {
        let row = self.tree.states.len() / 2;
        self.tree.states[row].set((frame + 1) as i64);
        if self.forced {
            self.tree.composer.mark_content_dirty();
        }
        let start = Instant::now();
        black_box(self.tree.recompose_only());
        let after_compose = Instant::now();
        self.tree.layout_only();
        let end = Instant::now();
        let labels = take_labels_run();
        let roots = take_roots_run();
        let rows = take_rows_run();
        if record {
            self.compose.push(after_compose - start);
            self.layout.push(end - after_compose);
            self.combined.push(end - start);
            self.labels += labels;
            self.roots += roots;
            self.rows += rows;
        }
    }

    fn report(&mut self) {
        fn report_phase(name: &str, times: &mut [Duration]) {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<18} p50 {p50:>10.3} us  p95 {p95:>10.3} us");
        }
        println!(
            "\n--- independent label phases ({} rows, {}) ---",
            self.tree.states.len(),
            if self.forced {
                "forced full pass"
            } else {
                "label restart"
            }
        );
        report_phase("recompose API", &mut self.compose);
        report_phase("layout API", &mut self.layout);
        report_phase("recompose+layout", &mut self.combined);
        let frames = self.compose.len() as f64;
        println!(
            "  per frame: {:.2} root(s), {:.2} row(s), {:.2} label reader(s)",
            self.roots as f64 / frames,
            self.rows as f64 / frames,
            self.labels as f64 / frames,
        );
    }
}

/// Alternate the arm order per frame to reduce drift from thermal or background load.
/// State writes, forced invalidation, and counter reads are outside both phase timers.
/// Counter increments inside the reader, row and root are included.
fn independent_phases(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    let mut fast = IndependentPhaseSamples::new(rows, FRAMES, false);
    let mut forced = IndependentPhaseSamples::new(rows, FRAMES, true);
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        if frame % 2 == 0 {
            fast.run_frame(frame, record);
            forced.run_frame(frame, record);
        } else {
            forced.run_frame(frame, record);
            fast.run_frame(frame, record);
        }
    }
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating order");
    println!(
        "  excludes writes and counter reads; includes counter increments and cloned row handles"
    );
    fast.report();
    forced.report();
}

/// Detailed layout accounting for the one-row label-restart scene. The policy
/// fields are nested-inclusive across the frame but mutually exclusive with
/// each other; ancestor policies do not charge descendant policy time twice.
#[cfg(feature = "bench-internals")]
struct DetailedLayoutSamples {
    tree: IndependentTree,
    recompose: Vec<Duration>,
    layout: Vec<Duration>,
    profiles: Vec<winia::layout::LayoutPhaseProfile>,
    labels: usize,
    roots: usize,
    rows: usize,
}

#[cfg(feature = "bench-internals")]
impl DetailedLayoutSamples {
    fn new(rows: usize, frames: usize) -> Self {
        let mut tree = IndependentTree::new(rows);
        tree.frame();
        let _ = tree.composer.bench_take_layout_profile();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Self {
            tree,
            recompose: Vec::with_capacity(frames),
            layout: Vec::with_capacity(frames),
            profiles: Vec::with_capacity(frames),
            labels: 0,
            roots: 0,
            rows: 0,
        }
    }

    fn frame(&mut self, frame: usize, record: bool) {
        let row = self.tree.states.len() / 2;
        self.tree.states[row].set((frame + 1) as i64);
        let compose_start = Instant::now();
        black_box(self.tree.recompose_only());
        let compose_elapsed = compose_start.elapsed();
        let start = Instant::now();
        self.tree.layout_only();
        let elapsed = start.elapsed();
        let profile = self.tree.composer.bench_take_layout_profile();
        let labels = take_labels_run();
        let roots = take_roots_run();
        let rows = take_rows_run();
        if record {
            self.recompose.push(compose_elapsed);
            self.layout.push(elapsed);
            self.profiles.push(profile);
            self.labels += labels;
            self.roots += roots;
            self.rows += rows;
        }
    }

    fn report(mut self) {
        fn report_times(name: &str, times: &mut [Duration]) {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<25} p50 {p50:>10.3} us  p95 {p95:>10.3} us");
        }
        fn report_phase(
            name: &str,
            profiles: &[winia::layout::LayoutPhaseProfile],
            select: impl Fn(&winia::layout::LayoutPhaseProfile) -> Duration,
        ) {
            let mut times: Vec<Duration> = profiles.iter().map(select).collect();
            report_times(name, &mut times);
        }

        println!(
            "\n--- detailed one-row layout phases ({} rows) ---",
            self.tree.states.len()
        );
        report_times("recompose API", &mut self.recompose);
        report_times("layout API", &mut self.layout);
        report_phase("layout body", &self.profiles, |p| p.total);
        report_phase("transaction snapshot", &self.profiles, |p| p.transaction);
        report_phase("  node geometry capture", &self.profiles, |p| {
            p.transaction_nodes
        });
        report_phase("  transaction map clones", &self.profiles, |p| {
            p.transaction_maps
        });
        report_phase("invalidation propagation", &self.profiles, |p| {
            p.invalidation
        });
        report_phase("  invalidate: consume", &self.profiles, |p| {
            p.invalidation_consume
        });
        report_phase("  invalidate: propagate", &self.profiles, |p| {
            p.invalidation_propagate
        });
        report_phase("recursive measure+place", &self.profiles, |p| {
            p.measure_place
        });
        report_phase("  exclusive policy measure", &self.profiles, |p| {
            p.policy_measure
        });
        report_phase("  exclusive policy place", &self.profiles, |p| {
            p.policy_place
        });
        report_phase("  flex per-child attributes", &self.profiles, |p| {
            p.flex_attrs
        });
        report_phase("  skia paragraph layout", &self.profiles, |p| {
            p.text_measure
        });
        report_phase("subcomposition adoption", &self.profiles, |p| p.adoption);
        report_phase("index and dirty bubbling", &self.profiles, |p| p.index);
        report_phase("  index: clear", &self.profiles, |p| p.index_clear);
        report_phase("  index: walk", &self.profiles, |p| p.index_walk);
        report_phase("dependencies and selection", &self.profiles, |p| {
            p.reconcile
        });
        report_phase("  deps: record", &self.profiles, |p| p.deps_record);
        report_phase("  deps: apply", &self.profiles, |p| p.deps_apply);
        report_phase("  selection reindex", &self.profiles, |p| {
            p.selection_reindex
        });
        report_phase("  subscription cleanup", &self.profiles, |p| {
            p.subscription_cleanup
        });
        report_phase("commit and cache pruning", &self.profiles, |p| p.commit);
        report_phase("callbacks and publication", &self.profiles, |p| p.callbacks);
        report_phase("unattributed body time", &self.profiles, |p| {
            p.total.saturating_sub(
                p.transaction
                    + p.invalidation
                    + p.measure_place
                    + p.adoption
                    + p.index
                    + p.reconcile
                    + p.commit
                    + p.callbacks,
            )
        });
        let profile_frames = self.profiles.len();
        let total_frames = self.layout.len();
        let sizes = |p: &winia::layout::LayoutPhaseProfile| {
            (
                p.layout_slot_reads_len,
                p.layout_deps_len,
                p.layout_dirty_keys_len,
                p.pending_len,
            )
        };
        let n = self.profiles.len().max(1) as f64;
        let sums = self.profiles.iter().fold((0usize, 0usize, 0usize, 0usize), |acc, p| {
            let s = sizes(p);
            (acc.0 + s.0, acc.1 + s.1, acc.2 + s.2, acc.3 + s.3)
        });
        println!(
            "  snapshot sizes per frame: {} slot-read entries, {} layout_dep states, {} dirty keys, {} pending ids",
            sums.0 as f64 / n,
            sums.1 as f64 / n,
            sums.2 as f64 / n,
            sums.3 as f64 / n,
        );
        let measured: u64 = self.profiles.iter().map(|p| p.real_measures).sum();
        let arena_slots: usize = self.profiles.iter().map(|p| p.arena_slots).sum();
        println!("  {total_frames} measured frames after 100 warmup frames");
        let calls: u64 = self.profiles.iter().map(|p| p.measure_calls).sum();
        let folds: u64 = self.profiles.iter().map(|p| p.measure_folds).sum();
        println!(
            "  per frame: {:.2} real measure call(s), {:.2} measure_node call(s) of which {:.2} folded, {:.2} arena slot(s)",
            measured as f64 / profile_frames as f64,
            calls as f64 / profile_frames as f64,
            folds as f64 / profile_frames as f64,
            arena_slots as f64 / profile_frames as f64,
        );
        println!(
            "  counters: {} root(s), {} row(s), {} label reader(s) in total",
            self.roots, self.rows, self.labels,
        );
        assert_eq!(self.labels, total_frames);
        assert_eq!(profile_frames, total_frames);
        assert_eq!(self.recompose.len(), total_frames);
        assert_eq!(self.roots, 0, "label restarts must not enter the root");
        assert_eq!(self.rows, 0, "label restarts must not enter row bodies");
        assert!(measured > 0, "layout after text updates must measure nodes");
    }
}

#[cfg(feature = "bench-internals")]
fn detailed_layout_phases(rows: usize) {
    const FRAMES: usize = 400;
    let mut samples = DetailedLayoutSamples::new(rows, FRAMES);
    for frame in 0..(100 + FRAMES) {
        samples.frame(frame, frame >= 100);
    }
    samples.report();
}

/// Same-build comparison of the layout transaction's rollback strategy.
///
/// Both arms run the same one-row scene in the same process, alternating call order per frame: one
/// keeps the old deep clone of the forward layout-read map, the other keeps a pre-image log of the
/// entries the frame rewrites.
#[cfg(feature = "bench-internals")]
struct SnapshotArm {
    tree: IndependentTree,
    layout: Vec<Duration>,
    transaction: Vec<Duration>,
    body: Vec<Duration>,
    cleanup: Vec<Duration>,
    propagate: Vec<Duration>,
    index: Vec<Duration>,
    flex_attrs: Vec<Duration>,
    text: Vec<Duration>,
    flex_body: Vec<Duration>,
    labels: usize,
    roots: usize,
    rows: usize,
}

#[cfg(feature = "bench-internals")]
impl SnapshotArm {
    fn new(
        rows: usize,
        frames: usize,
        clone_snapshot: bool,
        cleanup_every_frame: bool,
        std_dirty_hasher: bool,
        force_index_rebuild: bool,
    ) -> Self {
        let mut tree = IndependentTree::new(rows);
        tree.composer.bench_set_layout_snapshot_clone(clone_snapshot);
        tree.composer.bench_set_cleanup_every_frame(cleanup_every_frame);
        tree.composer.bench_set_dirty_std_hasher(std_dirty_hasher);
        tree.composer.bench_set_force_index_rebuild(force_index_rebuild);
        tree.frame();
        let _ = tree.composer.bench_take_layout_profile();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Self {
            tree,
            layout: Vec::with_capacity(frames),
            transaction: Vec::with_capacity(frames),
            body: Vec::with_capacity(frames),
            cleanup: Vec::with_capacity(frames),
            propagate: Vec::with_capacity(frames),
            index: Vec::with_capacity(frames),
            flex_attrs: Vec::with_capacity(frames),
            text: Vec::with_capacity(frames),
            flex_body: Vec::with_capacity(frames),
            labels: 0,
            roots: 0,
            rows: 0,
        }
    }

    fn frame(&mut self, frame: usize, record: bool) {
        let row = self.tree.states.len() / 2;
        self.tree.states[row].set((frame + 1) as i64);
        black_box(self.tree.recompose_only());
        let start = Instant::now();
        self.tree.layout_only();
        let elapsed = start.elapsed();
        let profile = self.tree.composer.bench_take_layout_profile();
        let labels = take_labels_run();
        let roots = take_roots_run();
        let rows = take_rows_run();
        if record {
            self.layout.push(elapsed);
            self.transaction.push(profile.transaction);
            self.body.push(profile.total);
            self.cleanup.push(profile.subscription_cleanup);
            self.propagate.push(profile.invalidation_propagate);
            self.index.push(profile.index);
            self.flex_attrs.push(profile.flex_attrs);
            self.text.push(profile.text_measure);
            self.flex_body.push(profile.flex_body);
            self.labels += labels;
            self.roots += roots;
            self.rows += rows;
        }
        assert!(profile.real_measures > 0, "the row's text must be measured");
    }

    fn report(&mut self, label: &str) {
        fn report(name: &str, times: &mut [Duration]) {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<30} p50 {p50:>9.2} us  p95 {p95:>9.2} us");
        }
        report(&format!("{label} transaction"), &mut self.transaction);
        report(&format!("{label} layout body"), &mut self.body);
        report(&format!("{label} layout API"), &mut self.layout);
        report(&format!("{label} subscription cleanup"), &mut self.cleanup);
        report(&format!("{label} invalidate: propagate"), &mut self.propagate);
        report(&format!("{label} index walk"), &mut self.index);
        report(&format!("{label} measure: flex attrs"), &mut self.flex_attrs);
        report(&format!("{label} measure: skia paragraph"), &mut self.text);
        report(&format!("{label} measure: flex body"), &mut self.flex_body);
        let frames = self.layout.len();
        assert_eq!(self.labels, frames, "one label reader per frame");
        assert_eq!(self.roots, 0, "label restarts must not enter the root");
        assert_eq!(self.rows, 0, "label restarts must not enter row bodies");
    }
}




#[cfg(feature = "bench-internals")]
fn index_walk_parts_benchmark(rows: usize) {
    const SAMPLES: usize = 9;
    const PASSES: usize = 200;
    use winia::layout::node::BenchIndexWalk;

    let mut tree = IndependentTree::new(rows);
    tree.frame();
    let root = tree
        .composer
        .bench_layout_root()
        .expect("the first frame commits a layout root");
    let nodes = tree.composer.arena_nodes();
    let slots = nodes.len();

    let arms: [(&str, bool, bool); 4] = [
        ("child traversal only", false, false),
        ("plus key insertion", true, false),
        ("plus dirty bubbling", false, true),
        ("full walk", true, true),
    ];
    let mut samples: Vec<Vec<Duration>> = vec![Vec::new(); arms.len()];
    let mut walk = BenchIndexWalk::new(slots);
    for sample in 0..SAMPLES {
        for pass in 0..PASSES {
            let arm = (sample * PASSES + pass) % arms.len();
            let (_, insert, bubble) = arms[arm];
            walk.clear();
            let started = Instant::now();
            let visited = walk.run(nodes, root, insert, bubble);
            samples[arm].push(started.elapsed());
            assert_eq!(visited, slots, "the walk must visit every arena slot");
        }
    }
    println!("\n--- index walk parts ({slots} slots, {SAMPLES} samples x {PASSES} passes, alternating) ---");
    for (index, (name, insert, bubble)) in arms.iter().enumerate() {
        let mut values: Vec<Duration> = samples[index].clone();
        values.sort();
        let median = values[values.len() / 2];
        let p95 = values[(values.len() * 95) / 100];
        println!("  {name:<24} insert={insert:<5} bubble={bubble:<5} p50 {:8.1} us  p95 {:8.1} us", median.as_secs_f64() * 1e6, p95.as_secs_f64() * 1e6);
    }
}

#[cfg(feature = "bench-internals")]
fn layout_dirty_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    let mut arms = [
        SnapshotArm::new(rows, FRAMES, false, false, false, false),
        SnapshotArm::new(rows, FRAMES, false, false, true, false),
    ];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    let rows = arms[0].tree.states.len();
    println!("\n--- dirty-key walk: pre-mixed hasher vs std hasher ({rows} rows, one row changes per frame) ---");
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (index, name) in [(0usize, "pre-mixed set"), (1, "std set")] {
        arms[index].report(name);
    }
}

#[cfg(feature = "bench-internals")]
fn layout_index_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    let mut arms = [
        SnapshotArm::new(rows, FRAMES, false, false, false, false),
        SnapshotArm::new(rows, FRAMES, false, false, false, true),
    ];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    let rows = arms[0].tree.states.len();
    println!("\n--- reuse index: keep it when nothing moved vs rebuild every pass ({rows} rows, one row changes per frame) ---");
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (index, name) in [(0usize, "skip when unchanged"), (1, "rebuild every pass")] {
        arms[index].report(name);
    }
}

#[cfg(feature = "bench-internals")]
fn layout_cleanup_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    let mut arms = [
        SnapshotArm::new(rows, FRAMES, false, false, false, false),
        SnapshotArm::new(rows, FRAMES, false, true, false, false),
    ];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    let rows = arms[0].tree.states.len();
    println!("\n--- subscription cleanup: moved-graph only vs every frame ({rows} rows, one row changes per frame) ---");
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (index, name) in [(0usize, "prune when moved"), (1, "prune every frame")] {
        arms[index].report(name);
    }
}

#[cfg(feature = "bench-internals")]
fn layout_snapshot_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    let mut arms = [
        SnapshotArm::new(rows, FRAMES, true, false, false, false),
        SnapshotArm::new(rows, FRAMES, false, false, false, false),
    ];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    let rows = arms[0].tree.states.len();
    println!("\n--- layout snapshot: deep clone vs pre-image log ({rows} rows, one row changes per frame) ---");
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (index, name) in [(0usize, "deep clone"), (1, "pre-image log")] {
        arms[index].report(name);
    }
}

/// Compare keeping the pass-start geometry capture with restoring geometry from the journal alone.
#[cfg(feature = "bench-internals")]
fn geometry_journal_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    struct Arm {
        tree: IndependentTree,
        layout: Vec<Duration>,
        transaction: Vec<Duration>,
        body: Vec<Duration>,
    }
    fn make_arm(rows: usize, frames: usize, oracle: bool) -> Arm {
        let mut tree = IndependentTree::new(rows);
        tree.composer.bench_set_geometry_snapshot_oracle(oracle);
        tree.frame();
        let _ = tree.composer.bench_take_layout_profile();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Arm {
            tree,
            layout: Vec::with_capacity(frames),
            transaction: Vec::with_capacity(frames),
            body: Vec::with_capacity(frames),
        }
    }
    impl Arm {
        fn frame(&mut self, frame: usize, record: bool) {
            let row = self.tree.states.len() / 2;
            self.tree.states[row].set((frame + 1) as i64);
            black_box(self.tree.recompose_only());
            let start = Instant::now();
            self.tree.layout_only();
            let elapsed = start.elapsed();
            let profile = self.tree.composer.bench_take_layout_profile();
            take_labels_run();
            take_roots_run();
            take_rows_run();
            if record {
                self.layout.push(elapsed);
                self.transaction.push(profile.transaction);
                self.body.push(profile.total);
            }
            assert!(profile.real_measures > 0, "the row's text must be measured");
        }
    }
    let mut arms = [make_arm(rows, FRAMES, true), make_arm(rows, FRAMES, false)];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    println!(
        "\n--- geometry journal: pass-start capture vs journal-only rollback ({} rows) ---",
        arms[0].tree.states.len()
    );
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (i, name) in ["with geometry capture", "journal only"].into_iter().enumerate() {
        let arm = &mut arms[i];
        for (label, times) in [
            ("layout API", &mut arm.layout),
            ("transaction", &mut arm.transaction),
            ("layout body", &mut arm.body),
        ] {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<22} {label:<12} p50 {p50:>9.2} us  p95 {p95:>9.2} us");
        }
    }
}


/// Compare flex layout that runs phase 2 without weighted children with one that skips it.
/// Price the compose dependency snapshot (six eager map clones) against the same frame with it skipped.
#[cfg(feature = "bench-internals")]
fn compose_snapshot_benchmark(rows: usize) {
    const WARMUP: usize = 50;
    const FRAMES: usize = 200;
    struct Arm {
        tree: Tree,
        compose: Vec<Duration>,
        snapshot: Vec<Duration>,
    }
    fn make_arm(rows: usize, skip: bool) -> Arm {
        let mut tree = Tree::new(rows, Kind::Text, false);
        tree.tick_reads = true;
        tree.composer.bench_set_skip_compose_deps_snapshot(skip);
        tree.frame();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Arm {
            tree,
            compose: Vec::with_capacity(FRAMES),
            snapshot: Vec::with_capacity(FRAMES),
        }
    }
    impl Arm {
        fn frame(&mut self, frame: usize, record: bool) {
            self.tree.tick.set((frame + 1) as i64);
            let start = Instant::now();
            self.tree.compose_only();
            let elapsed = start.elapsed();
            let snapshot = self.tree.composer.bench_compose_snapshot_duration();
            take_labels_run();
            take_roots_run();
            take_rows_run();
            if record {
                self.compose.push(elapsed);
                self.snapshot.push(snapshot);
            }
        }
    }
    let mut arms = [make_arm(rows, false), make_arm(rows, true)];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    println!(
        "\n--- compose dependency snapshot: on vs skipped ({} rows, one root compose per frame) ---",
        arms[0].tree.states.len()
    );
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (i, name) in ["snapshot built", "snapshot skipped"].into_iter().enumerate() {
        let arm = &mut arms[i];
        for (label, times) in [
            ("recompose API", &mut arm.compose),
            ("snapshot only", &mut arm.snapshot),
        ] {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<20} {label:<14} p50 {p50:>9.2} us  p95 {p95:>9.2} us");
        }
    }
}
#[cfg(feature = "bench-internals")]
fn layout_deps_snapshot_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    struct Arm {
        tree: IndependentTree,
        layout: Vec<Duration>,
        transaction: Vec<Duration>,
        body: Vec<Duration>,
    }
    fn make_arm(rows: usize, frames: usize, clone: bool) -> Arm {
        let mut tree = IndependentTree::new(rows);
        tree.composer.bench_set_clone_layout_deps(clone);
        tree.frame();
        let _ = tree.composer.bench_take_layout_profile();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Arm {
            tree,
            layout: Vec::with_capacity(frames),
            transaction: Vec::with_capacity(frames),
            body: Vec::with_capacity(frames),
        }
    }
    impl Arm {
        fn frame(&mut self, frame: usize, record: bool) {
            let row = self.tree.states.len() / 2;
            self.tree.states[row].set((frame + 1) as i64);
            black_box(self.tree.recompose_only());
            let start = Instant::now();
            self.tree.layout_only();
            let elapsed = start.elapsed();
            let profile = self.tree.composer.bench_take_layout_profile();
            take_labels_run();
            take_roots_run();
            take_rows_run();
            if record {
                self.layout.push(elapsed);
                self.transaction.push(profile.transaction);
                self.body.push(profile.total);
            }
            assert!(profile.real_measures > 0, "the row's text must be measured");
        }
    }
    let mut arms = [make_arm(rows, FRAMES, true), make_arm(rows, FRAMES, false)];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    println!(
        "\n--- layout dependency snapshot: deep clone vs capture-on-rebuild ({} rows, one row changes per frame) ---",
        arms[0].tree.states.len()
    );
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (i, name) in ["up-front clone", "capture on rebuild"].into_iter().enumerate() {
        let arm = &mut arms[i];
        for (label, times) in [
            ("layout API", &mut arm.layout),
            ("transaction", &mut arm.transaction),
            ("layout body", &mut arm.body),
        ] {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<20} {label:<12} p50 {p50:>9.2} us  p95 {p95:>9.2} us");
        }
    }
}

#[cfg(feature = "bench-internals")]
fn flex_unweighted_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 400;
    struct Arm {
        tree: IndependentTree,
        force: bool,
        layout: Vec<Duration>,
        flex_body: Vec<Duration>,
    }
    fn make_arm(rows: usize, frames: usize, force: bool) -> Arm {
        let mut tree = IndependentTree::new(rows);
        tree.composer.bench_set_flex_weighted_pass(force);
        tree.frame();
        let _ = tree.composer.bench_take_layout_profile();
        take_labels_run();
        take_roots_run();
        take_rows_run();
        Arm {
            tree,
            force,
            layout: Vec::with_capacity(frames),
            flex_body: Vec::with_capacity(frames),
        }
    }
    impl Arm {
        fn frame(&mut self, frame: usize, record: bool) {
            let row = self.tree.states.len() / 2;
            self.tree.states[row].set((frame + 1) as i64);
            black_box(self.tree.recompose_only());
            self.tree.composer.bench_set_flex_weighted_pass(self.force);
            let start = Instant::now();
            self.tree.layout_only();
            let elapsed = start.elapsed();
            let profile = self.tree.composer.bench_take_layout_profile();
            take_labels_run();
            take_roots_run();
            take_rows_run();
            if record {
                self.layout.push(elapsed);
                self.flex_body.push(profile.flex_body);
            }
            assert!(profile.real_measures > 0, "the row's text must be measured");
        }
    }
    let mut arms = [make_arm(rows, FRAMES, true), make_arm(rows, FRAMES, false)];
    for frame in 0..(WARMUP + FRAMES) {
        let record = frame >= WARMUP;
        let order: [usize; 2] = if frame % 2 == 0 { [0, 1] } else { [1, 0] };
        for index in order {
            arms[index].frame(frame, record);
        }
    }
    arms[0].tree.composer.bench_set_flex_weighted_pass(false);
    println!(
        "\n--- flex unweighted passes: run them vs skip them ({} rows) ---",
        arms[0].tree.states.len()
    );
    println!("  {WARMUP} warmup frames, {FRAMES} measured frames per arm; alternating call order");
    for (i, name) in ["runs phase 2", "skips phase 2"].into_iter().enumerate() {
        let arm = &mut arms[i];
        for (label, times) in [
            ("layout API", &mut arm.layout),
            ("flex body", &mut arm.flex_body),
        ] {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<16} {label:<12} p50 {p50:>9.2} us  p95 {p95:>9.2} us");
        }
    }
}

/// Compare both relocation walkers on the same tree with alternating call order.
#[cfg(feature = "bench-internals")]
fn relocation_walk_benchmark(rows: usize) {
    use winia::layout::BringIntoViewRequester;
    use winia::layout::node::LayoutNode;
    use winia::layout::relocation::{
        bench_process_bring_into_view, process_bring_into_view_clone_children,
    };

    const WARMUP: usize = 100;
    const SAMPLES: usize = 500;
    let requester = BringIntoViewRequester::new();
    let mut nodes = Vec::with_capacity(1 + rows * 5);
    nodes.push(LayoutNode::leaf(Modifier::new()));
    for row in 0..rows {
        let row_idx = nodes.len();
        nodes.push(LayoutNode::leaf(Modifier::new()));
        nodes[0].children.push(row_idx);
        let container_idx = nodes.len();
        nodes.push(LayoutNode::leaf(Modifier::new()));
        nodes[row_idx].children.push(container_idx);
        for child in 0..3 {
            let modifier = if row == rows / 2 && child == 1 {
                Modifier::new().bring_into_view_requester(&requester)
            } else {
                Modifier::new()
            };
            let leaf_idx = nodes.len();
            nodes.push(LayoutNode::leaf(modifier));
            nodes[container_idx].children.push(leaf_idx);
        }
    }
    assert_eq!(nodes.len(), 1 + rows * 5);

    for queued in [false, true] {
        let mut clone_times = Vec::with_capacity(SAMPLES);
        let mut index_times = Vec::with_capacity(SAMPLES);
        for round in 0..(WARMUP + SAMPLES) {
            for clone_children in [round % 2 == 0, round % 2 != 0] {
                if queued {
                    requester.bring_into_view();
                    assert!(requester.bench_has_pending_requests());
                }
                let start = Instant::now();
                if clone_children {
                    process_bring_into_view_clone_children(black_box(&mut nodes), 0);
                } else {
                    bench_process_bring_into_view(black_box(&mut nodes), 0);
                }
                let elapsed = start.elapsed();
                assert!(!requester.bench_has_pending_requests());
                if round >= WARMUP {
                    if clone_children {
                        clone_times.push(elapsed);
                    } else {
                        index_times.push(elapsed);
                    }
                }
            }
        }
        assert_eq!(clone_times.len(), SAMPLES);
        assert_eq!(index_times.len(), SAMPLES);
        println!(
            "\n--- relocation walk: {} ({rows} rows, {} nodes, {SAMPLES} samples/arm, {WARMUP} warmup pairs) ---",
            if queued {
                "one queued request"
            } else {
                "empty queue"
            },
            nodes.len()
        );
        for (name, times) in [
            ("clone children", &mut clone_times),
            ("index children", &mut index_times),
        ] {
            times.sort_unstable();
            let p50 = times[times.len() / 2].as_secs_f64() * 1e6;
            let p95 = times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
            println!("  {name:<20} p50 {p50:>10.3} us  p95 {p95:>10.3} us");
        }
    }
}

/// A synthetic overlay-like tree used to isolate origin-only layout.
#[cfg(feature = "bench-internals")]
struct OriginTree {
    composer: Composer,
    callbacks: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    last_x: std::sync::Arc<std::sync::atomic::AtomicU32>,
    has_callback: bool,
    times: Vec<Duration>,
}

#[cfg(feature = "bench-internals")]
impl OriginTree {
    fn new(rows: usize, frames: usize, has_callback: bool) -> Self {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

        let mut composer = Composer::new();
        let callbacks = Arc::new(AtomicUsize::new(0));
        let last_x = Arc::new(AtomicU32::new(0));
        let count = callbacks.clone();
        let last = last_x.clone();
        composer.compose(winia::app_root!(move |ctx: &mut ComposeCtx| {
            let mut modifier = Modifier::new();
            if has_callback {
                let count = count.clone();
                let last = last.clone();
                modifier = modifier.on_globally_positioned(move |position| {
                    count.fetch_add(1, Ordering::Relaxed);
                    last.store(position.x.to_bits(), Ordering::Relaxed);
                });
            }
            Column::new().modifier(modifier).build(ctx, |ctx| {
                for i in 0..rows {
                    Text::new(format!("row {i:07}")).build(ctx);
                }
            });
        }));
        composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
        Self {
            composer,
            callbacks,
            last_x,
            has_callback,
            times: Vec::with_capacity(frames),
        }
    }

    fn frame(&mut self, frame: usize, record: bool) {
        let x = if frame % 2 == 0 { 5.0 } else { 0.0 };
        self.composer.bench_set_screen_origin((x, 7.0));
        let start = Instant::now();
        self.composer
            .layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
        let elapsed = start.elapsed();
        if record {
            self.times.push(elapsed);
        }
    }

    fn report(&mut self, total_frames: usize) {
        use std::sync::atomic::Ordering;
        let expected_callbacks = if self.has_callback {
            total_frames + 1
        } else {
            0
        };
        assert_eq!(self.callbacks.load(Ordering::Relaxed), expected_callbacks);
        if self.has_callback {
            let expected_x: f32 = if (total_frames - 1) % 2 == 0 {
                5.0
            } else {
                0.0
            };
            assert_eq!(self.last_x.load(Ordering::Relaxed), expected_x.to_bits());
        }
        self.times.sort_unstable();
        let p50 = self.times[self.times.len() / 2].as_secs_f64() * 1e6;
        let p95 = self.times[(self.times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
        println!(
            "  {:<25} p50 {:>10.3} us  p95 {:>10.3} us  callbacks {}",
            if self.has_callback {
                "one root callback"
            } else {
                "no callbacks"
            },
            p50,
            p95,
            expected_callbacks
        );
    }
}

#[cfg(feature = "bench-internals")]
fn origin_layout_benchmark(rows: usize) {
    const WARMUP: usize = 200;
    const FRAMES: usize = 1000;
    let mut no_callbacks = OriginTree::new(rows, FRAMES, false);
    let mut callback = OriginTree::new(rows, FRAMES, true);
    for frame in 0..(WARMUP + FRAMES) {
        if frame % 2 == 0 {
            no_callbacks.frame(frame, frame >= WARMUP);
            callback.frame(frame, frame >= WARMUP);
        } else {
            callback.frame(frame, frame >= WARMUP);
            no_callbacks.frame(frame, frame >= WARMUP);
        }
    }
    println!("\n--- origin-only layout ({rows} rows, {FRAMES} frames, {WARMUP} warmup) ---");
    no_callbacks.report(WARMUP + FRAMES);
    callback.report(WARMUP + FRAMES);
}

/// Compare the child-list traversal choices through a real ordinary layout with a queued request.
#[cfg(feature = "bench-internals")]
struct RequesterLayoutTree {
    composer: Composer,
    requester: winia::layout::BringIntoViewRequester,
    scroll: winia::modifier::ScrollState,
    rows: usize,
    times: Vec<Duration>,
    callback_times: Vec<Duration>,
}

#[cfg(feature = "bench-internals")]
impl RequesterLayoutTree {
    fn new(rows: usize, frames: usize, clone_children: bool) -> Self {
        let mut composer = Composer::new();
        let requester = winia::layout::BringIntoViewRequester::new();
        let attached = requester.clone();
        let scroll = winia::modifier::ScrollState::new();
        let root_scroll = scroll.clone();
        composer.compose(winia::app_root!(move |ctx: &mut ComposeCtx| {
            Column::new()
                .modifier(Modifier::new().vertical_scroll(root_scroll.clone()))
                .build(ctx, |ctx| {
                    for row in 0..rows {
                        Column::new().build(ctx, |ctx| {
                            for child in 0..3 {
                                let modifier = if row == rows / 2 && child == 1 {
                                    Modifier::new().bring_into_view_requester(&attached)
                                } else {
                                    Modifier::new()
                                };
                                Text::new(format!("row {row:07} child {child}"))
                                    .modifier(modifier)
                                    .build(ctx);
                            }
                        });
                    }
                });
        }));
        composer.bench_set_relocation_clone_children(clone_children);
        composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
        Self {
            composer,
            requester,
            scroll,
            rows,
            times: Vec::with_capacity(frames),
            callback_times: Vec::with_capacity(frames),
        }
    }

    fn frame(&mut self, frame: usize, record: bool) {
        self.requester.bring_into_view();
        self.composer.bench_set_screen_origin(if frame % 2 == 0 {
            (5.0, 7.0)
        } else {
            (0.0, 7.0)
        });
        let start = Instant::now();
        self.composer
            .layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
        let elapsed = start.elapsed();
        assert!(!self.requester.bench_has_pending_requests());
        assert!(winia::animation::has_animation_for_state(
            self.scroll.offset.state_id()
        ));
        let profile = self.composer.bench_take_layout_profile();
        assert!(profile.transaction > Duration::ZERO);
        assert_eq!(
            profile.arena_slots,
            1 + self.rows * 4,
            "one scrolling root, 800 row containers, and three text leaves per row",
        );
        if record {
            self.times.push(elapsed);
            self.callback_times.push(profile.callbacks);
        }
    }

    fn report(&mut self, label: &str) {
        self.times.sort_unstable();
        self.callback_times.sort_unstable();
        let p50 = self.times[self.times.len() / 2].as_secs_f64() * 1e6;
        let p95 = self.times[(self.times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1e6;
        let callback_p50 = self.callback_times[self.callback_times.len() / 2].as_secs_f64() * 1e6;
        let callback_p95 = self.callback_times[(self.callback_times.len() * 95).div_ceil(100) - 1]
            .as_secs_f64()
            * 1e6;
        println!(
            "  {label:<20} total p50 {p50:>9.3} us  p95 {p95:>9.3} us  callbacks p50 {callback_p50:>9.3} us  p95 {callback_p95:>9.3} us"
        );
    }
}

#[cfg(feature = "bench-internals")]
fn requester_layout_benchmark(rows: usize) {
    const WARMUP: usize = 100;
    const FRAMES: usize = 500;
    let mut clone = RequesterLayoutTree::new(rows, FRAMES, true);
    let mut index = RequesterLayoutTree::new(rows, FRAMES, false);
    for frame in 0..(WARMUP + FRAMES) {
        if frame % 2 == 0 {
            clone.frame(frame, frame >= WARMUP);
            index.frame(frame, frame >= WARMUP);
        } else {
            index.frame(frame, frame >= WARMUP);
            clone.frame(frame, frame >= WARMUP);
        }
    }
    println!(
        "\n--- ordinary layout with one queued request ({rows} rows, 3201 nodes, {FRAMES} frames, {WARMUP} warmup) ---"
    );
    clone.report("clone children");
    index.report("index children");
}

fn collections() -> Vec<Result> {
    let mut out = Vec::new();
    for len in [100usize, 1000, 10_000] {
        // Reading the value. `State<Vec>` hands back a FULL clone of the vector, and a reader does that
        // every time it renders — this is the difference that matters for a list on screen.
        let vec_state: State<Vec<i64>> = State::new((0..len as i64).collect());
        let read_state = measure(
            &format!("State<Vec> read, {len} items"),
            500,
            9,
            &Rc::new(std::cell::Cell::new(0)),
            || {
                black_box(vec_state.get().len());
            },
        );
        out.push(read_state);

        let list: winia::StateList<i64> = winia::StateList::from_vec((0..len as i64).collect());
        let read_list = measure(
            &format!("StateList read (snapshot), {len} items"),
            500,
            9,
            &Rc::new(std::cell::Cell::new(0)),
            || {
                black_box(list.snapshot().len());
            },
        );
        out.push(read_list);

        // Mutating: both copy the contents (`State` owns its value, the list publishes a new snapshot),
        // so what differs here is the comparison `State::set` runs and the extra clone — not the copy.
        let vec_state: State<Vec<i64>> = State::new((0..len as i64).collect());
        let mut n = 0i64;
        let cloned = measure(
            &format!("State<Vec> push, {len} items"),
            200,
            9,
            &Rc::new(std::cell::Cell::new(0)),
            || {
                n += 1;
                let mut next = vec_state.peek().clone();
                next.push(n);
                let produced = next.len();
                vec_state.set(next);
                black_box(produced);
            },
        );
        out.push(cloned);

        let list: winia::StateList<i64> = winia::StateList::from_vec((0..len as i64).collect());
        let mut n = 0i64;
        let shared = measure(
            &format!("StateList push, {len} items"),
            200,
            9,
            &Rc::new(std::cell::Cell::new(0)),
            || {
                n += 1;
                list.push(n);
                black_box(list.peek().len());
            },
        );
        out.push(shared);
    }
    out
}

fn main() {
    println!("winia recomposition benchmarks");
    // The composer has #[cfg(debug_assertions)] instrumentation that calls std::env::var PER SKIPPED
    // GROUP; if this profile enables debug assertions, every figure below is instrumented, not
    // production. Printed so the numbers can never be read without knowing which build produced them.
    println!("(debug_assertions = {})", cfg!(debug_assertions));
    println!("(median of 9 sample averages; per-frame counters identify the work performed)\n");

    // A fast path to run one scene while iterating on it: `cargo bench -p winia -- container`.
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-origin") {
        origin_layout_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-phases") {
        detailed_layout_phases(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "relocation-walk") {
        relocation_walk_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-requesters") {
        requester_layout_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-snapshot") {
        layout_snapshot_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "geometry-journal") {
        geometry_journal_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "compose-snapshot") {
        compose_snapshot_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-deps-snapshot") {
        layout_deps_snapshot_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "flex-unweighted") {
        flex_unweighted_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-cleanup") {
        layout_cleanup_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-dirty") {
        layout_dirty_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "index-walk-parts") {
        index_walk_parts_benchmark(800);
        return;
    }
    #[cfg(feature = "bench-internals")]
    if args.iter().any(|a| a == "layout-index") {
        layout_index_benchmark(800);
        return;
    }
    if args.iter().any(|a| a == "container") {
        container_dirty();
        return;
    }
    // Per-frame phase timings, alone: `cargo bench -p winia --bench recompose -- independent-phases`.
    if args.iter().any(|a| a == "independent-phases") {
        independent_phases(800);
        return;
    }
    // Independent labels, alone: `cargo bench -p winia -- independent`.
    if args.iter().any(|a| a == "independent") {
        independent(800);
        return;
    }
    // The subcomposition cost, alone: `cargo bench -p winia -- subcompose`.
    if args.iter().any(|a| a == "subcompose") {
        scaling(
            Kind::SubBox,
            false,
            "subcompose: one BoxWithConstraints per row (read against `boxes`, same shape)",
        );
        layout_reality(Kind::SubBox, "subcompose");
        return;
    }
    scaling(
        Kind::Boxes,
        false,
        "boxes: the framework's own machinery (no text shaping)",
    );
    println!();
    scaling(
        Kind::Text,
        false,
        "text: a realistic row (text shaping dominates)",
    );
    println!();
    // The same row shape as `boxes` with ONE measure-time subcomposition per row, so the difference
    // between the two tables is what the subcomposition costs a frame.
    scaling(
        Kind::SubBox,
        false,
        "subcompose: one BoxWithConstraints per row (compare with `boxes`)",
    );

    dirty_position(800);

    container_dirty();

    layout_reality(Kind::Boxes, "boxes");
    layout_reality(Kind::Text, "text");

    breakdown(Kind::Boxes, false, 800);
    println!();
    scaling(
        Kind::Boxes,
        true,
        "boxes, state read INSIDE the row (read placement)",
    );
    breakdown(Kind::Boxes, true, 800);
    breakdown(Kind::Text, false, 800);
    independent(800);

    println!("\ncollections: reading, then mutating");
    for result in collections() {
        result.report();
    }

    println!(
        "\nReading the \"groups entered\" column is what makes a timing trustworthy: it says exactly \
         how\nmuch of the tree recomposed. It is 0.00 on an idle frame and 1.00 when one row moves, at \
         every\nsize — the scoping claim holds. The TIME is a different matter, and the breakdown above \
         is where\nit goes; docs/benchmarks.md reads the numbers."
    );
}
