//! Two independent fixtures replay the same scripted inputs and must produce the same
//! normalized tree (design section 10, first cut).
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

fn build(ctx: &mut super::ComposeCtx, order: &State<Vec<u32>>, scale: &State<f32>) {
    let root = ctx.next_key();
    ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
    for id in order.get() {
        ctx.key(id, |ctx| {
            let height = scale.get();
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
    started: bool,
}

impl Fixture {
    fn new() -> Self {
        Self {
            composer: Composer::new(),
            order: State::new(vec![1, 2, 3]),
            scale: State::new(10.0),
            started: false,
        }
    }

    fn step(&mut self, order: Vec<u32>, scale: f32, bounds: Constraints) {
        self.order.set(order);
        self.scale.set(scale);
        let order = self.order.clone();
        let scale = self.scale.clone();
        let build = move |ctx: &mut super::ComposeCtx| build(ctx, &order, &scale);
        if self.started {
            self.composer.recompose(build);
        } else {
            self.composer.compose(build);
            self.started = true;
        }
        self.composer.layout(bounds);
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
            "{mine}|key={:016x}|parent={parent:?}|pos={},{}|size={},{}|children={children:?}|sub={}",
            node.slot_key,
            node.position.x.to_bits(),
            node.position.y.to_bits(),
            node.measured_size.width.to_bits(),
            node.measured_size.height.to_bits(),
            node.subcomposed,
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

#[test]
fn two_fixtures_replaying_one_script_produce_the_same_tree() {
    let mut first = Fixture::new();
    let mut second = Fixture::new();
    let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
    let steps: [(Vec<u32>, f32, Constraints); 5] = [
        (vec![1, 2, 3], 10.0, bounds),
        (vec![3, 1, 4], 10.0, bounds),
        (vec![3, 1, 4], 20.0, bounds),
        (vec![4, 2, 3, 1], 20.0, Constraints::new(0.0, 200.0, 0.0, 400.0)),
        (vec![4], 20.0, Constraints::new(0.0, 150.0, 0.0, 150.0)),
    ];
    for (index, (order, scale, bounds)) in steps.into_iter().enumerate() {
        first.step(order.clone(), scale, bounds);
        second.step(order, scale, bounds);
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
