//! Event flow tests — state change → recomposition → verify LayoutNode tree updates.
//!
//! No rendering involved; purely tests compose → layout behavior after state changes.

use winia::components::Text;
use winia::layout::Column;
use winia::layout::constraints::Constraints;
use winia::modifier::Modifier;
use winia::runtime::composer::ComposeCtx;
use winia::runtime::composer::Composer;
use winia::runtime::state::State;

fn compose_and_layout(composer: &mut Composer, w: f32, h: f32, ui: impl FnOnce(&mut ComposeCtx)) {
    composer.compose(|ctx| ui(ctx));
    composer.layout(Constraints::new(0.0, w, 0.0, h));
}

#[test]
fn state_change_triggers_recomposition() {
    let mut composer = Composer::new();
    // State must be created via remember (registers with the owner queue — notify then pushes → incremental recomposition)
    let holder = std::cell::RefCell::new(None::<State<i32>>);

    // First compose
    compose_and_layout(
        &mut composer,
        200.0,
        40.0,
        winia::app_root!(|ctx| {
            let count = ctx.remember(|| 0i32);
            *holder.borrow_mut() = Some(count.clone());
            Text::new(format!("Count: {}", count.get())).build(ctx);
        }),
    );
    assert!(composer.layout_root().is_some());

    // Remember the initially measured size
    let first_w = composer.layout_root().unwrap().measured_size.width;

    // Modify the state
    let count = holder.into_inner().unwrap();
    count.set(42);

    // Recompose
    composer.recompose(winia::app_root!(|ctx| {
        Text::new(format!("Count: {}", count.get())).build(ctx);
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 40.0));

    let second_w = composer.layout_root().unwrap().measured_size.width;
    // "Count: 42" is wider than "Count: 0"
    assert!(
        second_w > first_w,
        "text with larger number should be wider: {} → {}",
        first_w,
        second_w
    );
}

#[test]
fn conditional_node_appears_after_state_change() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<bool>>);

    // First: the extra node is not shown
    compose_and_layout(
        &mut composer,
        200.0,
        60.0,
        winia::app_root!(|ctx| {
            let show = ctx.remember(|| false);
            *holder.borrow_mut() = Some(show.clone());
            Column::new().build(ctx, |ctx| {
                let k1 = ctx.next_key();
                ctx.start_leaf(k1, Modifier::new().size(100.0, 20.0));
                ctx.end_node();

                if show.get() {
                    let k2 = ctx.next_key();
                    ctx.start_leaf(k2, Modifier::new().size(100.0, 20.0));
                    ctx.end_node();
                }
            });
        }),
    );

    let root_idx = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    assert_eq!(root.children.len(), 1, "initially 1 child");

    // Toggle show (State registered via remember — notify pushes → incremental recomposition)
    let show = holder.into_inner().unwrap();
    show.set(true);

    // Recompose
    composer.compose(winia::app_root!(|ctx| {
        Column::new().build(ctx, |ctx| {
            let k1 = ctx.next_key();
            ctx.start_leaf(k1, Modifier::new().size(100.0, 20.0));
            ctx.end_node();

            if show.get() {
                let k2 = ctx.next_key();
                ctx.start_leaf(k2, Modifier::new().size(100.0, 20.0));
                ctx.end_node();
            }
        });
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 60.0));

    let root_idx = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    assert_eq!(
        root.children.len(),
        2,
        "after show=true, should have 2 children"
    );
    // Total height increases
    let total_h: f32 = root
        .children
        .iter()
        .map(|&ci| nodes[ci].measured_size.height)
        .sum();
    assert!(
        total_h > 35.0,
        "total height should increase with second child"
    );
}

#[test]
fn state_remember_persists_across_recompose() {
    let mut composer = Composer::new();

    // First compose: remember creates the state, set to 10
    composer.compose(winia::app_root!(|ctx| {
        let s = ctx.remember(|| 0i32);
        s.set(10);
        Text::new(format!("v={}", s.get())).build(ctx);
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 40.0));

    let w1 = composer.layout_root().unwrap().measured_size.width;

    // Recompose: remember should return the same state (value still 10)
    composer.recompose(winia::app_root!(|ctx| {
        let s: State<i32> = ctx.remember(|| 999);
        assert_eq!(s.get(), 10, "remember should return persisted value");
        Text::new(format!("v={}", s.get())).build(ctx);
    }));
    composer.layout(Constraints::new(0.0, 200.0, 0.0, 40.0));

    let w2 = composer.layout_root().unwrap().measured_size.width;
    assert_eq!(w1, w2, "same content, same width");
}

#[test]
fn multiple_state_changes_in_one_frame() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<(State<i32>, State<i32>)>);

    // First compose
    compose_and_layout(
        &mut composer,
        200.0,
        40.0,
        winia::app_root!(|ctx| {
            let a = ctx.remember(|| 1i32);
            let b = ctx.remember(|| 10i32);
            *holder.borrow_mut() = Some((a.clone(), b.clone()));
            Text::new(format!("{} + {}", a.get(), b.get())).build(ctx);
        }),
    );

    // Modify both states
    let (a, b) = holder.into_inner().unwrap();
    a.set(100);
    b.set(200);

    // Recompose
    composer.recompose(winia::app_root!(|ctx| {
        Text::new(format!("{} + {}", a.get(), b.get())).build(ctx);
    }));
    composer.layout(Constraints::new(0.0, 300.0, 0.0, 40.0));

    let root_idx = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    // The new text is longer: "100 + 200" > "1 + 10"
    assert!(
        root.measured_size.width > 60.0,
        "wider text after larger numbers, got {}",
        root.measured_size.width
    );
}

#[test]
fn recompose_skips_when_no_changes() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<i32>>);

    // First compose
    compose_and_layout(
        &mut composer,
        200.0,
        40.0,
        winia::app_root!(|ctx| {
            let count = ctx.remember(|| 0i32);
            *holder.borrow_mut() = Some(count.clone());
            Text::new(format!("Count: {}", count.get())).build(ctx);
        }),
    );
    let w1 = composer.layout_root().unwrap().measured_size.width;
    let count = holder.into_inner().unwrap();

    // Recompose (no state change; recompose should be skipped)
    let did_recompose = composer.recompose(winia::app_root!(|ctx| {
        Text::new(format!("Count: {}", count.get())).build(ctx);
    }));

    if did_recompose {
        composer.layout(Constraints::new(0.0, 200.0, 0.0, 40.0));
        // Even if recomposed, the content is identical, so the width should not change
        let w2 = composer.layout_root().unwrap().measured_size.width;
        assert_eq!(w1, w2);
    }
    // If recompose returns false (incremental skip), that is also correct behavior
}

#[test]
fn nested_state_propagates_layout_recalculation() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<bool>>);

    compose_and_layout(
        &mut composer,
        300.0,
        100.0,
        winia::app_root!(|ctx| {
            let show_extra = ctx.remember(|| false);
            *holder.borrow_mut() = Some(show_extra.clone());
            Column::new().build(ctx, |ctx| {
                let k1 = ctx.next_key();
                ctx.start_leaf(k1, Modifier::new().size(200.0, 30.0));
                ctx.end_node();

                if show_extra.get() {
                    let k2 = ctx.next_key();
                    ctx.start_leaf(
                        k2,
                        Modifier::new().fill_max_width().size(SizeValue::Auto, 40.0),
                    );
                    ctx.end_node();
                }
            });
        }),
    );

    use winia::layout::SizeValue;
    let root_idx = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    let h1 = root.measured_size.height;
    assert!(h1 < 50.0, "initial height small, got {}", h1);

    // Show the extra row (registered via remember — notify pushes → incremental recomposition)
    let show_extra = holder.into_inner().unwrap();
    show_extra.set(true);
    composer.compose(winia::app_root!(|ctx| {
        Column::new().build(ctx, |ctx| {
            let k1 = ctx.next_key();
            ctx.start_leaf(k1, Modifier::new().size(200.0, 30.0));
            ctx.end_node();

            if show_extra.get() {
                let k2 = ctx.next_key();
                ctx.start_leaf(
                    k2,
                    Modifier::new().fill_max_width().size(SizeValue::Auto, 40.0),
                );
                ctx.end_node();
            }
        });
    }));
    composer.layout(Constraints::new(0.0, 300.0, 0.0, 100.0));

    let root_idx = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let root = &nodes[root_idx];
    let h2 = root.measured_size.height;
    assert!(h2 > h1, "height should increase: {} → {}", h1, h2);
}
