//! Two independent fixtures replay the same scripted inputs and must produce the same
//! normalized tree, paint inputs and side effects (design section 10).
//!
//! Each fixture owns its own `Composer` and its own state handles; only the script is shared.
//! Arena indices are fixture-local, so the snapshot replaces them with preorder ordinals and
//! records slot keys, the parent ordinal, position, measured size and child order. Global
//! counters (pending ids, reuse-index size, arena size) are compared by count because state ids
//! themselves are process-global.

use super::Composer;
use crate::layout::Constraints;
use crate::modifier::Modifier;
use crate::runtime::state::State;
use std::sync::{Arc, Mutex};

fn build(
    ctx: &mut super::ComposeCtx,
    order: &State<Vec<u32>>,
    scale: &State<f32>,
    effects: &Arc<Mutex<Vec<String>>>,
) {
    let root = ctx.next_key();
    ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
    for id in order.get() {
        ctx.key(id, |ctx| {
            let height = scale.get();
            let effects = effects.clone();
            ctx.side_effect(move || effects.lock().unwrap().push(format!("effect {id}")));
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(40.0, height));
            ctx.end_node();
        });
    }
    ctx.end_node();
}

struct Fixture {
    composer: Composer,
    order: State<Vec<u32>>,
    scale: State<f32>,
    effects: Arc<Mutex<Vec<String>>>,
    started: bool,
}

impl Fixture {
    fn new() -> Self {
        Self {
            composer: Composer::new(),
            order: State::new(vec![1, 2, 3]),
            scale: State::new(10.0),
            effects: Arc::new(Mutex::new(Vec::new())),
            started: false,
        }
    }

    /// Runs one scripted step and returns the side effects it published. Clearing first makes the
    /// log describe this step only, which is what two fixtures compare.
    fn step(&mut self, order: Vec<u32>, scale: f32, bounds: Constraints) -> Vec<String> {
        self.effects.lock().unwrap().clear();
        self.order.set(order);
        self.scale.set(scale);
        let order = self.order.clone();
        let scale = self.scale.clone();
        let effects = self.effects.clone();
        let build = move |ctx: &mut super::ComposeCtx| build(ctx, &order, &scale, &effects);
        if self.started {
            self.composer.recompose(build);
        } else {
            self.composer.compose(build);
            self.started = true;
        }
        self.composer.layout(bounds);
        self.effects.lock().unwrap().clone()
    }
}

fn normalized_tree(composer: &Composer) -> Vec<String> {
    fn walk(
        nodes: &[crate::layout::node::LayoutNode],
        idx: usize,
        parent: Option<usize>,
        ordinal: &mut usize,
        out: &mut Vec<String>,
    ) -> usize {
        let mine = *ordinal;
        *ordinal += 1;
        let mut children = Vec::with_capacity(nodes[idx].children.len());
        for &child in &nodes[idx].children {
            children.push(walk(nodes, child, Some(mine), ordinal, out));
        }
        let node = &nodes[idx];
        out.push(format!(
            "{mine}|key={:016x}|parent={parent:?}|pos={},{}|size={},{}|children={children:?}|sub={}|text={:?}|lines={:?}|recipe={}",
            node.slot_key,
            node.position.x.to_bits(),
            node.position.y.to_bits(),
            node.measured_size.width.to_bits(),
            node.measured_size.height.to_bits(),
            node.subcomposed,
            // Paint reads these, so two fixtures that agree on geometry but disagree on the text
            // snapshot, the alignment lines or the placement recipe would still paint differently.
            node.last_text.as_ref().map(|text| text.0.as_str()),
            node.alignment_lines,
            node.placements_cache.len(),
        ));
        mine
    }
    let mut out = Vec::new();
    if let Some(root) = composer.layout_root_idx() {
        let mut ordinal = 0;
        walk(&composer.arena.nodes, root, None, &mut ordinal, &mut out);
    }
    out
}

fn counters(composer: &Composer) -> (usize, usize, usize) {
    (
        composer.pending_states.pending_ids().len(),
        composer.prev_node_by_key.len(),
        composer.arena.nodes.len(),
    )
}

fn script() -> Vec<(Vec<u32>, f32, Constraints)> {
    let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
    vec![
        (vec![1, 2, 3], 10.0, bounds),
        (vec![3, 1, 4], 10.0, bounds),
        (vec![3, 1, 4], 20.0, bounds),
        (vec![4, 2, 3, 1], 20.0, Constraints::new(0.0, 200.0, 0.0, 400.0)),
        (vec![4], 20.0, Constraints::new(0.0, 150.0, 0.0, 150.0)),
    ]
}

/// One line per script step: the normalized tree, the side effects and the bookkeeping counts.
fn script_snapshot() -> Vec<String> {
    let mut fixture = Fixture::new();
    let mut out = Vec::new();
    for (index, (order, scale, bounds)) in script().into_iter().enumerate() {
        let effects = fixture.step(order, scale, bounds);
        out.push(format!(
            "step {index}: tree={:?} effects={effects:?} counters={:?}",
            normalized_tree(&fixture.composer),
            counters(&fixture.composer),
        ));
    }
    out
}

#[test]
fn two_fixtures_replaying_one_script_produce_the_same_tree() {
    let mut first = Fixture::new();
    let mut second = Fixture::new();
    let steps = script();
    for (index, (order, scale, bounds)) in steps.into_iter().enumerate() {
        let first_effects = first.step(order.clone(), scale, bounds);
        let second_effects = second.step(order, scale, bounds);
        assert_eq!(
            first_effects, second_effects,
            "step {index} must publish the same side effects"
        );
        if index == 0 {
            assert!(!first_effects.is_empty(), "the first step must publish effects");
        }
        let a = normalized_tree(&first.composer);
        let b = normalized_tree(&second.composer);
        assert_eq!(a, b, "step {index} must produce the same normalized tree");
        assert_eq!(
            counters(&first.composer),
            counters(&second.composer),
            "step {index} must leave the same pending and reuse bookkeeping counts"
        );
        assert!(!a.is_empty(), "step {index} must have laid out a tree");
    }
}

/// §10: an independent process replaying the same script must print the same snapshot. The child is
/// this test binary re-entered with a filter and a marker env var, so the gate needs no extra
/// fixture executable.
#[test]
fn two_processes_produce_the_same_replay_snapshot() {
    const MARKER: &str = "WINIA_REPLAY|";
    const CHILD: &str = "WINIA_REPLAY_CHILD";
    const NAME: &str =
        "runtime::composer::replay_tests::two_processes_produce_the_same_replay_snapshot";

    if std::env::var(CHILD).is_ok() {
        // End the harness's unterminated "test ... " line before the first marker.
        println!();
        for line in script_snapshot() {
            println!("{MARKER}{line}");
        }
        return;
    }

    let exe = std::env::current_exe().expect("the test binary path");
    let run = || -> Vec<String> {
        let output = std::process::Command::new(&exe)
            .args(["--exact", NAME, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .expect("spawn the replay child");
        assert!(
            output.status.success(),
            "child failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.rfind(MARKER).map(|at| &line[at + MARKER.len()..]))
            .map(str::to_owned)
            .collect()
    };

    let first = run();
    let second = run();
    assert!(!first.is_empty(), "the child printed a snapshot");
    assert_eq!(first, second, "two processes must replay identically");
    assert_eq!(first, script_snapshot(), "the child matches this process");
}

