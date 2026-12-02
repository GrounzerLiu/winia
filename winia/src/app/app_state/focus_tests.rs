//! Regression tests for the focus review: capture lifetime, capture ownership, the honest
//! `focus_move` result, and the restorer respecting a capture.

use super::*;
use crate::focus::FocusCommand;
use crate::modifier::Modifier;
use crate::theme::ThemeColors;

fn empty_window() -> PerWindow {
    PerWindow::new(Box::new(|_| {}), 200.0, 100.0, ThemeColors::default_light())
}

/// A capture whose requester no longer resolves is what a popup leaves behind when it closes without
/// `free_focus`. Keeping it would refuse every later move, so the frame releases it.
#[test]
fn a_capture_whose_node_is_gone_is_released() {
    let mut pw = empty_window();
    pw.captured_focus = Some(4242);
    pw.release_stale_capture();
    assert_eq!(
        pw.captured_focus, None,
        "a capture pointing at nothing must not outlive the node"
    );
}

/// Only the holder may release its own capture: a stray `free_focus` from another node must not hand
/// focus back to the page behind a popup.
#[test]
fn free_releases_only_its_own_capture() {
    let mut pw = empty_window();
    pw.captured_focus = Some(7);
    pw.apply_capture_command(FocusCommand::Free(9));
    assert_eq!(
        pw.captured_focus,
        Some(7),
        "another requester must not release it"
    );
    pw.apply_capture_command(FocusCommand::Free(7));
    assert_eq!(pw.captured_focus, None);
}

/// Capturing with a requester no node carries used to freeze the window permanently.
#[test]
fn capture_of_an_unknown_requester_is_ignored() {
    let mut pw = empty_window();
    pw.apply_capture_command(FocusCommand::Capture(5));
    assert_eq!(pw.captured_focus, None);
}

/// `focus_move` must not claim a move when nothing can take focus; callers reveal and report on it.
#[test]
fn a_move_with_nothing_focusable_reports_false() {
    use crate::focus::FocusDirection;
    let mut pw = empty_window();
    pw.composer.compose(|ctx| {
        crate::layout::Column::new().build(ctx, |ctx| {
            crate::components::Text::new("not focusable").build(ctx);
        });
    });
    assert!(
        !pw.focus_move(FocusDirection::Next),
        "nothing can take focus, so nothing moved"
    );
    assert!(!pw.focus_move(FocusDirection::Previous));
}

/// A capture freezes the restorer too: restoring would be the steal the capture exists to prevent.
#[test]
fn the_restorer_does_not_move_focus_while_captured() {
    use winia_macros::composable;

    #[composable]
    fn tree(ctx: &mut ComposeCtx) {
        crate::layout::Column::new()
            .modifier(Modifier::new().focus_restorer())
            .build(ctx, |ctx| {
                crate::layout::Row::new()
                    .modifier(Modifier::new().focusable())
                    .build(ctx, |_| {});
            });
    }

    let mut pw = empty_window();
    pw.composer.compose(|ctx| tree(ctx));
    let root = pw.composer.layout_root_idx().expect("the tree composed");
    let focused = {
        let nodes = pw.composer.arena_nodes();
        crate::layout::node::collect_focusable_ids(nodes, root, &mut Vec::new());
        let mut ids = Vec::new();
        crate::layout::node::collect_focusable_ids(nodes, root, &mut ids);
        ids.first().copied()
    };
    let focused = focused.expect("one focusable node");
    {
        let nodes = pw.composer.arena_nodes_mut();
        assert!(crate::layout::node::focus_node_by_id(nodes, root, focused));
    }
    pw.focused_id = Some(focused);
    pw.sync_focus_restorers();
    assert!(
        !pw.focus_restore.is_empty(),
        "the restorer remembered the child"
    );

    {
        let nodes = pw.composer.arena_nodes_mut();
        crate::layout::node::clear_focus(nodes, root);
    }
    pw.focused_id = None;
    pw.captured_focus = Some(focused);
    pw.sync_focus_restorers();
    assert!(
        pw.focused_id.is_none(),
        "a capture must keep the restorer from restoring"
    );
}

/// A frame that restores nothing must not clear the focus that is already there: the pass seeds its
/// working copy from the current ids, and starting from `None` made the arrow keys stop moving (they
/// read `focused_id` as the node to move away from).
#[test]
fn a_restorer_pass_that_restores_nothing_keeps_the_focus() {
    use winia_macros::composable;

    #[composable]
    fn tree(ctx: &mut ComposeCtx) {
        crate::layout::Column::new()
            .modifier(Modifier::new().focus_restorer())
            .build(ctx, |ctx| {
                crate::layout::Row::new()
                    .modifier(Modifier::new().focusable())
                    .build(ctx, |_| {});
            });
    }

    let mut pw = empty_window();
    pw.composer.compose(|ctx| tree(ctx));
    let root = pw.composer.layout_root_idx().expect("the tree composed");
    let focused = {
        let mut ids = Vec::new();
        crate::layout::node::collect_focusable_ids(pw.composer.arena_nodes(), root, &mut ids);
        ids.first().copied().expect("one focusable node")
    };
    {
        let nodes = pw.composer.arena_nodes_mut();
        assert!(crate::layout::node::focus_node_by_id(nodes, root, focused));
    }
    pw.focused_id = Some(focused);
    pw.sync_focus_restorers();
    assert_eq!(
        pw.focused_id,
        Some(focused),
        "nothing was restored, so the existing focus must survive the pass"
    );
}

/// Escape clears focus, and a restorer whose subtree stayed put must not bring it back on the next
/// frame — that would make the key look broken.
#[test]
fn escape_clears_focus_and_the_restorer_leaves_it_alone() {
    use winia_macros::composable;

    #[composable]
    fn tree(ctx: &mut ComposeCtx) {
        crate::layout::Column::new()
            .modifier(Modifier::new().focus_restorer())
            .build(ctx, |ctx| {
                crate::layout::Row::new()
                    .modifier(Modifier::new().focusable())
                    .build(ctx, |_| {});
            });
    }

    let mut pw = empty_window();
    pw.composer.compose(|ctx| tree(ctx));
    let root = pw.composer.layout_root_idx().expect("the tree composed");
    let focused = {
        let mut ids = Vec::new();
        crate::layout::node::collect_focusable_ids(pw.composer.arena_nodes(), root, &mut ids);
        ids.first().copied().expect("one focusable node")
    };
    {
        let nodes = pw.composer.arena_nodes_mut();
        assert!(crate::layout::node::focus_node_by_id(nodes, root, focused));
    }
    pw.focused_id = Some(focused);
    pw.focused_slot_key = Some(focused);
    pw.sync_focus_restorers();
    assert!(!pw.focus_restore.is_empty(), "the child was remembered");

    // Escape: the arena loses focus, the slot too.
    {
        let nodes = pw.composer.arena_nodes_mut();
        crate::layout::node::clear_focus(nodes, root);
    }
    pw.focused_id = None;
    pw.focused_slot_key = None;
    pw.sync_focus_restorers();
    pw.sync_focus_restorers();
    assert!(
        pw.focused_id.is_none(),
        "a restorer that never left must not restore a focus the user cleared"
    );
}

/// The other half: when the restorer subtree comes back (it was absent last frame), the remembered
/// child gets the focus again.
#[test]
fn a_returning_restorer_restores_its_child() {
    use winia_macros::composable;

    #[composable]
    fn tree(ctx: &mut ComposeCtx) {
        crate::layout::Column::new()
            .modifier(Modifier::new().focus_restorer())
            .build(ctx, |ctx| {
                crate::layout::Row::new()
                    .modifier(Modifier::new().focusable())
                    .build(ctx, |_| {});
            });
    }

    let mut pw = empty_window();
    pw.composer.compose(|ctx| tree(ctx));
    let root = pw.composer.layout_root_idx().expect("the tree composed");
    let focused = {
        let mut ids = Vec::new();
        crate::layout::node::collect_focusable_ids(pw.composer.arena_nodes(), root, &mut ids);
        ids.first().copied().expect("one focusable node")
    };
    {
        let nodes = pw.composer.arena_nodes_mut();
        assert!(crate::layout::node::focus_node_by_id(nodes, root, focused));
    }
    pw.focused_id = Some(focused);
    pw.focused_slot_key = Some(focused);
    pw.sync_focus_restorers();

    {
        let nodes = pw.composer.arena_nodes_mut();
        crate::layout::node::clear_focus(nodes, root);
    }
    pw.focused_id = None;
    pw.focused_slot_key = None;
    // The frame in which the subtree was gone: nothing was present to record.
    pw.focus_restore_present.clear();
    pw.sync_focus_restorers();
    assert_eq!(
        pw.focused_id,
        Some(focused),
        "a subtree that returns restores the child it remembered"
    );
}
