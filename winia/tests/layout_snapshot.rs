//! Layout snapshot tests — no pixel rendering; directly verify the LayoutNode tree structure.
//!
//! After compose + layout, check node position, size and children relationships.

use winia::components::Text;
use winia::layout::constraints::Constraints;
use winia::layout::{Column, Row};
use winia::modifier::Modifier;
use winia::runtime::composer::Composer;

#[test]
fn leaf_node_has_correct_size() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().size(100.0, 50.0));
        ctx.end_node();
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 200.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    assert_eq!(root.measured_size.width, 100.0);
    assert_eq!(root.measured_size.height, 50.0);
    assert_eq!(root.position.x, 0.0);
    assert_eq!(root.position.y, 0.0);
    assert!(root.children.is_empty());
}

#[test]
fn column_has_two_children() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Column::new().build(ctx, |ctx| {
            let k1 = ctx.next_key();
            ctx.start_leaf(k1, Modifier::new().size(200.0, 30.0));
            ctx.end_node();
            let k2 = ctx.next_key();
            ctx.start_leaf(k2, Modifier::new().size(200.0, 20.0));
            ctx.end_node();
        });
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 100.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    assert_eq!(root.children.len(), 2, "Column should have 2 children");
}

#[test]
fn column_children_stacked_vertically() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Column::new().build(ctx, |ctx| {
            let k1 = ctx.next_key();
            ctx.start_leaf(k1, Modifier::new().size(200.0, 30.0));
            ctx.end_node();
            let k2 = ctx.next_key();
            ctx.start_leaf(k2, Modifier::new().size(200.0, 20.0));
            ctx.end_node();
        });
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 100.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    let child0 = &nodes[root.children[0]];
    let child1 = &nodes[root.children[1]];

    // First child at y=0
    assert_eq!(child0.position.y, 0.0);
    assert_eq!(child0.measured_size.height, 30.0);

    // Second child at y = first child's height (vertical stacking)
    assert_eq!(child1.position.y, 30.0);
    assert_eq!(child1.measured_size.height, 20.0);
}

#[test]
fn row_children_arranged_horizontally() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Row::new().build(ctx, |ctx| {
            let k1 = ctx.next_key();
            ctx.start_leaf(k1, Modifier::new().size(50.0, 40.0));
            ctx.end_node();
            let k2 = ctx.next_key();
            ctx.start_leaf(k2, Modifier::new().size(70.0, 40.0));
            ctx.end_node();
        });
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 40.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    let child0 = &nodes[root.children[0]];
    let child1 = &nodes[root.children[1]];

    assert_eq!(child0.position.x, 0.0);
    assert_eq!(child0.measured_size.width, 50.0);

    assert_eq!(child1.position.x, 50.0); // immediately after the first one
    assert_eq!(child1.measured_size.width, 70.0);
}

#[test]
fn padding_offsets_children() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Column::new()
            .modifier(Modifier::new().padding(10.0))
            .build(ctx, |ctx| {
                let k1 = ctx.next_key();
                ctx.start_leaf(k1, Modifier::new().size(100.0, 20.0));
                ctx.end_node();
            });
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 200.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    let child = &nodes[root.children[0]];

    // padding 10 should offset children by (10, 10)
    assert_eq!(child.position.x, 10.0, "padding should offset x");
    assert_eq!(child.position.y, 10.0, "padding should offset y");
}

#[test]
fn fill_max_width_expands_to_parent() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Column::new().build(ctx, |ctx| {
            let k1 = ctx.next_key();
            ctx.start_leaf(
                k1,
                Modifier::new().fill_max_width().size(SizeValue::Auto, 20.0),
            );
            ctx.end_node();
        });
    }));

    use winia::layout::SizeValue;
    composer.layout(Constraints::new(0.0, 300.0, 0.0, 100.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    let child = &nodes[root.children[0]];
    assert_eq!(
        child.measured_size.width, 300.0,
        "fill_max_width child should fill parent width"
    );
}

#[test]
fn text_leaf_has_measured_size() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Text::new("Hello").font_size(20.0).build(ctx);
    }));
    composer.layout(Constraints::new(0.0, 400.0, 0.0, 100.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    assert!(
        root.measured_size.width > 0.0,
        "text should have non-zero width"
    );
    assert!(
        root.measured_size.height > 0.0,
        "text should have non-zero height"
    );
}

#[test]
fn nested_column_in_row() {
    let mut composer = Composer::new();
    composer.compose(winia::app_root!(|ctx| {
        Row::new().build(ctx, |ctx| {
            Column::new()
                .modifier(Modifier::new().size(80.0, 60.0))
                .build(ctx, |ctx| {
                    let k1 = ctx.next_key();
                    ctx.start_leaf(k1, Modifier::new().size(80.0, 30.0));
                    ctx.end_node();
                    let k2 = ctx.next_key();
                    ctx.start_leaf(k2, Modifier::new().size(80.0, 30.0));
                    ctx.end_node();
                });
            // Second Column
            Column::new()
                .modifier(Modifier::new().fill_max_width().fill_max_height())
                .build(ctx, |ctx| {
                    let k3 = ctx.next_key();
                    ctx.start_leaf(k3, Modifier::new().fill_max_width().fill_max_height());
                    ctx.end_node();
                });
        });
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 60.0));

    let root_idx = composer.layout_root_idx().expect("root exists");
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    assert_eq!(root.children.len(), 2, "Row should have 2 Column children");

    // First Column has width 80
    let col0 = &nodes[root.children[0]];
    assert_eq!(col0.measured_size.width, 80.0);
    assert_eq!(col0.children.len(), 2);

    // Second Column fills the remaining width of 120
    let col1 = &nodes[root.children[1]];
    assert_eq!(col1.measured_size.width, 120.0);
    assert_eq!(col1.children.len(), 1);
}
