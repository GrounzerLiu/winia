//! Modifier-node lifecycle: what `sync_modifier_nodes` and `Drop` must call, and how often.

use super::*;
use crate::modifier::{Modifier, ModifierNode};
use std::sync::Arc;
use std::sync::Mutex;

type Log = Arc<Mutex<Vec<String>>>;

/// A draw node that records every lifecycle callback it receives.
#[derive(Debug, Clone)]
struct ProbeNode {
    key: &'static str,
    log: Log,
}

impl ProbeNode {
    fn new(key: &'static str, log: &Log) -> Self {
        Self {
            key,
            log: Arc::clone(log),
        }
    }

    fn record(&self, event: &str) {
        self.log
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(format!("{event}:{}", self.key));
    }
}

impl crate::modifier::DrawNode for ProbeNode {
    fn draw(&self, _canvas: &skia_safe::Canvas, _rect: skia_safe::Rect) {}
    fn node_key(&self) -> String {
        self.key.to_owned()
    }
    fn on_attach(&self) {
        self.record("attach");
    }
    fn on_update(&self) {
        self.record("update");
    }
    fn on_detach(&self) {
        self.record("detach");
    }
}

fn log() -> Log {
    Arc::new(Mutex::new(Vec::new()))
}

fn events(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// Build a chain from shared node handles, so a test can hand the SAME instance to two chains.
fn modifier_with(nodes: Vec<Arc<dyn crate::modifier::DrawNode>>) -> Modifier {
    let mut modifier = Modifier::new();
    for node in nodes {
        modifier = modifier.push_node(ModifierNode::Draw(node));
    }
    modifier
}

/// One fresh instance wrapped as the trait object `modifier_with` takes.
fn probe(key: &'static str, log: &Log) -> Arc<dyn crate::modifier::DrawNode> {
    Arc::new(ProbeNode::new(key, log))
}

/// A node is attached when its layout node is created, and not again while the chain is unchanged.
#[test]
fn attach_fires_once_per_placement() {
    let log = log();
    let mut node = LayoutNode::new(modifier_with(vec![probe("a", &log)]), None);
    assert_eq!(events(&log), vec!["attach:a"]);

    // A frame that re-materializes the same chain: same instances, so nothing fires.
    crate::layout::node::sync_modifier_nodes(&mut node);
    crate::layout::node::sync_modifier_nodes(&mut node);
    assert_eq!(events(&log), vec!["attach:a"]);
}

/// The same key behind a new instance is an update, not a second attach.
#[test]
fn replacing_the_instance_fires_update() {
    let log = log();
    let mut node = LayoutNode::new(modifier_with(vec![probe("a", &log)]), None);
    node.modifier = modifier_with(vec![probe("a", &log)]);
    crate::layout::node::sync_modifier_nodes(&mut node);
    assert_eq!(events(&log), vec!["attach:a", "update:a"]);
}

/// A key that leaves the chain is detached; the survivors are not.
#[test]
fn removing_a_node_detaches_it() {
    let log = log();
    // The survivor has to be the SAME instance: a new instance behind the same key is an update.
    let kept = probe("a", &log);
    let mut node = LayoutNode::new(
        modifier_with(vec![Arc::clone(&kept), probe("b", &log)]),
        None,
    );
    node.modifier = modifier_with(vec![Arc::clone(&kept)]);
    crate::layout::node::sync_modifier_nodes(&mut node);
    assert_eq!(
        events(&log),
        vec!["attach:a", "attach:b", "detach:b"],
        "only the removed node detaches"
    );
}

/// Dropping the layout node detaches what is still attached, newest first.
#[test]
fn drop_detaches_in_reverse_order() {
    let log = log();
    {
        let _node = LayoutNode::new(
            modifier_with(vec![probe("a", &log), probe("b", &log)]),
            None,
        );
    }
    assert_eq!(
        events(&log),
        vec!["attach:a", "attach:b", "detach:b", "detach:a"]
    );
}

/// A node that appears for the first time attaches.
#[test]
fn adding_a_node_attaches_it() {
    let log = log();
    let mut node = LayoutNode::new(Modifier::new(), None);
    node.modifier = modifier_with(vec![probe("a", &log)]);
    crate::layout::node::sync_modifier_nodes(&mut node);
    assert_eq!(events(&log), vec!["attach:a"]);
    assert_eq!(node.attached_modifier_nodes.len(), 1);
    assert!(matches!(
        node.attached_modifier_nodes[0].node,
        ModifierNode::Draw(_)
    ));
}

/// Removing a node from the arena detaches what was attached to it.
#[test]
fn freeing_a_node_detaches_its_modifier_nodes() {
    let log = log();
    let mut arena = NodeArena::new();
    let index = arena.alloc(LayoutNode::new(modifier_with(vec![probe("a", &log)]), None));
    assert_eq!(events(&log), vec!["attach:a"]);
    arena.free_node(index);
    assert_eq!(events(&log), vec!["attach:a", "detach:a"]);
}

/// The removal path and the drop path must agree on order: detach first, then `on_remove`.
#[test]
fn detach_runs_before_on_remove_on_both_paths() {
    let log = log();
    // Both callbacks record into the same list, so the assertion compares their real order.
    let log_for_remove = Arc::clone(&log);

    let mut arena = NodeArena::new();
    let mut node = LayoutNode::new(modifier_with(vec![probe("a", &log)]), None);
    node.on_remove = Some(Box::new(move || {
        log_for_remove
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push("on_remove".to_owned());
    }));
    let index = arena.alloc(node);
    arena.free_node(index);

    assert_eq!(
        events(&log),
        vec!["attach:a", "detach:a", "on_remove"],
        "the message nodes leave before the composition cleanup runs"
    );
}
