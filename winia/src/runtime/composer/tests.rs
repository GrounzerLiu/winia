use super::slot_table::Slot;
use super::*;

mod core_tests {
    use super::*;

    #[test]
    fn position_callback_bring_into_view_runs_in_the_same_layout_pass() {
        use crate::layout::BringIntoViewRequester;
        use std::sync::atomic::{AtomicBool, Ordering};

        let mut composer = Composer::new();
        let requester = BringIntoViewRequester::new();
        let callback_requester = requester.clone();
        let scroll = crate::modifier::ScrollState::new();
        let callback_scroll = scroll.clone();
        let requested = std::sync::Arc::new(AtomicBool::new(false));
        let callback_requested = requested.clone();
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new()
                    .size(100.0, 100.0)
                    .vertical_scroll(callback_scroll),
                crate::layout::BoxLayout::new(),
            );
            let child = ctx.next_key();
            ctx.start_leaf(
                child,
                Modifier::new()
                    .size(100.0, 300.0)
                    .bring_into_view_requester(&callback_requester)
                    .on_placed(move |_| {
                        if !callback_requested.swap(true, Ordering::Relaxed) {
                            callback_requester.bring_into_view();
                        }
                    }),
            );
            ctx.end_node();
            ctx.end_node();
        });

        composer.layout(crate::layout::Constraints::new(0.0, 500.0, 0.0, 500.0));

        assert!(requested.load(Ordering::Relaxed));
        assert!(
            !requester.has_pending_requests(),
            "a request submitted by a position callback must be served in the same pass"
        );
        assert_eq!(
            crate::animation::animation_target::<f32>(scroll.offset.state_id()),
            Some(200.0),
            "the callback request must also reveal the child"
        );
    }


    /// A layout pass that neither composed nor dirtied anything keeps the reuse index it published.
    ///
    /// The index is a pure function of the tree shape and of the dirty set, and every pass used to
    /// rebuild it — 77 µs at 4001 slots on an incremental frame, 49 µs of that key insertion. The
    /// debug cross-check inside `layout` rebuilds into a scratch map and compares, so a skip that
    /// would have changed the map fails here instead of surfacing later as a wrong reuse.
    #[test]
    fn a_layout_without_a_compose_keeps_the_reuse_index() {
        fn snapshot(composer: &Composer) -> Vec<(u64, usize)> {
            let mut entries: Vec<(u64, usize)> = composer
                .prev_node_by_key
                .iter()
                .map(|(key, handle)| (*key, handle.resolve(&composer.arena.nodes).unwrap_or(usize::MAX)))
                .collect();
            entries.sort_unstable();
            entries
        }

        let mut composer = Composer::new();
        composer.compose(|ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new().size(200.0, 200.0),
                crate::layout::BoxLayout::new(),
            );
            for _ in 0..3 {
                let leaf = ctx.next_key();
                ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                ctx.end_node();
            }
            ctx.end_node();
        });
        let constraints = crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0);
        composer.layout(constraints);

        let before = snapshot(&composer);
        assert_eq!(before.len(), 4, "one root and three leaves are indexed");

        // A frame that only changed a label: one node became dirty, the shape did not move.
        let dirty_key = composer.arena.nodes[1].slot_key;
        composer.arena.mark_dirty_at(1);
        composer.layout_dirty_keys.insert(dirty_key);

        let skips = super::engine::INDEX_SKIPS.with(|count| count.get());
        let bubbles = super::engine::INDEX_BUBBLES.with(|count| count.get());
        composer.layout(constraints);
        assert_eq!(
            super::engine::INDEX_SKIPS.with(|count| count.get()),
            skips + 1,
            "an unchanged shape must keep the reuse index instead of rebuilding it"
        );
        assert_eq!(
            super::engine::INDEX_BUBBLES.with(|count| count.get()),
            bubbles + 1,
            "a newly dirty node still has to bubble to its parent"
        );
        assert_eq!(
            snapshot(&composer),
            before,
            "the kept index must still describe the tree"
        );
    }

    #[test]
    fn position_callbacks_add_the_overlay_origin() {
        // An overlay composer is painted under its layer origin; a callback inside it must still
        // report window coordinates, or an anchored menu measures itself against the wrong point.
        // The origin is part of the change gate: when a layer moves, the callback fires again with
        // the new window-space box even though the layer-local box did not change.
        let mut composer = Composer::new();
        let seen: std::sync::Arc<std::sync::Mutex<Vec<(f32, f32)>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let write = seen.clone();
        composer.compose(move |ctx| {
            let key = ctx.next_key();
            let modifier =
                Modifier::new()
                    .size(50.0, 20.0)
                    .on_globally_positioned(move |position| {
                        write.lock().unwrap().push((position.x, position.y));
                    });
            ctx.start_leaf(key, modifier);
            ctx.end_node();
        });
        let constraints = crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0);
        composer.screen_origin = (0.0, 0.0);
        composer.layout(constraints);
        composer.screen_origin = (40.0, 25.0);
        composer.layout(constraints);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![(0.0, 0.0), (40.0, 25.0)],
            "the origin change must re-fire with window coordinates"
        );
    }

    /// A group with NO declared parameters and NOTHING read inside its body Skips on the next frame.
    ///
    /// That combination is what froze the SearchBar's results list: the panel body received an
    /// already-built list (the query was read in the PARENT scope), so the body itself had no dependency
    /// that could re-run it, and no declared parameter either. Either one is enough — the container's shape
    /// needs no declaration precisely because it reads `progress` inside the body.
    ///
    /// This pins the "declares nothing and reads nothing" half; the SearchBar case states its fix in code.
    #[test]
    fn group_without_declared_params_reenters_or_skips() {
        let mut composer = Composer::new();
        let runs = std::cell::Cell::new(0);

        let mut frame = |composer: &mut Composer| {
            composer.compose(|ctx| {
                let key = ctx.next_key();
                let r = &runs;
                match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        r.set(r.get() + 1);
                        let inner = ctx.next_key();
                        ctx.start_leaf(inner, Modifier::new());
                        ctx.end_node();
                    }
                }
                ctx.end_restartable_group();
            });
            composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        };

        frame(&mut composer);
        let first = runs.get();
        frame(&mut composer);
        let second = runs.get();
        eprintln!(
            "[probe] group without declared params: runs after frame1={first}, after frame2={second}"
        );
        assert_eq!(first, 1, "frame 1 must Enter (no cache yet)");
        // Record the observed behaviour rather than assert a preference: this is what tells the SearchBar
        // whether it has to declare its inputs.
        assert_eq!(
            second, 1,
            "measured: the group SKIPPED on frame 2 with no declared parameters (runs stayed {second})"
        );
    }

    /// How far an invalidation spreads, pinned. Compose invalidates exactly the scopes that read the
    /// state, and a child re-runs only when its own parameters changed. winia cannot compare a captured
    /// value as a parameter (a `#[composable]` body reads a state and feeds the child through a closure,
    /// not through a declared parameter), so a read landing on a SCOPE re-enters that scope's DIRECT
    /// children — and stops there. It used to re-enter the whole subtree, which meant every descendant
    /// of a component that reads a per-frame animation value re-ran with it.
    ///
    /// Shape: a page container with a clean sibling and a nested component (its own scope reads
    /// `counter`) holding a middle group and, inside that, a grandchild group.
    #[test]
    fn a_scope_dependency_re_enters_one_level_and_no_deeper() {
        let mut composer = Composer::new();
        let counter = State::new(0i32);
        let sibling_runs = std::cell::Cell::new(0);
        let middle_runs = std::cell::Cell::new(0);
        let grandchild_runs = std::cell::Cell::new(0);
        let leaf_group = |ctx: &mut ComposeCtx, runs: &std::cell::Cell<u32>| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    runs.set(runs.get() + 1);
                    let leaf = ctx.next_key();
                    ctx.start_leaf(leaf, Modifier::new());
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        };
        let build = |ctx: &mut ComposeCtx| {
            let page_key = ctx.next_key();
            match ctx.start_restartable_group(page_key, Modifier::new(), BoxLayout::new()) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    // (a) A clean sibling of the component: not on the invalidated path at all.
                    leaf_group(ctx, &sibling_runs);
                    // (b) The component, whose own scope reads the state.
                    let _inner = ctx.start_scope();
                    let _ = counter.get();
                    // (c) A direct child of the reading scope: re-entered, because a captured value
                    // cannot be compared here (this is the documented deviation).
                    let middle_key = ctx.next_key();
                    match ctx.start_restartable_group(middle_key, Modifier::new(), BoxLayout::new())
                    {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            middle_runs.set(middle_runs.get() + 1);
                            // (d) Its child: nothing invalidated it, so it must skip.
                            leaf_group(ctx, &grandchild_runs);
                        }
                    }
                    ctx.end_restartable_group();
                    ctx.end_scope();
                }
            }
            ctx.end_restartable_group();
        };
        let layout = |composer: &mut Composer| {
            composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        };
        composer.compose(build);
        layout(&mut composer);
        assert_eq!(
            (sibling_runs.get(), middle_runs.get(), grandchild_runs.get()),
            (1, 1, 1)
        );
        composer.recompose(build);
        layout(&mut composer);
        assert_eq!(
            (sibling_runs.get(), middle_runs.get(), grandchild_runs.get()),
            (1, 1, 1),
            "an idle frame re-runs nothing"
        );
        counter.set(1);
        assert!(
            composer.recompose(build),
            "the write must request a recomposition"
        );
        layout(&mut composer);
        assert_eq!(
            sibling_runs.get(),
            1,
            "a sibling of the component is untouched"
        );
        assert_eq!(
            middle_runs.get(),
            2,
            "a direct child of the reading scope re-enters — a captured value cannot be compared here"
        );
        assert_eq!(
            grandchild_runs.get(),
            1,
            "and the invalidation STOPS there: 2 here would mean the reader's whole subtree was marked \
             dirty (the old conservative rule)"
        );
    }

    #[test]
    fn test_composer_new() {
        let mut composer = Composer::new();
        let key = composer.next_group_key();
        let key2 = composer.next_group_key();
        // key = fnv(base, index) (mix_key mixes across all 64 bits) — adjacent indices with the same base get different keys
        assert_ne!(key, key2);
        // Index mixing should change the low 32 bits (fnv diffusion); the high 32 bits are not required to match (old concatenation semantics)
        assert_ne!(
            key as u32, key2 as u32,
            "序号应扩散到低 32 位（mix_key 全 64 位混合）"
        );
        // mix_key itself: different indices → different keys (no collisions or entropy loss across bases either)
        assert_ne!(
            mix_key(0x1234, 0),
            mix_key(0x1234, 1),
            "同 base 不同序号 key 不同"
        );
        assert_ne!(
            mix_key(0x1234, 0),
            mix_key(0x1235, 0),
            "不同 base 同序号 key 不同"
        );
    }

    /// Phase 4.1: ScaleFactorChanged → request_recomposition → build reruns and reads
    /// the new density (TextUnit::Px composition-time conversion refreshes with DPI changes instead of keeping the old value).
    #[test]
    fn test_request_recomposition_reruns_build_with_new_density() {
        let mut composer = Composer::new();
        // build reads density (simulating the Text font_size Px composition-time conversion) and stores it in the external State
        let seen = State::new(0.0f32);
        let build = |ctx: &mut ComposeCtx| {
            let d = crate::runtime::density::current_density();
            seen.set(d.density);
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new());
            ctx.end_node();
        };
        // Frame 1: density 2.0
        crate::runtime::density::with_density(crate::unit::Density::from_density(2.0), || {
            composer.compose(build);
        });
        assert_eq!(seen.get(), 2.0, "首帧 density 2.0");
        // Simulate ScaleFactorChanged: request_recomposition + density changes to 1.0
        composer.request_recomposition(0);
        crate::runtime::density::with_density(crate::unit::Density::from_density(1.0), || {
            assert!(
                composer.recompose(build),
                "request_recomposition 应驱动重组"
            );
        });
        assert_eq!(seen.get(), 1.0, "重组后 build 读到新 density 1.0");
        // Without a request, recompose should be skipped (needs_recomposition already consumed)
        crate::runtime::density::with_density(crate::unit::Density::from_density(1.0), || {
            assert!(!composer.recompose(build), "无变化时 recompose 应跳过");
        });
    }

    #[test]
    fn test_window_lifecycle_isolation_per_composer() {
        let composer_a = Composer::new();
        let composer_b = Composer::new();

        composer_a.lifecycle.set_pending_remove(7);
        assert_eq!(composer_a.pending_window_close_ids(), vec![7]);
        assert!(
            composer_b.pending_window_close_ids().is_empty(),
            "window close request must stay scoped to the owning Composer"
        );

        // Two declarations in one composer: rebuilding 9 must not hide 7's removal, and both
        // pending ids are visible to the caller (a single-id API dropped one of them).
        composer_b.lifecycle.set_pending_remove(7);
        composer_b.lifecycle.set_pending_remove(9);
        composer_b.lifecycle.set_pending_remove(11);
        composer_b.lifecycle.mark_rebuilt(9);
        assert_eq!(composer_b.pending_window_close_ids(), vec![7, 11]);
        assert_eq!(composer_b.active_window_ids().len(), 1);
        assert_eq!(composer_a.pending_window_close_ids(), vec![7]);

        composer_a.reset_pending_window_remove();
        assert!(composer_a.pending_window_close_ids().is_empty());
    }

    #[test]
    fn test_remember_persistence() {
        let mut composer = Composer::new();

        // First composition
        composer.compose(|ctx| {
            let state: State<i32> = ctx.remember(|| 42);
            assert_eq!(state.get(), 42);
            state.set(100);
        });

        // Recomposition: the same remember should return the same State, with the value kept at 100
        composer.recompose(|ctx| {
            let state: State<i32> = ctx.remember(|| 42);
            assert_eq!(state.get(), 100);
        });
    }

    #[test]
    fn test_remember_multiple() {
        let mut composer = Composer::new();

        composer.compose(|ctx| {
            let a: State<i32> = ctx.remember(|| 1);
            let b: State<String> = ctx.remember(|| "hello".to_string());
            a.set(10);
            b.set("world".to_string());
        });

        composer.recompose(|ctx| {
            let a: State<i32> = ctx.remember(|| 99);
            let b: State<String> = ctx.remember(|| "none".to_string());
            assert_eq!(a.get(), 10);
            assert_eq!(b.get(), "world");
        });
    }

    #[test]
    fn test_conditional_remember() {
        let mut composer = Composer::new();
        let show_extra = State::new(false);

        composer.compose(|ctx| {
            let always: State<i32> = ctx.remember(|| 1);
            if show_extra.get() {
                let extra: State<i32> = ctx.remember(|| 2);
                assert_eq!(extra.get(), 2);
            }
            assert_eq!(always.get(), 1);
        });
    }

    use crate::layout::BoxLayout;

    /// Popup anchor: the slot key of the last sibling in the current scope (None if there are no siblings)
    #[test]
    fn test_prev_sibling_slot_key() {
        let mut composer = Composer::new();
        let mut root_key = 0u64;
        let mut leaf1_key = 0u64;
        let mut leaf2_key = 0u64;
        let mut observed: Vec<Option<u64>> = Vec::new();
        composer.compose(|ctx| {
            root_key = ctx.next_key();
            ctx.start_container(root_key, Modifier::new(), BoxLayout::new());
            leaf1_key = ctx.next_key();
            ctx.start_leaf(leaf1_key, Modifier::new());
            ctx.end_node();
            observed.push(ctx.prev_sibling_slot_key());
            leaf2_key = ctx.next_key();
            ctx.start_leaf(leaf2_key, Modifier::new());
            ctx.end_node();
            observed.push(ctx.prev_sibling_slot_key());
            ctx.end_node();
            observed.push(ctx.prev_sibling_slot_key());
        });
        assert_eq!(
            observed,
            vec![Some(leaf1_key), Some(leaf2_key), Some(root_key)]
        );

        // Recomposition frame: the previous frame had three siblings A/B/C; this frame only recomposes A, then queries —
        // it must return A (not the stale C) — reproduces the bug where the Popup anchor is misplaced onto the Dialog button
        composer.compose(|ctx| {
            for _ in 0..3 {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new());
                ctx.end_node();
            }
        });
        let mut recomposed: Option<u64> = None;
        let mut a_key = 0u64;
        composer.compose(|ctx| {
            a_key = ctx.next_key();
            ctx.start_leaf(a_key, Modifier::new());
            ctx.end_node();
            recomposed = ctx.prev_sibling_slot_key();
        });
        assert_eq!(
            recomposed,
            Some(a_key),
            "重组帧应锚到本帧刚组合的兄弟 A，而非残留的旧兄弟"
        );
    }

    /// Tests the skip → replay path of a restartable group:
    /// a state change only affects one leaf slot; sibling slots should be clean-skipped and replayed correctly.
    #[test]
    fn test_restartable_skip_replay_tree_integrity() {
        let mut composer = Composer::new();

        // Frame 1: build the initial tree
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    // Child 1: state-dependent leaf
                    let text_key = ctx.next_key();
                    {
                        let _count: State<i32> = ctx.remember(|| 0);
                        ctx.start_leaf(text_key, Modifier::new());
                    }
                    ctx.end_node();

                    // Child 2: clean restartable group
                    let btn_key = ctx.next_key();
                    match ctx.start_restartable_group(
                        btn_key,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let content_key = ctx.next_key();
                            ctx.start_leaf(content_key, Modifier::new());
                            ctx.end_node();
                        }
                    }
                    ctx.end_restartable_group();
                }
            }
            ctx.end_restartable_group();
        });

        // Assert the Frame 1 tree structure
        let root = composer.layout_root_idx().expect("root should exist");
        assert_eq!(
            composer.arena_nodes()[root].children.len(),
            2,
            "root should have 2 children"
        );
        assert_eq!(
            composer.arena_nodes()[composer.arena_nodes()[root].children[0]]
                .children
                .len(),
            0,
            "text should be leaf"
        );
        assert_eq!(
            composer.arena_nodes()[composer.arena_nodes()[root].children[1]]
                .children
                .len(),
            1,
            "button should have 1 child (content)"
        );

        // Frame 2: recompose (the button should be skipped/replayed)
        composer.recompose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let text_key = ctx.next_key();
                    {
                        let _count: State<i32> = ctx.remember(|| 999);
                        ctx.start_leaf(text_key, Modifier::new());
                    }
                    ctx.end_node();

                    let btn_key = ctx.next_key();
                    match ctx.start_restartable_group(
                        btn_key,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let content_key = ctx.next_key();
                            ctx.start_leaf(content_key, Modifier::new());
                            ctx.end_node();
                        }
                    }
                    ctx.end_restartable_group();
                }
            }
            ctx.end_restartable_group();
        });

        // Assert the Frame 2 tree structure is still correct
        let root = composer.layout_root_idx().expect("root should exist");
        assert_eq!(
            composer.arena_nodes()[root].children.len(),
            2,
            "after recompose: root should have 2 children, got {}",
            composer.arena_nodes()[root].children.len()
        );
        assert_eq!(
            composer.arena_nodes()[composer.arena_nodes()[root].children[0]]
                .children
                .len(),
            0,
            "after recompose: text should still be leaf"
        );
        assert_eq!(
            composer.arena_nodes()[composer.arena_nodes()[root].children[1]]
                .children
                .len(),
            1,
            "after recompose: button should still have 1 child"
        );
    }

    /// A three-level nested restartable group: Column → Column → Text, verifying deep replay correctness
    #[test]
    fn test_deep_nested_skip_replay() {
        let mut composer = Composer::new();

        // Frame 1: compose 3-level tree
        composer.compose(|ctx| {
            let key1 = ctx.next_key();
            match ctx.start_restartable_group(
                key1,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    // Level 2: nested restartable group
                    let key2 = ctx.next_key();
                    match ctx.start_restartable_group(
                        key2,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            // Level 3: state-dependent leaf
                            let leaf_key = ctx.next_key();
                            {
                                let _count: State<i32> = ctx.remember(|| 0);
                                ctx.start_leaf(leaf_key, Modifier::new());
                            }
                            ctx.end_node();

                            // Sibling: clean leaf
                            let leaf2_key = ctx.next_key();
                            ctx.start_leaf(leaf2_key, Modifier::new());
                            ctx.end_node();
                        }
                    }
                    ctx.end_restartable_group();
                }
            }
            ctx.end_restartable_group();
        });

        // Verify Frame 1: root → [level2 → [leaf1, leaf2]]
        let root = composer.layout_root_idx().unwrap();
        assert_eq!(
            composer.arena_nodes()[root].children.len(),
            1,
            "Frame1: root has 1 child"
        );
        assert_eq!(
            composer.arena_nodes()[composer.arena_nodes()[root].children[0]]
                .children
                .len(),
            2,
            "Frame1: level2 has 2 children"
        );

        // Frame 2: recompose (level2 and leaf2 should be clean → skip/replay)
        composer.recompose(|ctx| {
            let key1 = ctx.next_key();
            match ctx.start_restartable_group(
                key1,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let key2 = ctx.next_key();
                    match ctx.start_restartable_group(
                        key2,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let leaf_key = ctx.next_key();
                            {
                                let _count: State<i32> = ctx.remember(|| 999);
                                ctx.start_leaf(leaf_key, Modifier::new());
                            }
                            ctx.end_node();

                            let leaf2_key = ctx.next_key();
                            ctx.start_leaf(leaf2_key, Modifier::new());
                            ctx.end_node();
                        }
                    }
                    ctx.end_restartable_group();
                }
            }
            ctx.end_restartable_group();
        });

        // Verify Frame 2: structure should be identical
        let root = composer.layout_root_idx().unwrap();
        assert_eq!(
            composer.arena_nodes()[root].children.len(),
            1,
            "Frame2: root has 1 child"
        );
        assert_eq!(
            composer.arena_nodes()[composer.arena_nodes()[root].children[0]]
                .children
                .len(),
            2,
            "Frame2: level2 has 2 children (leaf1 + leaf2)"
        );
    }

    /// Verifies that slot counting works correctly during compose (a prerequisite for incremental recomposition)
    #[test]
    fn test_compose_counts_clean_and_dirty() {
        let mut composer = Composer::new();
        let count: State<i32> = State::new(0);

        // Frame 1: initial compose
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = count.get();
                    {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new());
                    }
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        assert_eq!(
            composer.compose_dirty_count, 2,
            "initial: root + leaf both new"
        );
        assert_eq!(composer.compose_clean_count, 0, "initial: no clean slots");

        // Frame 2: recompose
        composer.recompose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = count.get();
                    {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new());
                    }
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        // Frame 2, with NO layout in between: the root's slot is Clean, its params are unchanged, and
        // the arena still holds a node for its key — so the content does not run, and the leaf's slot
        // is never started. The counts say exactly that: one slot visited, and it was clean.
        //
        // This is a deliberate behaviour change that came with reading the reuse index instead of the
        // frame cache in the Skip decision. The cache is filled by LAYOUT, so a compose with no layout
        // before it (this test's shape, and a fresh composer's second frame) always Entered; the index
        // is repaired at the start of every compose from the tree, so the container can Skip here.
        // Nothing about the resulting tree changes: the skip path re-attaches the node's children from
        // the index, which is what the count below checks.
        assert_eq!(
            composer.compose_clean_count, 1,
            "frame 2 visits the root slot only"
        );
        assert_eq!(
            composer.compose_dirty_count, 0,
            "…and it is clean, so the content is skipped"
        );
        let root = composer
            .layout_root_idx()
            .expect("the tree survives the skip");
        assert_eq!(
            composer.arena_nodes()[root].children.len(),
            1,
            "the skipped container's child was re-attached from the index"
        );
    }
}

/// A policy that reads a state AFTER measuring its children — the "parent post-child read" whose slot
/// attribution the doc's open item is about.
#[derive(Debug)]
#[allow(dead_code)] // the tests below are its only users
struct PostChildReadPolicy {
    handle: State<f32>,
}

impl crate::layout::node::MeasurePolicy for PostChildReadPolicy {
    fn measure(
        &self,
        nodes: &mut Vec<crate::layout::node::LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        constraints: crate::layout::constraints::Constraints,
    ) -> (crate::unit::Size, Vec<crate::layout::node::Placement>) {
        let mut h = 0.0f32;
        for &c in children {
            let (s, _) = crate::layout::node::measure_node(nodes, policies, c, constraints);
            h += s.height;
        }
        // The read that must be attributed to THIS node, not to the last child measured.
        let extra = self.handle.get();
        (crate::unit::Size::new(extra, h), Vec::new())
    }

    fn place(
        &self,
        _nodes: &mut Vec<crate::layout::node::LayoutNode>,
        _children: &[usize],
        _placements: &[crate::layout::node::Placement],
    ) {
    }
}

/// A parent's State::get AFTER its children measured must register on the PARENT.
///
/// `measure_node_inner` arms `ACTIVE_SLOT_KEY` with a node's slot at its top, and each child's measure
/// re-arms it with the child's slot. Nothing re-arms the PARENT's slot after the children are done, so
/// a read in the parent's post-child work (a policy's own bookkeeping, a dynamic size resolved after
/// laying children out) is recorded against the LAST CHILD's slot. The consequence is not a crash: the
/// dependency lives on a slot the parent does not own, so it is dropped the moment that child goes away
/// (a lazy list recycling it, an `if` branch closing), and the parent's layout silently stops tracking
/// the state — the failure mode this file's other layout-dependency tests exist for.
#[test]
fn test_layout_dep_of_a_parent_post_child_read_lands_on_the_parent() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let width = State::new(30.0f32);

    let handle = width.clone();
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        ctx.start_container(root_key, Modifier::new(), PostChildReadPolicy { handle });
        for _ in 0..2 {
            let leaf_key = ctx.next_key();
            ctx.start_leaf(leaf_key, Modifier::new().size(10.0, 10.0));
            ctx.end_node();
        }
        ctx.end_node();
    });
    composer.layout(constraints);

    let root = composer.layout_root_idx().unwrap();
    let parent_key = composer.arena_nodes()[root].slot_key;
    let last_child = *composer.arena_nodes()[root].children.last().unwrap();
    let last_child_key = composer.arena_nodes()[last_child].slot_key;
    let width_id = width.signal_id();
    let registered = composer
        .layout_deps
        .get(&width_id)
        .expect("the post-child read must register SOMETHING");

    assert!(
        registered.contains(&parent_key),
        "the parent's post-child read must be attributed to the parent (slot {parent_key:#x}); \
         registered instead on {registered:?} (the last child is {last_child_key:#x})"
    );
    assert!(
        !registered.contains(&last_child_key),
        "…and NOT to the last child it happened to measure (slot {last_child_key:#x})"
    );

    // The consequence, which is what the misattribution actually costs: the dependency must survive
    // the child it was wrongly attributed to. Here the children are removed entirely (the composer
    // re-composes the parent with none), and the state must still re-measure the parent.
    let handle = width.clone();
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        ctx.start_container(root_key, Modifier::new(), PostChildReadPolicy { handle });
        ctx.end_node();
    });
    composer.layout(constraints);
    assert!(
        composer
            .layout_deps
            .get(&width_id)
            .is_some_and(|keys| keys.contains(&parent_key)),
        "the parent's dependency must survive its children going away — a dependency parked on a \
         child's slot is dropped with the child"
    );
}

/// The parameter buffer recycles its boxes instead of allocating one per declaration per frame.
///
/// A behavioural test cannot see this — reusing a box and allocating a fresh one produce identical
/// state, which is why the round that introduced the recycling needed a counter to prove it did
/// anything (`param_alloc`). The shape asserted here is what the win looks like: the FIRST frame
/// allocates one box per declaring group (that is the storage), and every frame after it allocates a
/// handful — the buffer from the previous frame's last group — because the rest circulate down the rows.
#[test]
fn test_parameter_boxes_are_recycled_across_frames() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let rows = 40usize;

    let mut frame = |composer: &mut Composer, tick: i64| {
        composer.compose(move |ctx| {
            let root_key = ctx.next_key();
            ctx.start_container(root_key, Modifier::new(), crate::layout::BoxLayout::new());
            for row in 0..rows {
                let key = ctx.next_key();
                // One declared parameter per row, the shape a list has.
                let _ = ctx.changed(&(tick + row as i64));
                match ctx.start_restartable_group(
                    key,
                    Modifier::new(),
                    crate::layout::BoxLayout::new(),
                ) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        let leaf = ctx.next_key();
                        ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                        ctx.end_node();
                    }
                }
                ctx.end_restartable_group();
            }
            ctx.end_node();
        });
        composer.layout(constraints);
    };

    param_alloc::reset();
    frame(&mut composer, 0);
    let first = param_alloc::count();
    assert!(
        first >= rows as u64,
        "the first frame allocates the boxes it stores (one per declaring group): got {first} for {rows} rows"
    );

    param_alloc::reset();
    frame(&mut composer, 1);
    let second = param_alloc::count();
    assert!(
        second <= 2,
        "the second frame must REUSE the boxes the first frame handed back — got {second} allocations for \
         {rows} rows (without recycling this is one per row)"
    );

    param_alloc::reset();
    frame(&mut composer, 2);
    let third = param_alloc::count();
    assert!(
        third <= 2,
        "and it keeps recycling: got {third} allocations on the third frame"
    );
}

/// Phase 4 key-fix verification: after the reuse index (slot_key → node) switched to slot_key,
/// the clean group of an unchanged frame should truly Skip (always Enter on a key miss).
/// Frame 1 composes root+leaf (no scope) → frame 2 has no state change → root should return Skip.
#[test]
fn test_is_skip_after_clean_frame() {
    let mut composer = Composer::new();
    let count: State<i32> = State::new(0);

    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let _ = count.get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });

    // layout once: populate the reuse index (real flow: compose → layout → next frame's compose)
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 100.0, 0.0, 100.0,
    ));

    // Frame 2: no state change → root slot Clean → index hit by slot_key → Skip
    let mut skip_happened = false;
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => skip_happened = true,
            GroupStatus::Enter => {
                let _ = count.get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    assert!(
        skip_happened,
        "无变化帧的 clean group 应 Skip（复用索引按 slot_key 命中）——若 Enter 说明 is_skip 键 miss"
    );
}

#[test]
fn independent_label_restarts_only_its_reader() {
    use crate::runtime::state::State;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut composer = Composer::new();
    let rows: Vec<_> = (0..100).map(|_| State::new(0usize)).collect();
    let roots = std::cell::Cell::new(0);
    let runs = Arc::new(AtomicUsize::new(0));
    let build = |ctx: &mut ComposeCtx| {
        roots.set(roots.get() + 1);
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        for row in &rows {
            let row = row.clone();
            let runs = runs.clone();
            let read = move || {
                runs.fetch_add(1, Ordering::Relaxed);
                row.get().to_string()
            };
            ctx.independent_label(read);
        }
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let ids = composer.prev_node_by_key.clone();
    let children = composer.layout_root().unwrap().children.clone();
    let old_width = composer.arena.nodes[children[17]].measured_size.width;
    assert_eq!(runs.swap(0, Ordering::Relaxed), 100);
    roots.set(0);
    rows[17].set(42);
    rows[17].set(123456);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let leaf = &composer.arena.nodes[children[17]];
    assert_eq!(leaf.last_text.as_ref().unwrap().0, "123456");
    assert!(leaf.measured_size.width > old_width);
    assert_eq!(composer.prev_node_by_key, ids);
    assert_eq!((roots.get(), runs.load(Ordering::Relaxed)), (0, 1));
    assert!(!composer.recompose(build));
}


    /// §3: a draw-layer write is a repaint, not a recomposition or a measurement. `Visual::set`
    /// asks for a paint directly, and `Visual::peek` is the untracked read paint uses, so no
    /// `DepMode::Draw` frame is needed for the caret-style writes the design calls out.
    #[test]
    fn a_visual_write_requests_paint_without_composition_or_layout() {
        use crate::runtime::state::Visual;
        use std::sync::atomic::{AtomicUsize, Ordering};

        fn build(
            visual: Visual<i32>,
            builds: Arc<AtomicUsize>,
        ) -> impl Fn(&mut ComposeCtx) {
            move |ctx: &mut ComposeCtx| {
                builds.fetch_add(1, Ordering::Relaxed);
                let _ = visual.peek();
                let key = ctx.next_key();
                ctx.start_leaf(key, Modifier::new().size(10.0, 10.0));
                ctx.end_node();
            }
        }

        let mut composer = Composer::new();
        let visual = Visual::new(0i32);
        let builds = Arc::new(AtomicUsize::new(0));
        let bounds = Constraints::new(0.0, 100.0, 0.0, 100.0);
        assert!(composer.recompose(build(visual.clone(), builds.clone())));
        composer.layout(bounds);
        assert_eq!(builds.load(Ordering::Relaxed), 1);

        visual.set(1);
        assert!(
            !composer.recompose(build(visual.clone(), builds.clone())),
            "a visual write queues no composition"
        );
        assert_eq!(builds.load(Ordering::Relaxed), 1);
        assert!(
            composer.layout_dirty_keys.is_empty() && composer.place_dirty_keys.is_empty(),
            "a visual write marks no node for measurement"
        );
        composer.layout(bounds);
        assert_eq!(builds.load(Ordering::Relaxed), 1);
    }


    /// §5: owners restart in document order, not in the HashSet order of the dependency map. Both
    /// states are queued with the second label written first, so only the ordering can produce the
    /// stable `a, b` read log.
    #[test]
    fn independent_labels_restart_in_document_order() {
        use crate::runtime::state::State;
        use std::sync::Mutex;

        fn build(
            ctx: &mut ComposeCtx,
            a: &State<u32>,
            b: &State<u32>,
            log: &Arc<Mutex<Vec<&'static str>>>,
            roots: &std::cell::Cell<usize>,
        ) {
            roots.set(roots.get() + 1);
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
            let read_a = a.clone();
            let log_a = log.clone();
            ctx.independent_label(move || {
                log_a.lock().unwrap().push("a");
                read_a.get().to_string()
            });
            let read_b = b.clone();
            let log_b = log.clone();
            ctx.independent_label(move || {
                log_b.lock().unwrap().push("b");
                read_b.get().to_string()
            });
            ctx.end_node();
        }

        let a = State::new(0u32);
        let b = State::new(0u32);
        let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let roots = std::cell::Cell::new(0);
        let mut composer = Composer::new();
        assert!(composer.recompose(|ctx| build(ctx, &a, &b, &log, &roots)));
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 300.0));
        log.lock().unwrap().clear();
        roots.set(0);

        b.set(2);
        a.set(1);
        assert!(composer.recompose(|ctx| build(ctx, &a, &b, &log, &roots)));
        assert_eq!(roots.get(), 0, "the root composition must not run for labels only");
        assert_eq!(*log.lock().unwrap(), vec!["a", "b"]);
        let root = composer.layout_root_idx().unwrap();
        let children = composer.arena.nodes[root].children.clone();
        assert_eq!(children.len(), 2);
        assert_eq!(
            composer.arena.nodes[children[0]].last_text.as_ref().unwrap().0,
            "1"
        );
        assert_eq!(
            composer.arena.nodes[children[1]].last_text.as_ref().unwrap().0,
            "2"
        );
    }

    /// A label whose node is no longer reachable must not be patched: the batch falls back to the
    /// root composition, which rebuilds the tree and the label registry.
    #[test]
    fn an_unreachable_label_target_falls_back_to_the_root() {
        use crate::runtime::state::State;

        let value = State::new(0u32);
        let roots = std::cell::Cell::new(0);
        let mut composer = Composer::new();
        let build = |ctx: &mut ComposeCtx, roots: &std::cell::Cell<usize>| {
            roots.set(roots.get() + 1);
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
            let read = value.clone();
            ctx.independent_label(move || read.get().to_string());
            ctx.end_node();
        };
        assert!(composer.recompose(|ctx| build(ctx, &roots)));
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 300.0));
        // Detach the label node without touching the independent-label registry: a stale binding.
        let root = composer.layout_root_idx().unwrap();
        composer.arena.nodes[root].children.clear();
        roots.set(0);
        value.set(1);
        // A patched orphan would return with the root untouched; the guard sends this batch back,
        // so the root composition must run exactly once.
        composer.recompose(|ctx| build(ctx, &roots));
        assert_eq!(roots.get(), 1, "the fallback runs the root composition once");
    }
    /// §3.2: a reader whose read crossed a write observed a value that is no longer current. The
    /// pass must not publish it; the write queued the state, and the retry reads the new value.
    #[test]
    fn independent_label_read_that_crosses_a_write_retries_before_publishing() {
        use crate::runtime::state::State;
        use std::sync::atomic::{AtomicBool, Ordering};

        let mut composer = Composer::new();
        let row = State::new(0usize);
        let write_during_read = Arc::new(AtomicBool::new(false));
        let build = {
            let row = row.clone();
            let write_during_read = write_during_read.clone();
            move |ctx: &mut ComposeCtx| {
                let root = ctx.next_key();
                ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
                let read_row = row.clone();
                let flag = write_during_read.clone();
                ctx.independent_label(move || {
                    let value = read_row.get();
                    if flag.load(Ordering::Relaxed) {
                        read_row.set(value + 1);
                    }
                    value.to_string()
                });
                ctx.end_node();
            }
        };
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        assert!(composer.recompose(build));
        composer.layout(bounds);
        let child = composer.layout_root().unwrap().children[0];
        assert_eq!(
            composer.arena.nodes[child].last_text.as_ref().unwrap().0,
            "0"
        );

        write_during_read.store(true, Ordering::Relaxed);
        row.set(1);
        assert!(
            !composer.try_restart_independent_labels(),
            "a read that crossed a write must not publish"
        );
        assert_eq!(
            composer.arena.nodes[child].last_text.as_ref().unwrap().0,
            "0",
            "the failed pass leaves the committed text in place"
        );

        write_during_read.store(false, Ordering::Relaxed);
        assert!(
            composer.try_restart_independent_labels(),
            "the queued retry runs and publishes"
        );
        assert_eq!(
            composer.arena.nodes[child].last_text.as_ref().unwrap().0,
            "2",
            "the retry reads the value the crossed read wrote"
        );
    }


#[test]
fn independent_label_failed_compose_never_publishes_staged_reader() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut composer = Composer::new();
    let old = State::new(1usize);
    let replacement = State::new(90usize);
    let use_replacement = std::cell::Cell::new(false);
    let fail = std::cell::Cell::new(false);
    let build = |ctx: &mut ComposeCtx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let selected = if use_replacement.get() {
            replacement.clone()
        } else {
            old.clone()
        };
        ctx.independent_label(move || selected.get().to_string());
        if fail.get() {
            panic!("abort after staging label");
        }
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let leaf = composer.layout_root().unwrap().children[0];
    assert_eq!(
        composer.arena.nodes[leaf].last_text.as_ref().unwrap().0,
        "1"
    );

    use_replacement.set(true);
    fail.set(true);
    assert!(catch_unwind(AssertUnwindSafe(|| composer.compose(build))).is_err());
    use_replacement.set(false);
    fail.set(false);
    // A later layout must not publish the abandoned reader.
    composer.layout(Constraints::new(0.0, 601.0, 0.0, 300.0));
    old.set(2);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(
        composer.arena.nodes[leaf].last_text.as_ref().unwrap().0,
        "2",
        "retry must use the last successfully published reader"
    );
}

#[test]
fn independent_label_failed_batch_does_not_publish_partial_text() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let mut composer = Composer::new();
    let shared = State::new(0usize);
    let fail = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let build = |ctx: &mut ComposeCtx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        for index in 0..2 {
            let state = shared.clone();
            let fail = fail.clone();
            let calls = calls.clone();
            ctx.independent_label(move || {
                let value = state.get();
                if fail.load(Ordering::Relaxed) && calls.fetch_add(1, Ordering::Relaxed) == 1 {
                    panic!("abort second label reader");
                }
                format!("{index}:{value}")
            });
        }
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let children = composer.layout_root().unwrap().children.clone();
    let text = |composer: &Composer| -> Vec<String> {
        children
            .iter()
            .map(|&i| {
                composer.arena.nodes[i]
                    .last_text
                    .as_ref()
                    .unwrap()
                    .0
                    .clone()
            })
            .collect()
    };
    let committed = text(&composer);
    assert_eq!(committed, ["0:0", "1:0"]);

    shared.set(1);
    calls.store(0, Ordering::Relaxed);
    fail.store(true, Ordering::Relaxed);
    assert!(catch_unwind(AssertUnwindSafe(|| composer.recompose(build))).is_err());
    assert_eq!(
        text(&composer),
        committed,
        "a failed batch must not publish partial text"
    );
    fail.store(false, Ordering::Relaxed);
    assert!(
        composer.recompose(build),
        "the failed notification must be retryable"
    );
    composer.layout(bounds);
    assert_eq!(text(&composer), ["0:1", "1:1"]);
}

#[test]
fn independent_label_in_skipped_group_keeps_its_reader() {
    use crate::layout::BoxLayout;

    let mut composer = Composer::new();
    let value = State::new(0usize);
    let root_runs = std::cell::Cell::new(0);
    let skips = std::cell::Cell::new(0);
    let build = |ctx: &mut ComposeCtx| {
        root_runs.set(root_runs.get() + 1);
        let key = ctx.next_key();
        match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
            GroupStatus::Skip => skips.set(skips.get() + 1),
            GroupStatus::Enter => {
                let value = value.clone();
                ctx.independent_label(move || value.get().to_string());
            }
        }
        ctx.end_restartable_group();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(composer.independent_labels.len(), 1);

    // Force an unrelated full composition in which the entire group skips.
    composer.compose(build);
    composer.layout(bounds);
    assert_eq!(skips.get(), 1);
    assert_eq!(
        composer.independent_labels.len(),
        1,
        "a skipped label is still live"
    );
    root_runs.set(0);
    value.set(7);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(
        root_runs.get(),
        0,
        "the retained reader must restart independently"
    );
    let leaf = composer.layout_root().unwrap().children[0];
    assert_eq!(
        composer.arena.nodes[leaf].last_text.as_ref().unwrap().0,
        "7"
    );
}

#[test]
fn independent_label_layout_rollback_discards_staged_readers() {
    use super::transactions::LayoutTransaction;
    use crate::layout::BoxLayout;

    let mut composer = Composer::new();
    let old = State::new(1usize);
    let build = |ctx: &mut ComposeCtx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), BoxLayout::new());
        let old = old.clone();
        ctx.independent_label(move || old.get().to_string());
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let (&scope, label) = composer.independent_labels.iter().next().unwrap();
    let node_key = label.node_key;
    {
        let _uncommitted = LayoutTransaction::new(&mut composer);
        composer.stage_label(
            scope,
            node_key,
            "bad".to_string(),
            Arc::new(|| "bad".to_string()),
        );
        assert_eq!(composer.pending_labels.len(), 1);
    }
    assert!(composer.pending_labels.is_empty());
    composer.layout(Constraints::new(0.0, 601.0, 0.0, 300.0));
    old.set(2);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let leaf = composer.layout_root().unwrap().children[0];
    assert_eq!(
        composer.arena.nodes[leaf].last_text.as_ref().unwrap().0,
        "2"
    );
}

#[test]
fn independent_label_switches_state_dependencies() {
    let mut composer = Composer::new();
    let choose_second = State::new(false);
    let first = State::new(1usize);
    let second = State::new(2usize);
    let roots = std::cell::Cell::new(0);
    let build = |ctx: &mut ComposeCtx| {
        roots.set(roots.get() + 1);
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let choose_second = choose_second.clone();
        let first = first.clone();
        let second = second.clone();
        ctx.independent_label(move || {
            if choose_second.get() {
                second.get()
            } else {
                first.get()
            }
            .to_string()
        });
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let child = composer.layout_root().unwrap().children[0];
    roots.set(0);
    choose_second.set(true);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(
        composer.arena.nodes[child].last_text.as_ref().unwrap().0,
        "2"
    );
    assert_eq!(roots.get(), 0);

    first.set(7);
    assert!(
        !composer.recompose(build),
        "the old state must no longer trigger the reader"
    );
    second.set(9);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(
        composer.arena.nodes[child].last_text.as_ref().unwrap().0,
        "9"
    );
    assert_eq!(roots.get(), 0);
}

#[test]
fn independent_label_falls_back_when_its_state_also_drives_layout() {
    let mut composer = Composer::new();
    let width = State::new(20.0f32);
    let roots = std::cell::Cell::new(0);
    let build = |ctx: &mut ComposeCtx| {
        roots.set(roots.get() + 1);
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let width_for_label = width.clone();
        ctx.independent_label(move || width_for_label.get().to_string());
        let leaf = ctx.next_key();
        ctx.start_leaf(leaf, Modifier::new().width(&width).height(10.0));
        ctx.end_node();
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    let root = composer.layout_root_idx().unwrap();
    let label = composer.arena.nodes[root].children[0];
    let sized_leaf = composer.arena.nodes[root].children[1];
    assert_eq!(composer.arena.nodes[sized_leaf].measured_size.width, 20.0);

    roots.set(0);
    width.set(35.0);
    // Model a mixed notification arriving after the layout classification in recompose().
    assert!(composer.layout_dirty_keys.is_empty());
    assert!(!composer.try_restart_independent_labels());
    assert!(
        composer.has_pending_states(),
        "fallback must keep the batch queued"
    );
    assert!(composer.recompose(build));
    assert_eq!(
        roots.get(),
        1,
        "shared composition and layout reads must use the ordinary path"
    );
    composer.layout(bounds);
    assert_eq!(
        composer.arena.nodes[label].last_text.as_ref().unwrap().0,
        "35"
    );
    assert_eq!(composer.arena.nodes[sized_leaf].measured_size.width, 35.0);
}

#[test]
fn independent_label_falls_back_when_a_container_reads_the_same_state() {
    use crate::runtime::state::State;

    let mut composer = Composer::new();
    let shared = State::new(0usize);
    let roots = std::cell::Cell::new(0);
    let build = |ctx: &mut ComposeCtx| {
        roots.set(roots.get() + 1);
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        // The container reads the same value, so the label is not the only consumer.
        let _ = shared.get();
        let read = {
            let shared = shared.clone();
            move || shared.get().to_string()
        };
        ctx.independent_label(read);
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    roots.set(0);
    shared.set(7);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(
        roots.get(),
        1,
        "a container that read the value still needs the full composition"
    );
    let leaf = composer.layout_root().unwrap().children[0];
    assert_eq!(
        composer.arena.nodes[leaf].last_text.as_ref().unwrap().0,
        "7"
    );
}

#[test]
fn independent_label_registration_follows_the_current_pass() {
    use crate::runtime::state::State;

    let mut composer = Composer::new();
    let rows: Vec<_> = (0..3).map(|_| State::new(0usize)).collect();
    let count = std::cell::Cell::new(3usize);
    let roots = std::cell::Cell::new(0);
    let build = |ctx: &mut ComposeCtx| {
        roots.set(roots.get() + 1);
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        for row in rows.iter().take(count.get()) {
            let row = row.clone();
            ctx.independent_label(move || row.get().to_string());
        }
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    // Drop a row and force a full pass, which republishes the restartable set.
    count.set(2);
    composer.mark_content_dirty();
    roots.set(0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(roots.get(), 1);
    assert_eq!(composer.layout_root().unwrap().children.len(), 2);
    // The removed row has no reader left: nothing restarts and nothing panics.
    roots.set(0);
    rows[2].set(9);
    assert!(!composer.recompose(build));
    // A live row still restarts by itself.
    rows[1].set(5);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(roots.get(), 0, "a live row must not need the root");
    let leaf = composer.layout_root().unwrap().children[1];
    assert_eq!(
        composer.arena.nodes[leaf].last_text.as_ref().unwrap().0,
        "5"
    );
}

#[test]
fn independent_label_falls_back_inside_a_lazy_list() {
    use crate::layout::lazy::{LazyColumn, LazyListState};
    use crate::runtime::state::State;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut composer = Composer::new();
    let rows: Vec<State<usize>> = (0..50).map(|_| State::new(0usize)).collect();
    let list = LazyListState::new();
    let roots = std::cell::Cell::new(0);
    let labels = Arc::new(AtomicUsize::new(0));
    let build = |ctx: &mut ComposeCtx| {
        roots.set(roots.get() + 1);
        let rows = rows.clone();
        let labels = labels.clone();
        LazyColumn::new()
            .modifier(Modifier::new().height(300.0))
            .state(list.clone())
            .items(
                rows.len(),
                |i| i as u64,
                move |ctx, i| {
                    let row = rows[i].clone();
                    let labels = labels.clone();
                    ctx.independent_label(move || {
                        labels.fetch_add(1, Ordering::Relaxed);
                        format!("row {:07}", row.get())
                    });
                },
            )
            .build(ctx);
    };
    let bounds = Constraints::new(0.0, 400.0, 0.0, 400.0);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert!(
        labels.load(Ordering::Relaxed) > 0,
        "the lazy list must compose some items before this test means anything"
    );
    assert!(
        !composer.layout_deps.contains_key(&rows[2].signal_id()),
        "after the first layout the row state is not a layout read"
    );
    // Section 3.4 evidence: the list's own measurement bookkeeping left a state pending.
    // `known_total` is one of them; after the first layout its reader is not an independent
    // label, so the next row write joins a batch the fast path cannot restart.
    let pending_after_layout = composer.pending_states.pending_ids();
    assert!(
        pending_after_layout.contains(&list.known_total.signal_id()),
        "the lazy list wrote known_total during layout and it is still pending"
    );
    assert!(
        !composer.independent_labels.is_empty(),
        "the rows staged independent label readers"
    );
    labels.store(0, Ordering::Relaxed);
    roots.set(0);
    rows[2].set(7);
    let composed = composer.recompose(build);
    composer.layout(bounds);
    assert!(composed, "the write has to schedule something");
    // The first write after one layout still takes the root: leftover bookkeeping states
    // (see above) share the batch with the row state.
    assert_eq!(
        roots.get(),
        1,
        "the initial pending batch takes the root composition"
    );

    // A converged frame loop drains those bookkeeping passes. After that, a row write is served
    // by the independent-label fast path: the build closure does not run (roots stays 0) and only
    // the label reader runs (labels == 1). Section 3.4 steady-state evidence.
    for _ in 0..16 {
        if !composer.recompose(build) {
            break;
        }
        composer.layout(bounds);
    }
    assert_eq!(
        composer.pending_states.len(),
        0,
        "the lazy list settles after the bookkeeping passes"
    );
    labels.store(0, Ordering::Relaxed);
    roots.set(0);
    rows[1].set(5);
    assert!(composer.recompose(build));
    composer.layout(bounds);
    assert_eq!(
        roots.get(),
        0,
        "a converged lazy list restarts the label without re-entering the root build"
    );
    assert_eq!(
        labels.load(Ordering::Relaxed),
        1,
        "only the row label reader ran"
    );
    assert_eq!(composer.pending_states.len(), 0);
}

fn build_labels(ctx: &mut ComposeCtx, count: usize, value: &str) {
    let root = ctx.next_key();
    ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
    for i in 0..count {
        let label = if i == 1 { value } else { "stable" };
        crate::components::Text::new(label).build(ctx);
    }
    ctx.end_node();
}


/// What an incremental placement would have to rest on: when one child of a column changes size,
/// the children before it keep position and size, the ones after it shift by exactly the delta, and
/// none of them is measured again.
///
/// This is a probe, not an optimization. `content_epoch` advances only on a real measure, so it says
/// whether the untouched children were folded (cheap) or measured (expensive) — the answer decides
/// whether the remaining cost is measurement or placement bookkeeping.
#[test]
fn one_child_growing_shifts_only_the_tail_of_a_column() {
    let mut composer = Composer::new();
    let bounds = Constraints::new(0.0, 200.0, 0.0, 400.0);
    let height = State::new(19.0f32);
    let read = height.clone();
    let build = move |ctx: &mut ComposeCtx| {
        crate::layout::Column::new().build(ctx, |ctx| {
            for i in 0..6 {
                let h = if i == 1 { read.get() } else { 19.0 };
                let key = ctx.next_key();
                ctx.start_leaf(key, Modifier::new().size(50.0, h));
                ctx.end_node();
            }
        });
    };
    composer.compose(&build);
    composer.layout(bounds);
    let children = composer.layout_root().unwrap().children.clone();
    assert_eq!(children.len(), 6);
    let snapshot = |composer: &Composer| -> Vec<(f32, f32, f32, u64)> {
        children
            .iter()
            .map(|&c| {
                let node = &composer.arena.nodes[c];
                (
                    node.position.y,
                    node.measured_size.height,
                    node.measured_size.width,
                    node.content_epoch,
                )
            })
            .collect()
    };
    let before = snapshot(&composer);

    height.set(38.0);
    composer.recompose(&build);
    composer.layout(bounds);
    let after = snapshot(&composer);

    assert_eq!(
        before[0], after[0],
        "a child before the change must keep its geometry and must not be measured again"
    );
    assert!(
        after[1].1 > before[1].1,
        "the changed label has to grow for this test to mean anything"
    );
    let delta = after[1].1 - before[1].1;
    for i in 2..6 {
        assert_eq!(
            (before[i].1, before[i].2),
            (after[i].1, after[i].2),
            "child {i} size must not change: its own content did not"
        );
        assert!(
            (after[i].0 - before[i].0 - delta).abs() < 0.5,
            "child {i} must shift by the delta the changed child added, not by anything else"
        );
    }
    // Child 0 sits BEFORE the change: its constraints did not move, so it folds (no real measure).
    assert_eq!(
        before[0].3, after[0].3,
        "a child before the change keeps its constraints and must fold"
    );
    // The tail does NOT fold: phase 1 hands every non-weighted child the REMAINING main axis
    // (`A::build_phase1(constraints, main_remaining)`), and the changed child ate 19 px of it. Each
    // later child is therefore re-measured with a smaller maximum — same result here, real work.
    // An incremental placement would have to decide when that budget change cannot matter.
    for i in 2..6 {
        assert!(
            after[i].3 > before[i].3,
            "child {i} is re-measured: its remaining main-axis budget shrank with the changed child"
        );
    }
}

#[test]
fn text_patch_updates_one_leaf_without_relinking_siblings() {
    use crate::runtime::materialize::{CHILD_LINKS, DESC_BUILDS, TEXT_WRITES};

    let mut composer = Composer::new();
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    composer.compose(|ctx| build_labels(ctx, 100, "i"));
    composer.layout(bounds);
    let children = composer.layout_root().unwrap().children.clone();
    assert_eq!(children.len(), 100);
    let index = composer.prev_node_by_key.clone();
    let old_width = composer.arena.nodes[children[1]].measured_size.width;
    DESC_BUILDS.set(0);
    TEXT_WRITES.set(0);
    CHILD_LINKS.set(0);
    composer.compose(|ctx| build_labels(ctx, 100, "a much longer label"));
    let work = (TEXT_WRITES.get(), CHILD_LINKS.get());
    composer.layout(bounds);
    assert_eq!(composer.prev_node_by_key, index);
    assert_eq!(composer.layout_root().unwrap().children, children);
    let leaf = &composer.arena.nodes[children[1]];
    assert_eq!(leaf.last_text.as_ref().unwrap().0, "a much longer label");
    assert!(leaf.measured_size.width > old_width);
    assert_eq!(work, (1, 0), "text writes and child attachments");
    assert_eq!(
        DESC_BUILDS.get(),
        1,
        "only the parent needs a full descriptor"
    );
}

#[test]
fn text_patch_ignores_clean_labels_and_recovers_from_a_late_key_change() {
    use crate::runtime::materialize::{CHILD_LINKS, DESC_BUILDS, LEAF_UPDATES};

    let mut composer = Composer::new();
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    let build = |ctx: &mut ComposeCtx, first: &str, tail: u64| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        crate::components::Text::new(first).build(ctx);
        crate::components::Text::new("middle").build(ctx);
        ctx.key(tail, |ctx| {
            crate::components::Text::new("tail").build(ctx);
        });
        ctx.end_node();
    };
    let mut render = |first: &str, tail: u64, expected| {
        DESC_BUILDS.set(0);
        LEAF_UPDATES.set(0);
        CHILD_LINKS.set(0);
        composer.compose(|ctx| build(ctx, first, tail));
        let work = (DESC_BUILDS.get(), LEAF_UPDATES.get(), CHILD_LINKS.get());
        assert_eq!(work, expected, "descriptors, leaf updates and attachments");
        composer.layout(bounds);
        let children = &composer.layout_root().unwrap().children;
        assert_eq!(children.len(), 3);
        let nodes = &composer.arena.nodes;
        assert_eq!(nodes[children[0]].last_text.as_ref().unwrap().0, first);
        assert_eq!(nodes[children[1]].last_text.as_ref().unwrap().0, "middle");
        assert_eq!(nodes[children[2]].last_text.as_ref().unwrap().0, "tail");
        (nodes[children[0]].id, nodes[children[2]].id)
    };
    let mounted = render("initial", 1, (4, 0, 3));
    assert_eq!(render("initial", 1, (1, 0, 0)), mounted);
    assert_eq!(render("changed", 1, (1, 1, 0)), mounted);
    let replaced = render("changed again", 2, (4, 0, 3));
    assert_eq!(mounted.0, replaced.0);
    assert_ne!(mounted.1, replaced.1);
    assert_eq!(render("changed again", 2, (1, 0, 0)), replaced);
}

#[test]
fn text_patch_keeps_pending_measurement_across_repeated_composes() {
    use crate::runtime::materialize::{CHILD_LINKS, TEXT_WRITES};

    let mut composer = Composer::new();
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    composer.compose(|ctx| build_labels(ctx, 3, "i"));
    composer.layout(bounds);
    let leaf = composer.layout_root().unwrap().children[1];
    let old_width = composer.arena.nodes[leaf].measured_size.width;
    TEXT_WRITES.set(0);
    CHILD_LINKS.set(0);
    for label in ["intermediate", "final longer label", "final longer label"] {
        composer.compose(|ctx| build_labels(ctx, 3, label));
        assert!(composer.arena.nodes[leaf].dirty);
    }
    assert_eq!((TEXT_WRITES.get(), CHILD_LINKS.get()), (2, 0));
    composer.layout(bounds);
    let node = &composer.arena.nodes[leaf];
    assert_eq!(node.last_text.as_ref().unwrap().0, "final longer label");
    assert!(node.measured_size.width > old_width);
    TEXT_WRITES.set(0);
    composer.compose(|ctx| build_labels(ctx, 3, "final longer label"));
    assert_eq!((TEXT_WRITES.get(), CHILD_LINKS.get()), (0, 0));
}

#[test]
fn text_patch_falls_back_for_keyed_moves_insertions_and_removals() {
    use crate::runtime::materialize::CHILD_LINKS;

    fn build(ctx: &mut ComposeCtx, keys: &[u64]) {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        for &key in keys {
            ctx.key(key, |ctx| {
                crate::components::Text::new(format!("label {key}")).build(ctx);
            });
        }
        ctx.end_node();
    }

    let mut composer = Composer::new();
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    let mut render = |keys: &[u64]| {
        CHILD_LINKS.set(0);
        composer.compose(|ctx| build(ctx, keys));
        composer.layout(bounds);
        let parent = composer.layout_root().unwrap();
        assert_eq!(parent.children.len(), keys.len());
        assert_eq!(CHILD_LINKS.get(), keys.len());
        parent
            .children
            .iter()
            .zip(keys)
            .map(|(&idx, key)| {
                let node = &composer.arena.nodes[idx];
                assert_eq!(node.parent_id, Some(parent.id));
                assert_eq!(node.last_text.as_ref().unwrap().0, format!("label {key}"));
                node.id
            })
            .collect::<Vec<_>>()
    };
    let initial = render(&[1, 2, 3]);
    assert_eq!(render(&[1, 3, 2]), vec![initial[0], initial[2], initial[1]]);
    assert_eq!(render(&[1, 3]), vec![initial[0], initial[2]]);
    let restored = render(&[1, 2, 3]);
    assert_eq!(restored[0], initial[0]);
    assert_eq!(restored[2], initial[2]);
    assert_ne!(restored[1], initial[1]);
}

#[test]
fn text_patch_mixed_leaf_keeps_its_parent_and_latest_size_before_layout() {
    use crate::runtime::materialize::{CHILD_LINKS, TEXT_WRITES};

    let mut composer = Composer::new();
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    let build = |ctx: &mut ComposeCtx, width: f32, value: &str| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        crate::components::Text::new("stable").build(ctx);
        let spacer = ctx.next_key();
        ctx.start_leaf(spacer, Modifier::new().size(width, 12.0));
        ctx.end_node();
        crate::components::Text::new(value).build(ctx);
        ctx.end_node();
    };
    composer.compose(|ctx| build(ctx, 10.0, "initial"));
    composer.layout(bounds);
    let ids = composer.prev_node_by_key.clone();
    let parent = composer.layout_root().unwrap();
    let children = parent.children.clone();
    let parent_id = parent.id;
    TEXT_WRITES.set(0);
    CHILD_LINKS.set(0);
    composer.compose(|ctx| build(ctx, 24.0, "changed"));
    composer.compose(|ctx| build(ctx, 36.0, "changed"));
    composer.layout(bounds);

    assert_eq!((TEXT_WRITES.get(), CHILD_LINKS.get()), (1, 0));
    assert_eq!(composer.prev_node_by_key, ids);
    assert_eq!(composer.layout_root().unwrap().children, children);
    for &idx in &children {
        assert_eq!(composer.arena.nodes[idx].parent_id, Some(parent_id));
    }
    assert_eq!(composer.arena.nodes[children[1]].measured_size.width, 36.0);
    let label = &composer.arena.nodes[children[2]];
    assert_eq!(label.last_text.as_ref().unwrap().0, "changed");
}

#[test]
fn text_patch_mixed_siblings_keep_links_and_refresh_callback() {
    use crate::runtime::materialize::{CHILD_LINKS, DESC_BUILDS, TEXT_WRITES};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut composer = Composer::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    let build = |ctx: &mut ComposeCtx, version: usize| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        for i in 0..100 {
            let label = if i == 1 && version > 1 {
                "longer label"
            } else {
                "i"
            };
            crate::components::Text::new(label).build(ctx);
        }
        let seen = calls.clone();
        crate::components::Text::new("callback")
            .on_text_layout(move |_| seen.store(version, Ordering::Relaxed))
            .build(ctx);
        ctx.end_node();
    };
    composer.compose(|ctx| build(ctx, 1));
    composer.layout(bounds);
    let ids = composer.prev_node_by_key.clone();
    let children = composer.layout_root().unwrap().children.clone();
    let old_width = composer.arena.nodes[children[1]].measured_size.width;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    DESC_BUILDS.set(0);
    TEXT_WRITES.set(0);
    CHILD_LINKS.set(0);
    composer.compose(|ctx| build(ctx, 2));
    composer.layout(bounds);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(composer.prev_node_by_key, ids);
    assert_eq!(composer.layout_root().unwrap().children, children);
    assert!(composer.arena.nodes[children[1]].measured_size.width > old_width);
    assert_eq!((TEXT_WRITES.get(), CHILD_LINKS.get()), (2, 0));
    assert_eq!(
        DESC_BUILDS.get(),
        2,
        "only the parent and callback need descriptors"
    );
}

#[test]
fn text_patch_preserves_links_when_adding_and_replacing_a_callback() {
    use crate::runtime::materialize::CHILD_LINKS;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut composer = Composer::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let bounds = Constraints::new(0.0, 600.0, 0.0, 300.0);
    for version in 0..=2 {
        CHILD_LINKS.set(0);
        let seen = calls.clone();
        composer.compose(|ctx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            crate::components::Text::new(format!("first {version}")).build(ctx);
            let mut label = crate::components::Text::new("second");
            if version != 0 {
                label = label.on_text_layout(move |_| seen.store(version, Ordering::Relaxed));
            }
            label.build(ctx);
            ctx.end_node();
        });
        composer.layout(bounds);
        assert_eq!(CHILD_LINKS.get(), if version == 0 { 2 } else { 0 });
        assert_eq!(calls.load(Ordering::Relaxed), version);
        let first = composer.layout_root().unwrap().children[0];
        assert_eq!(
            composer.arena.nodes[first].last_text.as_ref().unwrap().0,
            format!("first {version}")
        );
    }
}

#[test]
fn a_claimed_root_keeps_its_index_between_layouts() {
    use crate::runtime::materialize::REFILL_VISITS;

    let mut composer = Composer::new();
    let build = |ctx: &mut ComposeCtx| {
        let key = ctx.next_key();
        if let GroupStatus::Enter =
            ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new())
        {
            for _ in 0..100 {
                let leaf = ctx.next_key();
                ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    };
    composer.compose(build);
    composer.layout(Constraints::new(0.0, 500.0, 0.0, 500.0));
    let original = composer.prev_node_by_key.clone();
    assert_eq!(original.len(), 101);
    REFILL_VISITS.set(0);
    for _ in 0..3 {
        composer.compose(build);
        assert_eq!(composer.skip_claims, 1);
    }
    assert_eq!(
        REFILL_VISITS.get(),
        0,
        "repeated skips must not refill the index"
    );
    assert_eq!(composer.prev_node_by_key, original);

    composer.compose(|_| {});
    assert!(composer.layout_root_idx().is_none());
    assert!(composer.prev_node_by_key.is_empty());
    assert_eq!(composer.arena.free.len(), 101);
}

#[test]
fn a_partial_claim_reclaims_only_the_removed_sibling() {
    let mut composer = Composer::new();
    let build = |ctx: &mut ComposeCtx, show_sibling: bool| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let group = ctx.next_key();
        if let GroupStatus::Enter =
            ctx.start_restartable_group(group, Modifier::new(), crate::layout::BoxLayout::new())
        {
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
            ctx.end_node();
        }
        ctx.end_restartable_group();
        if show_sibling {
            let sibling = ctx.next_key();
            ctx.start_leaf(sibling, Modifier::new().size(12.0, 12.0));
            ctx.end_node();
        }
        ctx.end_node();
    };
    let bounds = Constraints::new(0.0, 100.0, 0.0, 100.0);
    composer.compose(|ctx| build(ctx, true));
    composer.layout(bounds);
    let root = composer.layout_root().unwrap();
    let removed = root.children[1];
    let group = root.children[0];
    let leaf = composer.arena.nodes[group].children[0];
    let key = composer.arena.nodes[leaf].slot_key;
    let before = composer.prev_node_by_key[&key];

    composer.compose(|ctx| build(ctx, false));
    assert_eq!(composer.skip_claims, 1);
    assert!(composer.arena.free.contains(&removed));
    assert_eq!(before.resolve_slot(&composer.arena.nodes, key), Some(leaf));
    composer.compose(|ctx| build(ctx, false));
    composer.layout(bounds);
    assert_eq!(composer.prev_node_by_key.len(), 3);
    assert_eq!(composer.prev_node_by_key[&key], before);
    assert_eq!(composer.layout_root().unwrap().children, vec![group]);
    assert_eq!(composer.arena.nodes[group].children, vec![leaf]);
}

#[test]
fn a_rekeyed_allocation_rejects_its_old_slot() {
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new());
        ctx.end_node();
    });
    composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
    let root = composer.layout_root_idx().unwrap();
    let old = composer.arena.nodes[root].slot_key;
    composer.arena.nodes[root].slot_key = old.wrapping_add(1);
    assert_eq!(composer.previous_node(old), None);
    assert_eq!(composer.take_previous_node(old), None);
}

fn replace_indexed_leaf(composer: &mut Composer) -> usize {
    use crate::layout::node::LayoutNode;

    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new());
        ctx.end_node();
    });
    composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
    let old = composer.layout_root_idx().unwrap();
    let key = composer.arena.nodes[old].slot_key;
    composer.arena.free_root();
    // Simulate a replacement between layout and the next compose. Even the same
    // logical key must not authorize access to a different allocation.
    let mut replacement = LayoutNode::default();
    replacement.slot_key = key;
    let index = composer.arena.alloc(replacement);
    assert_eq!(index, old);
    index
}

#[test]
fn stale_reuse_entry_cannot_overwrite_a_recycled_leaf() {
    let mut composer = Composer::new();
    let recycled = replace_indexed_leaf(&mut composer);
    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().size(12.0, 10.0));
        ctx.end_node();
    });
    assert_ne!(composer.layout_root_idx().unwrap(), recycled);
}

#[test]
fn stale_reuse_entry_cannot_reclaim_a_recycled_leaf() {
    let mut composer = Composer::new();
    let recycled = replace_indexed_leaf(&mut composer);
    let id = composer.arena.nodes[recycled].id;
    composer.compose(|_| {});
    assert_eq!(composer.arena.nodes[recycled].id, id);
    assert!(!composer.arena.free.contains(&recycled));
}

/// Regression: composing twice in the same frame (recompose loop) — after the first materialization, prev_node_by_key has been drained,
/// the second materialize must keep the existing tree (guard: prev empty + root present) — otherwise an empty-prev rebuild
/// → Skip recovery fails entirely → tree collapse (the bug where coordinates scrambled the instant an animation started).
#[test]
fn test_same_frame_second_compose_retains_tree() {
    let mut composer = Composer::new();

    // Frame 1: initial compose + layout (prev built)
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });

    // Frame 2: two composes in the same frame (simulating the recompose loop — no layout in between):
    // the first compose materializes and drains prev_node_by_key; the second materialize
    // no longer hits the guard (the 8548718 guard was removed — it wrongly blocked real Enter content of a second same-frame compose,
    // such as an AnimatedContent switch frame) — so it takes the defensive fallback rebuild:
    // Skip has no cache → rebuild as Enter (dirty re-measure) — no collapse, content correct
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });

    let root2 = composer.layout_root_idx().expect("帧2 root");
    // Tree intact (root valid + content preserved — the fallback rebuild does not collapse)
    let nodes = composer.arena_nodes();
    assert!(
        nodes[root2].children.len() == 1,
        "root 仍有一个 leaf 子节点（未塌缩）"
    );

    // Frame 3: prev empty (frame 2 had no layout — collect never ran) → fallback rebuild (no collapse, content correct)
    let nodes2 = composer.arena_nodes().len();
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    let nodes3 = composer.arena_nodes().len();
    let root3 = composer.layout_root_idx().expect("帧3 root");
    assert!(
        composer.arena_nodes()[root3].children.len() == 1,
        "帧3 重建后树完整"
    );

    // Frame 4: frame 3 already collected → back to Skip reuse (node count stops growing)
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    let nodes4 = composer.arena_nodes().len();
    assert_eq!(nodes3, nodes4, "帧4 应恢复 Skip 复用（节点数不变）");
}

/// **Key regression case** for the Phase 4 key fix: when a scope layer exists (the scope is the parent of the group in the slot tree,
/// while the LayoutNode tree has no scope layer — the two trees' paths disagree), the reuse index should still hit by slot_key.
/// Under the path-key implementation this scenario missed → always Enter; after the slot_key fix it should Skip.
#[test]
fn test_is_skip_with_scope_layer() {
    let mut composer = Composer::new();
    let count: State<i32> = State::new(0);

    composer.compose(|ctx| {
        ctx.start_scope();
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let _ = count.get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
        ctx.end_scope();
    });

    // layout once: populate the reuse index (real flow: compose → layout → next frame's compose)
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 100.0, 0.0, 100.0,
    ));

    // Frame 2: no state change → group slot Clean → index hit by slot_key → Skip (even though the scope layer exists in the slot tree)
    let mut skip_happened = false;
    composer.compose(|ctx| {
        ctx.start_scope();
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => skip_happened = true,
            GroupStatus::Enter => {
                let _ = count.get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
        ctx.end_scope();
    });
    assert!(
        skip_happened,
        "含 scope 层的 clean group 应 Skip（slot_key 键修复后两棵树路径错位不再导致 miss）——若 Enter 说明回归"
    );
    // Self-cleanup: layout after frame 2 (resets the dependency-recording mode — equivalent to take_deps)
}

/// Phase 5: the changed parameter-comparison mechanism — frame 1 writes the parameter into slot.params; in frame 2 the same parameter compares as false (unchanged).
/// Returns true when the parameter changed (triggering a rebuild).
#[test]
fn test_changed_param_comparison() {
    let mut composer = Composer::new();

    // Frame 1: parameter "hello" (first time → changed=true)
    let mut p1 = None;
    composer.compose(|ctx| {
        p1 = Some(ctx.changed(&"hello".to_string()));
        let k = ctx.next_key();
        ctx.start_leaf(k, Modifier::new());
        ctx.end_node();
    });
    assert_eq!(p1, Some(true), "首次 changed 应返回 true");

    // Frame 2: same parameter → changed=false (unchanged)
    let mut p2 = None;
    composer.compose(|ctx| {
        p2 = Some(ctx.changed(&"hello".to_string()));
        let k = ctx.next_key();
        ctx.start_leaf(k, Modifier::new());
        ctx.end_node();
    });
    assert_eq!(p2, Some(false), "同参数 changed 应返回 false（未变）");

    // Frame 3: parameter changed → changed=true
    let mut p3 = None;
    composer.compose(|ctx| {
        p3 = Some(ctx.changed(&"world".to_string()));
        let k = ctx.next_key();
        ctx.start_leaf(k, Modifier::new());
        ctx.end_node();
    });
    assert_eq!(p3, Some(true), "参数变化 changed 应返回 true");

    // Frame 4: back to frame 2's parameter (same slot → compared against the previous frame, which was "world" → changed → true)
    let mut p4 = None;
    composer.compose(|ctx| {
        p4 = Some(ctx.changed(&"hello".to_string()));
        let k = ctx.next_key();
        ctx.start_leaf(k, Modifier::new());
        ctx.end_node();
    });
    assert_eq!(p4, Some(true), "与上帧比较（hello vs world）→ 变化 → true");
}

/// Phase 5: parameter-equality skip integration test — a `#[composable]` component declares its parameter via ctx.changed,
/// parameter unchanged + slot clean → group Skip; parameter changed → Enter.
#[test]
fn test_param_equal_skip_integration() {
    let mut composer = Composer::new();
    let mut title = "hello".to_string();
    let mut last_status = None;

    let compose_once = |composer: &mut Composer, title: &str, out: &mut Option<GroupStatus>| {
        composer.compose(|ctx| {
            // component (simulating `#[composable]`): parameter declaration (before starting the group)
            let _changed = ctx.changed(&title.to_string());
            let key = ctx.next_key();
            let status =
                ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new());
            *out = Some(status);
            if let GroupStatus::Enter = status {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                }
                ctx.end_node();
            }
            ctx.end_restartable_group();
        });
    };

    // Frame 1: parameter "hello" (first time → Enter)
    compose_once(&mut composer, &title, &mut last_status);
    assert_eq!(last_status, Some(GroupStatus::Enter), "首次应 Enter");
    // layout (populates the reuse index)
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 100.0, 0.0, 100.0,
    ));

    // Frame 2: parameter unchanged → Skip (parameter equality + slot clean)
    compose_once(&mut composer, &title, &mut last_status);
    assert_eq!(
        last_status,
        Some(GroupStatus::Skip),
        "参数未变 + clean 应 Skip"
    );
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 100.0, 0.0, 100.0,
    ));

    // Frame 3: parameter changed → Enter (even though the slot is clean)
    title = "world".to_string();
    compose_once(&mut composer, &title, &mut last_status);
    assert_eq!(
        last_status,
        Some(GroupStatus::Enter),
        "参数变化应 Enter（绕过 clean-skip）"
    );
}

/// Phase 5 edge case: the number of changed calls changes (2 params last frame, 1 this frame) → conservative Enter (unequal).
#[test]
fn test_changed_count_change_enters() {
    let mut composer = Composer::new();
    let mut last_status = None;

    // Frame 1: 2 parameters
    composer.compose(|ctx| {
        ctx.changed(&"a".to_string());
        ctx.changed(&1u32);
        let k = ctx.next_key();
        let s = ctx.start_restartable_group(k, Modifier::new(), crate::layout::BoxLayout::new());
        last_status = Some(s);
        if let GroupStatus::Enter = s {
            ctx.end_node();
        }
        ctx.end_restartable_group();
    });

    // Frame 2: 1 parameter (call count changed) → compared against last frame's 2 params → counts unequal → Enter (conservative)
    composer.compose(|ctx| {
        ctx.changed(&"a".to_string());
        let k = ctx.next_key();
        let s = ctx.start_restartable_group(k, Modifier::new(), crate::layout::BoxLayout::new());
        last_status = Some(s);
        if let GroupStatus::Enter = s {
            ctx.end_node();
        }
        ctx.end_restartable_group();
    });
    assert_eq!(
        last_status,
        Some(GroupStatus::Enter),
        "changed 次数变化（2→1）应保守 Enter"
    );

    // Frame 3: back to 2 params (compared against frame 2's 1 param → counts unequal → Enter)
    composer.compose(|ctx| {
        ctx.changed(&"a".to_string());
        ctx.changed(&1u32);
        let k = ctx.next_key();
        let s = ctx.start_restartable_group(k, Modifier::new(), crate::layout::BoxLayout::new());
        last_status = Some(s);
        if let GroupStatus::Enter = s {
            ctx.end_node();
        }
        ctx.end_restartable_group();
    });
    assert_eq!(
        last_status,
        Some(GroupStatus::Enter),
        "次数恢复 1→2 应保守 Enter"
    );
}

/// Phase 5 edge case: component structure switch (parameterized component → parameterless container) → conservative Enter, not a wrong Skip.
#[test]
fn test_param_to_plain_switch_enters() {
    let mut composer = Composer::new();
    let mut last_status = None;

    // Frame 1: the component that declares a parameter (changed called once)
    composer.compose(|ctx| {
        ctx.changed(&"x".to_string());
        let k = ctx.next_key();
        let s = ctx.start_restartable_group(k, Modifier::new(), crate::layout::BoxLayout::new());
        last_status = Some(s);
        if let GroupStatus::Enter = s {
            ctx.end_node();
        }
        ctx.end_restartable_group();
    });

    // Frame 2: the same slot now holds a parameterless container (changed not called) → pending empty vs last frame's params non-empty → unequal → Enter
    composer.compose(|ctx| {
        let k = ctx.next_key();
        let s = ctx.start_restartable_group(k, Modifier::new(), crate::layout::BoxLayout::new());
        last_status = Some(s);
        if let GroupStatus::Enter = s {
            ctx.end_node();
        }
        ctx.end_restartable_group();
    });
    assert_eq!(
        last_status,
        Some(GroupStatus::Enter),
        "参数组件→无参数容器切换应保守 Enter"
    );
}

/// Quantification: recomposition granularity of an unchanged frame — the ratio of clean (skippable / cache reusable) vs dirty (needs rebuild).
/// A high clean ratio → incremental recomposition achieved (marginal benefit of object reuse); a high dirty ratio → rebuilds are the main cost.
#[test]
fn test_quantify_reuse_ratio() {
    let mut composer = Composer::new();
    let count: State<i32> = State::new(0);

    // Simulated demo structure: root Column(scope) → 7 sections × (title Text + animated box Column + Text)
    let build_tree = |composer: &mut Composer| {
        composer.compose(|ctx| {
            ctx.start_scope();
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    for _ in 0..7 {
                        {
                            let k = ctx.next_key();
                            ctx.start_leaf(k, Modifier::new());
                            ctx.end_node();
                        } // title
                        let g = ctx.next_key();
                        match ctx.start_restartable_group(
                            g,
                            Modifier::new(),
                            crate::layout::BoxLayout::new(),
                        ) {
                            GroupStatus::Skip => {}
                            GroupStatus::Enter => {
                                let _ = count.get();
                                {
                                    let k = ctx.next_key();
                                    ctx.start_leaf(k, Modifier::new());
                                    ctx.end_node();
                                }
                            }
                        }
                        ctx.end_restartable_group();
                    }
                }
            }
            ctx.end_restartable_group();
            ctx.end_scope();
        });
    };

    build_tree(&mut composer);
    let clean1 = composer.compose_clean_count;
    let dirty1 = composer.compose_dirty_count;
    eprintln!("[quant] 帧1: clean={} dirty={}", clean1, dirty1);

    // Frame 2: no changes → everything should be clean (Skip)
    build_tree(&mut composer);
    let clean2 = composer.compose_clean_count;
    let dirty2 = composer.compose_dirty_count;
    eprintln!(
        "[quant] 帧2(无变化): clean={} dirty={}  → clean占比 {:.0}%",
        clean2,
        dirty2,
        if clean2 + dirty2 > 0 {
            clean2 * 100 / (clean2 + dirty2)
        } else {
            0
        }
    );
    assert!(
        clean2 >= dirty2,
        "无变化帧 clean 应 ≥ dirty（增量重组生效）"
    );
}

/// Phase D: verifying node reuse is in effect — over several consecutive compose+layout frames, the arena node count should stay stable
/// (reuse = no new allocs; no reuse = freshly allocated every frame → keeps growing).
#[test]
fn test_arena_reuse_stabilizes() {
    let mut composer = Composer::new();
    let count: State<i32> = State::new(0);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            ctx.start_scope();
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    for _ in 0..5 {
                        {
                            let k = ctx.next_key();
                            ctx.start_leaf(k, Modifier::new());
                            ctx.end_node();
                        }
                        let g = ctx.next_key();
                        match ctx.start_restartable_group(
                            g,
                            Modifier::new(),
                            crate::layout::BoxLayout::new(),
                        ) {
                            GroupStatus::Skip => {}
                            GroupStatus::Enter => {
                                let _ = count.get();
                                {
                                    let k = ctx.next_key();
                                    ctx.start_leaf(k, Modifier::new());
                                    ctx.end_node();
                                }
                            }
                        }
                        ctx.end_restartable_group();
                    }
                }
            }
            ctx.end_restartable_group();
            ctx.end_scope();
        });
    };

    build(&mut composer);
    let n1 = composer.arena.nodes.len();
    eprintln!("[reuse-check] frame1 nodes={}", n1);
    for _ in 0..10 {
        build(&mut composer);
    }
    eprintln!(
        "[key-stable] 帧2 clean={} dirty={}",
        composer.compose_clean_count, composer.compose_dirty_count
    );
    let n2 = composer.arena.nodes.len();
    eprintln!("[reuse-check] frame11 nodes={}", n2);
    assert!(
        n2 <= n1 + 2,
        "节点复用应使 arena 稳定：frame1={} frame11={}（无复用会持续增长）",
        n1,
        n2
    );
}

/// Legacy-issue verification: does the policy pool grow every frame (nodes are reused but a policy is allocated every frame → memory leak)
#[test]
fn test_policy_pool_growth() {
    let mut composer = Composer::new();
    let count: State<i32> = State::new(0);
    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = count.get();
                    {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new());
                        ctx.end_node();
                    }
                }
            }
            ctx.end_restartable_group();
        });
    };
    build(&mut composer);
    let p1 = composer.arena.policies.len();
    for _ in 0..20 {
        build(&mut composer);
    }
    let p2 = composer.arena.policies.len();
    eprintln!("[policy-growth] frame1={} frame21={}", p1, p2);
    assert!(
        p2 <= p1 + 1,
        "policy 池应稳定（复用 policy）——frame1={} frame21={}",
        p1,
        p2
    );
}

/// Regression test (Blocking bug found in review): reused nodes must be marked dirty according to slot_status —
/// a State change only marks the slot, with no bridge to LayoutNode.dirty; a reused node that is not marked dirty gets
/// its old size back from constant folding (animation/text never updates). This test: frame 2 sets the State → the node must be re-measured.
#[test]
fn test_reused_node_remeasures_on_state_change() {
    let mut composer = Composer::new();
    let count: State<f32> = State::new(50.0);
    let holder = std::cell::RefCell::new(None::<State<f32>>);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let s = ctx.remember(|| 0.0f32);
            *holder.borrow_mut() = Some(s.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = s.get();
                    // size driven by the State (dynamic size — evaluated at measure time + registers a dependency)
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new().size(&s, 10.0));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let root_idx = composer.layout_root_idx().unwrap();
    let w1 = composer.arena_nodes()[root_idx].children[0];
    let size1 = composer.arena_nodes()[w1].measured_size.width;
    eprintln!("[remeasure] frame1 w={}", size1);

    // Frame 2: State changed (size target changed) → node reused → must be re-measured (dirty bridging)
    let s = holder.borrow().clone().unwrap();
    s.set(300.0);
    build(&mut composer);
    let root_idx = composer.layout_root_idx().unwrap();
    let w1 = composer.arena_nodes()[root_idx].children[0];
    let size2 = composer.arena_nodes()[w1].measured_size.width;
    eprintln!("[remeasure] frame2 w={}", size2);
    assert!(
        size2 > size1 + 10.0,
        "State 变化后复用节点应重测：frame1 w={} frame2 w={}（冻结则 bug 复发）",
        size1,
        size2
    );
}

// ═══════════════════════════════════════════════════════════
// Two-phase dependency test (P2-1: reading an animated value during layout only re-measures, no recomposition)
// ═══════════════════════════════════════════════════════════

#[test]
fn test_dependency_reverse_graph_rebuilds_from_forward_reads() {
    let mut composer = Composer::new();
    let first = StateId::new(1);
    let second = StateId::new(2);

    composer
        .compose_slot_reads
        .insert(10, HashSet::from([first, second]));
    composer
        .compose_slot_reads
        .insert(20, HashSet::from([first]));
    composer.rebuild_compose_reverse_deps();
    assert_eq!(
        composer.slot_deps.get(&first),
        Some(&HashSet::from([10, 20]))
    );
    assert_eq!(composer.slot_deps.get(&second), Some(&HashSet::from([10])));

    composer
        .layout_slot_reads
        .insert(30, HashSet::from([second]));
    composer
        .layout_slot_reads
        .insert(40, HashSet::from([first, second]));
    composer.rebuild_layout_reverse_deps();
    assert_eq!(composer.layout_deps.get(&first), Some(&HashSet::from([40])));
    assert_eq!(
        composer.layout_deps.get(&second),
        Some(&HashSet::from([30, 40]))
    );
    composer.debug_assert_dependency_graphs();
}

/// T1 record routing: get() during composition goes into slot_deps; get() during layout (SizeDynamic inside measure) goes into layout_deps
#[test]
fn test_layout_dep_recording_split() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<f32>>);

    composer.compose(|ctx| {
        let s = ctx.remember(|| 0.0f32);
        *holder.borrow_mut() = Some(s.clone());
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let _ = s.get(); // composition-time read → slot_deps
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new().size(&s, 10.0)); // layout-time read → layout_deps
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));

    let s = holder.borrow().clone().unwrap();
    let sid = s.signal_id();
    assert!(
        composer.slot_deps.contains_key(&sid),
        "组合期 get() 应注册进 slot_deps"
    );
    assert!(
        composer.layout_deps.contains_key(&sid),
        "布局期（SizeDynamic）get() 应注册进 layout_deps"
    );
    // The same State recorded on two channels (composition + layout) separately
    let keys_layout = composer.layout_deps.get(&sid).unwrap();
    assert_eq!(keys_layout.len(), 1, "layout_deps 应含叶子节点 key");
    let leaf_key = *keys_layout.iter().next().unwrap();
    assert_eq!(
        composer.layout_slot_reads.get(&leaf_key).unwrap(),
        &std::collections::HashSet::from([sid])
    );
}

/// A measured slot with no dynamic read must replace its previous forward reads.
#[test]
fn test_layout_slot_reads_remove_empty_remeasure() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<f32>>);
    let use_dynamic = std::cell::Cell::new(true);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let state = ctx.remember(|| 10.0f32);
            *holder.borrow_mut() = Some(state.clone());
            let key = ctx.next_key();
            ctx.start_leaf(
                key,
                if use_dynamic.get() {
                    Modifier::new().size(&state, 10.0)
                } else {
                    Modifier::new().size(20.0, 10.0)
                },
            );
            ctx.end_node();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let state_id = holder.borrow().as_ref().unwrap().signal_id();
    assert!(composer.layout_deps.contains_key(&state_id));
    assert!(!composer.layout_slot_reads.is_empty());

    use_dynamic.set(false);
    // The external mode switch itself is not reactive. Queue a layout-only
    // invalidation so the next layout pass really measures this slot.
    holder
        .borrow()
        .as_ref()
        .unwrap()
        .as_raw()
        .set_animating(11.0);
    build(&mut composer);
    assert!(
        !composer.layout_deps.contains_key(&state_id),
        "空读取重测应移除 reverse edge"
    );
    assert!(
        composer
            .layout_slot_reads
            .values()
            .all(|reads| !reads.contains(&state_id))
    );

    holder
        .borrow()
        .as_ref()
        .unwrap()
        .as_raw()
        .set_animating(300.0);
    assert!(
        !composer.has_pending_states(),
        "移除布局读取后 State 不应继续入队"
    );
}

/// A cached sibling that is not remeasured must retain its forward layout reads.
#[test]
fn test_layout_slot_reads_preserve_untouched_cached_slot() {
    let mut composer = Composer::new();
    let first_holder = std::cell::RefCell::new(None::<State<f32>>);
    let second_holder = std::cell::RefCell::new(None::<State<f32>>);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let first = ctx.remember(|| 10.0f32);
            let second = ctx.remember(|| 20.0f32);
            *first_holder.borrow_mut() = Some(first.clone());
            *second_holder.borrow_mut() = Some(second.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let first_key = ctx.next_key();
                    ctx.start_leaf(first_key, Modifier::new().width(&first).height(10.0));
                    ctx.end_node();
                    let second_key = ctx.next_key();
                    ctx.start_leaf(second_key, Modifier::new().width(&second).height(10.0));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let first_id = first_holder.borrow().as_ref().unwrap().signal_id();
    let second_id = second_holder.borrow().as_ref().unwrap().signal_id();
    let second_key = *composer
        .layout_deps
        .get(&second_id)
        .unwrap()
        .iter()
        .next()
        .unwrap();
    let second_reads = composer.layout_slot_reads.get(&second_key).unwrap().clone();

    // Only the first leaf is dirty. The second leaf hits the measure cache and
    // must keep its previous forward edge instead of being treated as empty.
    first_holder
        .borrow()
        .as_ref()
        .unwrap()
        .as_raw()
        .set_animating(300.0);
    build(&mut composer);

    assert_eq!(
        composer.layout_slot_reads.get(&second_key),
        Some(&second_reads)
    );
    assert!(
        composer
            .layout_deps
            .get(&second_id)
            .unwrap()
            .contains(&second_key)
    );
    assert!(
        composer
            .layout_deps
            .get(&first_id)
            .is_some_and(|keys| !keys.is_empty())
    );
}

/// Removing a composed node must remove its layout forward and reverse edges.
#[test]
fn test_layout_slot_reads_remove_removed_slot() {
    let mut composer = Composer::new();
    let show_holder = std::cell::RefCell::new(None::<State<bool>>);
    let first_holder = std::cell::RefCell::new(None::<State<f32>>);
    let removed_holder = std::cell::RefCell::new(None::<State<f32>>);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let show = ctx.remember(|| true);
            let first = ctx.remember(|| 10.0f32);
            let removed = ctx.remember(|| 20.0f32);
            *show_holder.borrow_mut() = Some(show.clone());
            *first_holder.borrow_mut() = Some(first.clone());
            *removed_holder.borrow_mut() = Some(removed.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    if show.get() {
                        let first_key = ctx.next_key();
                        ctx.start_leaf(first_key, Modifier::new().width(&first).height(10.0));
                        ctx.end_node();
                        let removed_key = ctx.next_key();
                        ctx.start_leaf(removed_key, Modifier::new().width(&removed).height(10.0));
                        ctx.end_node();
                    }
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let removed_id = removed_holder.borrow().as_ref().unwrap().signal_id();
    let removed_key = *composer
        .layout_deps
        .get(&removed_id)
        .unwrap()
        .iter()
        .next()
        .unwrap();
    assert!(composer.layout_slot_reads.contains_key(&removed_key));

    show_holder.borrow().as_ref().unwrap().set(false);
    build(&mut composer);

    assert!(!composer.layout_slot_reads.contains_key(&removed_key));
    assert!(!composer.layout_deps.contains_key(&removed_id));
    removed_holder
        .borrow()
        .as_ref()
        .unwrap()
        .as_raw()
        .set_animating(300.0);
    assert!(
        !composer.has_pending_states(),
        "removed layout signal must be unsubscribed"
    );
    assert!(
        composer
            .layout_deps
            .contains_key(&first_holder.borrow().as_ref().unwrap().signal_id())
            == false,
        "the branch removes both dynamic leaves"
    );
}

/// An empty composition clears the forward graph and all reverse subscriptions.
#[test]
fn test_layout_slot_reads_clear_when_root_removed() {
    let mut composer = Composer::new();
    let watched = State::new(10.0f32);

    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().width(&watched).height(10.0));
        ctx.end_node();
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));
    assert!(!composer.layout_slot_reads.is_empty());

    composer.compose(|_ctx| {});
    watched.as_raw().set_animating(200.0);
    assert!(
        composer.has_pending_states(),
        "empty root test must start with a queued layout notification"
    );
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));

    assert!(composer.layout_slot_reads.is_empty());
    assert!(composer.layout_deps.is_empty());
    assert!(composer.layout_signal_handles.is_empty());
    assert!(
        !composer.has_pending_states(),
        "empty root must consume stale layout notification"
    );
}

#[test]
fn rolled_back_allocations_cannot_target_a_later_layout() {
    use super::transactions::LayoutTransaction;
    use crate::layout::node::{LayoutNode, NodeHandle};

    let mut composer = Composer::new();
    let retained = composer.arena.alloc(LayoutNode::default());
    composer.arena.nodes[retained].subcomposed = true;
    let existing = NodeHandle::capture(&composer.arena.nodes, retained);
    let abandoned = {
        let _transaction = LayoutTransaction::new(&mut composer);
        // Geometry rollback reads the first-write journal, so a writer records its pre-image
        // before it changes a geometry field.
        crate::runtime::composer::record_geometry_preimage_for(composer.arena.arena_id, &composer.arena.nodes, retained);
        composer.arena.nodes[retained].subcomposed = false;
        let idx = composer.arena.alloc(LayoutNode::default());
        NodeHandle::capture(&composer.arena.nodes, idx)
    };
    assert_eq!(abandoned.resolve(&composer.arena.nodes), None);
    assert_eq!(composer.arena.alloc(LayoutNode::default()), abandoned.index);
    assert_eq!(abandoned.resolve(&composer.arena.nodes), None);
    assert_eq!(existing.resolve(&composer.arena.nodes), Some(retained));
    assert!(composer.arena.nodes[retained].subcomposed);
}

#[test]
fn layout_preparation_visits_each_slot_once() {
    use super::transactions::PREP_VISITS;

    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_restartable_group(root, Modifier::new(), crate::layout::BoxLayout::new());
        for _ in 0..100 {
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new().size(20.0, 10.0));
            ctx.end_node();
        }
        ctx.end_restartable_group();
    });
    let slots = composer.arena_nodes().len();
    assert_eq!(slots, 101);
    let visits = [500.0, 500.0, 400.0].map(|width| {
        PREP_VISITS.set(0);
        composer.layout(Constraints::new(0.0, width, 0.0, 500.0));
        PREP_VISITS.get()
    });
    assert_eq!(visits, [0, 0, 0], "no layout_dirty nodes need clearing");
    // Mark a single child layout_dirty and confirm LayoutTransaction::new clears only that node.
    let root = composer.layout_root_idx().unwrap();
    let child = composer.arena.nodes[root].children[0];
    composer.arena.mark_layout_dirty_at(child);
    PREP_VISITS.set(0);
    // Pass new constraints so layout enters LayoutTransaction::new rather than returning early.
    composer.layout(Constraints::new(0.0, 350.0, 0.0, 500.0));
    assert_eq!(PREP_VISITS.get(), 1, "only the marked node is visited");
}

#[test]
fn arena_feature_tracking_updates_on_add_and_remove() {
    use crate::layout::BringIntoViewRequester;
    let mut composer = Composer::new();
    let show = State::new(true);
    let requester = BringIntoViewRequester::new();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        if show.get() {
            let child = ctx.next_key();
            ctx.start_leaf(
                child,
                Modifier::new()
                    .size(20.0, 10.0)
                    .on_globally_positioned(|_| {})
                    .bring_into_view_requester(&requester),
            );
            ctx.end_node();
        }
        ctx.end_node();
    });
    assert_eq!(composer.arena.position_callback_nodes.len(), 1);
    assert_eq!(composer.arena.bring_into_view_nodes.len(), 1);
    show.set(false);
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        if show.get() {
            let child = ctx.next_key();
            ctx.start_leaf(
                child,
                Modifier::new()
                    .size(20.0, 10.0)
                    .on_globally_positioned(|_| {})
                    .bring_into_view_requester(&requester),
            );
            ctx.end_node();
        }
        ctx.end_node();
    });
    assert!(composer.arena.position_callback_nodes.is_empty());
    assert!(composer.arena.bring_into_view_nodes.is_empty());
}

#[test]
fn propagate_dirty_up_parents_bubbles_without_full_walk() {
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let mid = ctx.next_key();
        ctx.start_container(mid, Modifier::new(), crate::layout::BoxLayout::new());
        let leaf = ctx.next_key();
        ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
        ctx.end_node();
        ctx.end_node();
        ctx.end_node();
    });
    let bounds = Constraints::new(0.0, 200.0, 0.0, 200.0);
    composer.layout(bounds);
    let root = composer.layout_root_idx().unwrap();
    let mid = composer.arena.nodes[root].children[0];
    let leaf = composer.arena.nodes[mid].children[0];
    assert!(!composer.arena.nodes[root].dirty);
    assert!(!composer.arena.nodes[mid].dirty);
    composer.arena.mark_dirty_at(leaf);
    assert!(composer.propagate_dirty_up_parents(root));
    assert!(composer.arena.nodes[mid].dirty);
    assert!(composer.arena.nodes[root].dirty);
    assert!(composer.arena.dirty_nodes.is_empty());
}

#[test]
fn origin_only_reuses_geometry_and_publishes_positions() {
    use super::transactions::PREP_VISITS;
    use std::sync::Mutex;

    let mut composer = Composer::new();
    let positions = Arc::new(Mutex::new(Vec::new()));
    let captured = positions.clone();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let child = ctx.next_key();
        ctx.start_leaf(
            child,
            Modifier::new()
                .size(20.0, 10.0)
                .on_globally_positioned(move |position| {
                    captured.lock().unwrap().push(position.rect());
                }),
        );
        ctx.end_node();
        ctx.end_node();
    });
    let bounds = Constraints::new(0.0, 500.0, 0.0, 500.0);
    composer.layout(bounds);
    let root = composer.layout_root_idx().unwrap();
    let child = composer.arena.nodes[root].children[0];
    let identity = composer.arena.nodes[child].id;
    let size = composer.arena.nodes[child].measured_size;
    let position = composer.arena.nodes[child].position;
    let index = composer.prev_node_by_key.clone();
    PREP_VISITS.set(0);
    composer.screen_origin = (40.0, 25.0);
    composer.layout(bounds);

    assert_eq!(
        PREP_VISITS.get(),
        0,
        "origin-only changes need no layout snapshot"
    );
    assert_eq!(composer.prev_node_by_key, index);
    assert_eq!(composer.arena.nodes[child].id, identity);
    assert_eq!(composer.arena.nodes[child].measured_size, size);
    assert_eq!(composer.arena.nodes[child].position, position);
    assert_eq!(
        *positions.lock().unwrap(),
        vec![(0.0, 0.0, 20.0, 10.0), (40.0, 25.0, 20.0, 10.0)]
    );
}

#[test]
fn a_root_direction_change_is_not_a_layout_cache_hit() {
    use crate::layout::{LayoutDirection, RowLayout};

    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), RowLayout::new());
        for _ in 0..2 {
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new().size(20.0, 10.0));
            ctx.end_node();
        }
        ctx.end_node();
    });
    let bounds = Constraints::new(0.0, 500.0, 0.0, 500.0);
    composer.layout(bounds);
    let root = composer.layout_root_idx().unwrap();
    let first = composer.arena.nodes[root].children[0];
    assert_eq!(composer.arena.nodes[first].position.x, 0.0);

    let expected_size = composer.arena.nodes[root].measured_size;
    // Sentinel size: only an actual re-measure overwrites this back to `expected_size`
    // (RowLayout stores its own direction field, so node position alone does not flip here).
    composer.arena.nodes[root].measured_size = crate::prelude::Size::new(999.0, 999.0);
    // The cache key is the only guard when a direction moves without a dirty flag (materialize
    // normally marks the slot dirty; this test removes that help to exercise the guard itself).
    composer.arena.nodes[root].layout_direction = LayoutDirection::Rtl;
    let _ = first;
    composer.layout(bounds);

    assert_eq!(
        composer.arena.nodes[root].measured_size,
        expected_size,
        "a root direction change must not reuse the cached tree"
    );
    assert_eq!(
        composer.arena.nodes[root].cached_layout_direction,
        Some(LayoutDirection::Rtl)
    );
}
#[test]
fn origin_change_with_pending_measurement_uses_the_normal_path() {
    use super::transactions::PREP_VISITS;

    let mut composer = Composer::new();
    let width = State::new(20.0f32);
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let child = ctx.next_key();
        ctx.start_leaf(child, Modifier::new().width(&width).height(10.0));
        ctx.end_node();
        ctx.end_node();
    });
    let bounds = Constraints::new(0.0, 500.0, 0.0, 500.0);
    composer.layout(bounds);
    let root = composer.layout_root_idx().unwrap();
    let child = composer.arena.nodes[root].children[0];
    assert_eq!(composer.arena.nodes[child].measured_size.width, 20.0);
    width.set(35.0);
    composer.screen_origin = (5.0, 7.0);
    PREP_VISITS.set(0);
    composer.layout(bounds);
    assert_eq!(composer.arena.nodes[child].measured_size.width, 35.0);
    assert_eq!(PREP_VISITS.get(), 0, "layout_dirty propagates via consume_layout_pending, not prep scan");
    assert_eq!(composer.arena.nodes[child].measured_size.width, 35.0);
}

#[test]
fn origin_change_with_pending_bring_into_view_uses_the_normal_path() {
    use super::transactions::PREP_VISITS;
    use crate::layout::BringIntoViewRequester;

    let mut composer = Composer::new();
    let requester = BringIntoViewRequester::new();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(
            root,
            Modifier::new()
                .size(100.0, 100.0)
                .vertical_scroll(crate::modifier::ScrollState::new()),
            crate::layout::BoxLayout::new(),
        );
        let child = ctx.next_key();
        ctx.start_leaf(
            child,
            Modifier::new()
                .size(100.0, 300.0)
                .bring_into_view_requester(&requester),
        );
        ctx.end_node();
        ctx.end_node();
    });
    let bounds = Constraints::new(0.0, 500.0, 0.0, 500.0);
    composer.layout(bounds);
    requester.bring_into_view();
    assert!(requester.has_pending_requests());
    composer.screen_origin = (5.0, 7.0);
    PREP_VISITS.set(0);
    composer.layout(bounds);
    assert_eq!(PREP_VISITS.get(), 0);
    assert!(!requester.has_pending_requests());
}

#[test]
fn origin_callback_can_schedule_a_later_measurement() {
    use super::transactions::PREP_VISITS;

    let mut composer = Composer::new();
    let width = State::new(20.0f32);
    let callback_width = width.clone();
    composer.compose(|ctx| {
        let root = ctx.next_key();
        ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
        let child = ctx.next_key();
        ctx.start_leaf(
            child,
            Modifier::new()
                .width(&width)
                .height(10.0)
                .on_globally_positioned(move |p| {
                    if p.x > 0.0 {
                        callback_width.set(30.0);
                    }
                }),
        );
        ctx.end_node();
        ctx.end_node();
    });
    let bounds = Constraints::new(0.0, 500.0, 0.0, 500.0);
    composer.layout(bounds);
    let root = composer.layout_root_idx().unwrap();
    let child = composer.arena.nodes[root].children[0];
    composer.screen_origin = (5.0, 0.0);
    composer.layout(bounds);
    assert_eq!(composer.arena.nodes[child].measured_size.width, 20.0);
    PREP_VISITS.set(0);
    composer.layout(bounds);
    assert_eq!(PREP_VISITS.get(), 0);
    assert_eq!(composer.arena.nodes[child].measured_size.width, 30.0);
}

#[test]
fn layout_preparation_resets_marks_and_rolls_back_both_scroll_limits() {
    use super::transactions::LayoutTransaction;
    use crate::modifier::ScrollState;

    let mut composer = Composer::new();
    let vertical = ScrollState::new();
    let horizontal = ScrollState::new();
    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(
            key,
            Modifier::new()
                .vertical_scroll(vertical.clone())
                .horizontal_scroll(horizontal.clone()),
        );
        ctx.end_node();
    });
    vertical.fling_limit.set(50.0);
    horizontal.fling_limit.set(80.0);
    let root = composer.layout_root_idx().unwrap();
    composer.arena.mark_layout_dirty_at(root);
    {
        let _uncommitted = LayoutTransaction::new(&mut composer);
        assert!(!composer.layout_root().unwrap().layout_dirty);
        // Scroll-limit writers record their pre-image before changing the state; rollback replays
        // those entries silently instead of copying every scroll state at pass start.
        crate::runtime::composer::record_scroll_limit_preimage(&vertical.fling_limit);
        vertical.fling_limit.set(5.0);
        crate::runtime::composer::record_scroll_limit_preimage(&horizontal.fling_limit);
        horizontal.fling_limit.set(8.0);
    }
    assert_eq!(vertical.fling_limit.peek(), 50.0);
    assert_eq!(horizontal.fling_limit.peek(), 80.0);
    assert!(composer.layout_root().unwrap().dirty);
}

/// A frame that changed nothing must not measure the tree again: the geometry from the last pass
/// is still valid, and a paint-only frame (the caret blink writes a draw-layer value) was paying
/// the whole measure walk for a frame it did not need.
#[test]
fn an_unchanged_frame_does_not_measure_the_tree_again() {
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    let mut composer = Composer::new();
    // Placements are counted, not measure-lambda calls: a walk that re-runs placement but finds every
    // node clean is exactly the work this fast path removes.
    let placed = Arc::new(AtomicUsize::new(0));
    let counter = placed.clone();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(
            key,
            Modifier::new()
                .size(20.0, 10.0)
                .on_globally_positioned(move |_position| {
                    counter.fetch_add(1, AtomicOrdering::Relaxed);
                }),
        );
        ctx.end_node();
    });
    composer.layout(constraints);
    let first = placed.load(AtomicOrdering::Relaxed);
    assert!(first > 0, "the first pass must place (counted {first})");

    composer.layout(constraints);
    assert_eq!(
        placed.load(AtomicOrdering::Relaxed),
        first,
        "an unchanged frame must reuse the last pass instead of walking it again"
    );

    // A window-origin move re-runs position callbacks, so it is still a layout.
    composer.screen_origin = (5.0, 5.0);
    composer.layout(constraints);
    assert!(
        placed.load(AtomicOrdering::Relaxed) > first,
        "an origin move must place again"
    );
}

/// A panic while measuring must roll back subscriptions learned by that layout frame.
#[test]
fn test_layout_dependency_panic_rolls_back_new_subscription() {
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    let mut composer = Composer::new();
    let stable = State::new(10.0f32);
    let panic_state = State::new(20.0f32);
    let should_panic = Arc::new(AtomicBool::new(true));
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().width(&stable).height(10.0));
        ctx.end_node();
    });
    composer.layout(constraints);
    let stable_id = stable.signal_id();
    let stable_key = *composer
        .layout_deps
        .get(&stable_id)
        .unwrap()
        .iter()
        .next()
        .unwrap();

    let panic_signal = panic_state.clone();
    let panic_flag = should_panic.clone();
    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(
            key,
            Modifier::new()
                .width(move || {
                    let _ = panic_signal.get();
                    if panic_flag.load(AtomicOrdering::Relaxed) {
                        panic!("layout dependency panic");
                    }
                    20.0
                })
                .height(10.0),
        );
        ctx.end_node();
    });
    stable.as_raw().set_animating(11.0);
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| composer.layout(constraints)));
    assert!(result.is_err());

    assert!(
        composer
            .layout_deps
            .get(&stable_id)
            .is_some_and(|keys| keys.contains(&stable_key)),
        "panic must preserve the last committed layout graph"
    );
    assert!(
        !composer
            .layout_signal_handles
            .contains_key(&panic_state.signal_id()),
        "panic-only signal handle must not survive the failed layout"
    );
    assert!(
        !composer.layout_deps.contains_key(&panic_state.signal_id()),
        "panic-only signal must not remain subscribed"
    );
    assert!(
        !composer
            .layout_slot_reads
            .values()
            .any(|reads| reads.contains(&panic_state.signal_id())),
        "the forward layout-read map must roll back to the entries the frame started with"
    );
    assert!(
        composer.layout_slot_reads_undo.is_empty(),
        "a rolled-back frame must consume its pre-image log"
    );
    assert!(
        composer.pending_states.pending_ids().contains(&stable_id),
        "the consumed layout invalidation must be retained for retry"
    );
    panic_state.as_raw().set_animating(21.0);
    assert!(
        !composer
            .pending_states
            .pending_ids()
            .contains(&panic_state.signal_id()),
        "rolled-back signal must not enqueue Composer"
    );

    should_panic.store(false, AtomicOrdering::Relaxed);
    composer.layout(constraints);
    assert!(
        !composer.has_pending_states(),
        "retry should consume the retained invalidation"
    );
}

/// The rollback oracle from the design document (`Replacing the whole-arena snapshot later`): while
/// the whole-arena snapshot still covers the other categories, the pre-image journal must restore
/// exactly what the snapshot would have for the one category it converted (dependency publication).
///
/// The acceptance row is "Transaction rollback": a panic inside a measure callback after the forward
/// read map was rewritten. Both strategies run in one process; state ids are canonicalised by rank
/// because each run creates its own states.
#[test]
fn journal_rollback_matches_the_snapshot_oracle() {
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    #[derive(Debug, PartialEq, Eq)]
    struct Observed {
        forward: Vec<(u64, Vec<u64>)>,
        reverse: Vec<(u64, Vec<u64>)>,
        handles: Vec<u64>,
        pending: Vec<u64>,
    }

    fn observe(composer: &Composer) -> Observed {
        let mut all: Vec<u64> = Vec::new();
        for reads in composer.layout_slot_reads.values() {
            all.extend(reads.iter().map(|id| id.raw()));
        }
        all.extend(composer.layout_deps.keys().map(|id| id.raw()));
        all.extend(composer.layout_signal_handles.keys().map(|id| id.raw()));
        all.extend(composer.pending_states.pending_ids().iter().map(|id| id.raw()));
        all.sort_unstable();
        all.dedup();
        let rank = |id: StateId| all.binary_search(&id.raw()).unwrap_or_default() as u64;

        let mut forward: Vec<(u64, Vec<u64>)> = composer
            .layout_slot_reads
            .iter()
            .map(|(slot_key, reads)| {
                let mut ranks: Vec<u64> = reads.iter().map(|id| rank(*id)).collect();
                ranks.sort_unstable();
                (*slot_key, ranks)
            })
            .collect();
        forward.sort_unstable();
        let mut reverse: Vec<(u64, Vec<u64>)> = composer
            .layout_deps
            .iter()
            .map(|(state_id, slot_keys)| {
                let mut keys: Vec<u64> = slot_keys.iter().copied().collect();
                keys.sort_unstable();
                (rank(*state_id), keys)
            })
            .collect();
        reverse.sort_unstable();
        let mut handles: Vec<u64> = composer
            .layout_signal_handles
            .keys()
            .map(|id| rank(*id))
            .collect();
        handles.sort_unstable();
        let mut pending: Vec<u64> = composer
            .pending_states
            .pending_ids()
            .iter()
            .map(|id| rank(*id))
            .collect();
        pending.sort_unstable();

        Observed {
            forward,
            reverse,
            handles,
            pending,
        }
    }

    fn run(oracle: bool) -> Observed {
        let mut composer = Composer::new();
        composer.bench_layout_snapshot_clone = oracle;
        let stable = State::new(10.0f32);
        let panic_state = State::new(20.0f32);
        let should_panic = Arc::new(AtomicBool::new(true));
        let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

        composer.compose(|ctx| {
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new().width(&stable).height(10.0));
            ctx.end_node();
        });
        composer.layout(constraints);

        let panic_signal = panic_state.clone();
        let panic_flag = should_panic.clone();
        composer.compose(|ctx| {
            let key = ctx.next_key();
            ctx.start_leaf(
                key,
                Modifier::new()
                    .width(move || {
                        let _ = panic_signal.get();
                        if panic_flag.load(AtomicOrdering::Relaxed) {
                            panic!("layout dependency panic");
                        }
                        20.0
                    })
                    .height(10.0),
            );
            ctx.end_node();
        });
        stable.as_raw().set_animating(11.0);
        let failed = std::panic::catch_unwind(AssertUnwindSafe(|| {
            composer.layout(constraints);
        }));
        assert!(failed.is_err(), "the measure callback must panic");
        assert!(!composer.layout_slot_reads.is_empty());
        observe(&composer)
    }

    let journal = run(false);
    let oracle = run(true);
    assert_eq!(journal.forward.len(), 1, "one slot holds a committed read");
    assert_eq!(
        journal.forward.first().map(|(_, reads)| reads.len()),
        Some(1),
        "the panic-only read must be rolled back"
    );
    assert_eq!(journal.forward, oracle.forward, "forward layout-read map");
    assert_eq!(journal.reverse, oracle.reverse, "reverse layout dependencies");
    assert_eq!(journal.handles, oracle.handles, "live layout signal handles");
    assert_eq!(journal.pending, oracle.pending, "retained pending batch");
}

/// A panic while measuring must leave the reuse index as it was.
///
/// `LayoutTransaction` MOVES `prev_node_by_key` into its snapshot before layout rebuilds it (it used to
/// deep-clone the maps, which cost 149 µs of an idle 800-row layout). The move is only correct because
/// a rollback puts it back — and nothing else in the suite would notice if it did not: the index is
/// read by the NEXT compose's Skip decision and by materialize, where a missing entry does not panic,
/// it silently fails the Skip and rebuilds the subtree. So this checks the index directly, and then
/// the observable consequence, that the next idle compose can still Skip.
#[test]
fn test_layout_panic_restores_reuse_index() {
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let layout_state = State::new(20.0f32);
    let should_panic = Arc::new(AtomicBool::new(false));
    let mut leaf_key = 0u64;

    // The panicking closure is a MEASURE-time width, and it reads a State so the node has a layout
    // dependency — that is what `set_animating` below uses to force a re-measure without recomposing
    // (a leaf whose slot is clean and whose layout is not dirty keeps its cached measurement).
    let build = |composer: &mut Composer,
                 layout_state: &State<f32>,
                 should_panic: &Arc<AtomicBool>,
                 leaf_key: &mut u64| {
        let flag = should_panic.clone();
        let width_state = layout_state.clone();
        composer.compose(|ctx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new())
            {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let leaf = ctx.next_key();
                    *leaf_key = leaf;
                    ctx.start_leaf(
                        leaf,
                        Modifier::new()
                            .width(move || {
                                let value = width_state.get();
                                if flag.load(AtomicOrdering::Relaxed) {
                                    panic!("measure panic");
                                }
                                value
                            })
                            .height(10.0),
                    );
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
    };

    build(&mut composer, &layout_state, &should_panic, &mut leaf_key);
    composer.layout(constraints);
    assert!(
        composer.prev_node_by_key.contains_key(&leaf_key),
        "layout must index the leaf"
    );
    let committed = composer.prev_node_by_key.clone();

    // A DIRECT layout that panics, with no compose in between: compose drains `prev_node_by_key` as it
    // claims nodes, so this is the frame shape in which the index is non-empty when layout takes it.
    should_panic.store(true, AtomicOrdering::Relaxed);
    layout_state.as_raw().set_animating(21.0);
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| composer.layout(constraints)));
    assert!(result.is_err(), "the measure panic must reach the caller");

    // The index layout took is back: the failed frame must not have consumed the previous frame's one.
    assert!(
        composer.prev_node_by_key.contains_key(&leaf_key),
        "rollback must restore the node index the failed layout took"
    );
    assert_eq!(composer.prev_node_by_key, committed);
    assert!(composer.previous_node(leaf_key).is_some());
    assert!(
        composer.arena.root.is_some(),
        "rollback must restore the tree"
    );

    // And the restored cache is USABLE: the retry lays out, and the frame after it Skips the container.
    should_panic.store(false, AtomicOrdering::Relaxed);
    composer.layout(constraints);
    let mut skipped = false;
    composer.compose(|ctx| {
        let key = ctx.next_key();
        match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new()) {
            GroupStatus::Skip => skipped = true,
            GroupStatus::Enter => {}
        }
        ctx.end_restartable_group();
    });
    assert!(
        skipped,
        "the frame after a rolled-back layout must be able to Skip from the restored cache"
    );
}

/// T2 layout invalidation propagation: nodes hit by layout_dirty_keys plus their whole ancestor chain are marked layout_dirty
#[test]
fn test_layout_dirty_propagates_to_ancestors() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<f32>>);

    composer.compose(|ctx| {
        let s = ctx.remember(|| 0.0f32);
        *holder.borrow_mut() = Some(s.clone());
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new().size(&s, 10.0));
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));

    let root_idx = composer.layout_root_idx().unwrap();
    let leaf_idx = composer.arena_nodes()[root_idx].children[0];
    let leaf_key = composer.arena_nodes()[leaf_idx].slot_key;

    // Simulate pending consumption/collection → test apply_layout_dirty directly (bare function: DFS + ancestor propagation)
    composer.layout_dirty_keys.insert(leaf_key);
    let mut nodes = std::mem::take(&mut composer.arena.nodes);
    crate::layout::node::apply_layout_dirty(&mut nodes, root_idx, &composer.layout_dirty_keys);
    assert!(nodes[root_idx].layout_dirty, "祖先（root）应被传播标脏");
    assert!(nodes[leaf_idx].layout_dirty, "命中节点应标脏");
    composer.arena.nodes = nodes;
}

/// T3 animated size only re-measures, no recomposition: a layout-dependent State change → composition does not rerun (clean count) + size updates
#[test]
fn test_layout_dep_remesures_without_recompose() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<f32>>);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let s = ctx.remember(|| 0.0f32);
            *holder.borrow_mut() = Some(s.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new().size(&s, 10.0));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let root_idx = composer.layout_root_idx().unwrap();
    let leaf_idx = composer.arena_nodes()[root_idx].children[0];
    let size1 = composer.arena_nodes()[leaf_idx].measured_size.width;

    // Layout animated value changes (Animating write — animation-advance semantics)
    let s = holder.borrow().clone().unwrap();
    s.as_raw().set_animating(300.0);
    build(&mut composer);
    let root_idx = composer.layout_root_idx().unwrap();
    let leaf_idx = composer.arena_nodes()[root_idx].children[0];
    let size2 = composer.arena_nodes()[leaf_idx].measured_size.width;

    assert!(
        size2 > size1 + 10.0,
        "布局依赖 State 变化应重测：frame1 w={} frame2 w={}",
        size1,
        size2
    );
    // Key assertion: no recomposition — the leaf slot should be Clean (layout_dirty does not trigger composition-level dirty)
    assert_eq!(
        composer.compose_dirty_count, 0,
        "布局动画值变化不应触发组合级 dirty（只重测不重组）——dirty_count={}",
        composer.compose_dirty_count
    );
}

/// T4 constant folding preserves layout dependencies: the folded frame does not re-register → old entries in layout_deps are kept; after notify the node re-measures
#[test]
fn test_layout_dep_survives_const_fold() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<f32>>);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let s = ctx.remember(|| 0.0f32);
            *holder.borrow_mut() = Some(s.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new().size(&s, 10.0));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let sid = holder.borrow().clone().unwrap().signal_id();
    assert!(
        composer.layout_deps.contains_key(&sid),
        "帧1 应注册布局依赖"
    );

    // Frame 2: repeated build without notify — compose fully Skips, measure hits constant folding
    use crate::layout::node::MEASURE_COUNT;
    let m1 = MEASURE_COUNT.with(|c| c.get());
    build(&mut composer);
    let m2 = MEASURE_COUNT.with(|c| c.get());
    assert_eq!(
        m1, m2,
        "折叠帧不应重新 measure（m1={} m2={}——若重测则依赖续期而非折叠保留，T4 语义失效）",
        m1, m2
    );
    assert!(
        composer.layout_deps.contains_key(&sid),
        "常量折叠帧（未重新 measure）应保留旧布局依赖——丢失则布局动画冻结"
    );
    let leaf_key = {
        let root_idx = composer.layout_root_idx().unwrap();
        let leaf_idx = composer.arena_nodes()[root_idx].children[0];
        composer.arena_nodes()[leaf_idx].slot_key
    };
    assert!(
        composer.layout_deps.get(&sid).unwrap().contains(&leaf_key),
        "旧依赖项（state→leaf key）应保留"
    );

    // Frame 3: notify → re-measure and keep the dependency
    let s = holder.borrow().clone().unwrap();
    s.as_raw().set_animating(123.0);
    build(&mut composer);
    let m3 = MEASURE_COUNT.with(|c| c.get());
    assert!(m3 > m2, "notify 后应重新 measure（布局失效生效）");
    assert!(composer.layout_deps.contains_key(&sid), "重测后依赖应续期");
}

/// Cross-Composer subscription (end to end): the overlay's independent Composer reads the main tree's State during composition →
/// after the main tree sets, the overlay Composer's pending queue receives the invalidation → recompose reads the new value.
/// This is the channel through which Popup / overlay content responds to main-tree changes.
#[test]
fn test_overlay_composer_invalidated_by_main_tree_state() {
    let mut main = Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<Vec<String>>>);
    main.compose(|ctx| {
        let items = ctx.remember(|| vec!["a".to_string()]);
        *holder.borrow_mut() = Some(items.clone());
        // Ownerless State only notifies Composer instances that actually read it.
        let _ = items.get();
        let k = ctx.next_key();
        ctx.start_leaf(k, Modifier::new());
        ctx.end_node();
    });
    let items = holder.borrow().clone().unwrap();

    // overlay: an independent Composer; content reads the main tree's State
    let mut ov = Composer::new();
    let seen = std::cell::RefCell::new(None::<usize>);
    {
        let seen_ref = &seen;
        ov.compose(|ctx| {
            *seen_ref.borrow_mut() = Some(items.get().len());
            let k = ctx.next_key();
            ctx.start_leaf(k, Modifier::new());
            ctx.end_node();
        });
    }
    assert_eq!(seen.borrow().as_ref(), Some(&1), "首帧读到初值");

    // Main tree set: both queues should be enqueued (fan-out)
    items.set(vec!["x".into(), "y".into(), "z".into()]);
    assert!(main.has_pending_states());
    assert!(
        ov.has_pending_states(),
        "跨 Composer 读取应建立订阅——否则 overlay 永不更新"
    );

    // overlay recompose: consumes pending, reads the new value, renews the dependency
    let ran = {
        let seen_ref = &seen;
        ov.recompose(|ctx| {
            *seen_ref.borrow_mut() = Some(items.get().len());
            let k = ctx.next_key();
            ctx.start_leaf(k, Modifier::new());
            ctx.end_node();
        })
    };
    assert!(ran, "overlay 应因订阅通知执行重组");
    assert_eq!(seen.borrow().as_ref(), Some(&3));
    assert!(!ov.has_pending_states(), "recompose 后 pending 清空");

    // Set again: the subscription still exists (record_dep re-subscribes during recomposition) → keeps responding
    items.set(Vec::new());
    assert!(ov.has_pending_states(), "重组后依赖续期——持续响应后续变化");
}

/// Compose dependency edges are replaced when an Entered scope stops reading a State.
#[test]
fn test_compose_read_removal_unsubscribes_stale_state() {
    let mut composer = Composer::new();
    let gate = State::new(true);
    let watched = State::new(0i32);
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    if gate.get() {
                        let _ = watched.get();
                    }
                    let leaf_key = ctx.next_key();
                    ctx.start_leaf(leaf_key, Modifier::new());
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(constraints);
    };

    build(&mut composer);
    let watched_id = watched.signal_id();
    assert!(composer.slot_deps.contains_key(&watched_id));

    gate.set(false);
    build(&mut composer);
    assert!(
        !composer.slot_deps.contains_key(&watched_id),
        "旧读取边应被移除"
    );

    watched.set(1);
    assert!(
        !composer.has_pending_states(),
        "移除读取后 State 不应再使 Composer 入队"
    );
}

/// Composer drop removes its queue from every StateSignal it read.
#[test]
fn test_composer_drop_unsubscribes_state_signals() {
    let watched = State::new(0i32);
    let pending = {
        let mut composer = Composer::new();
        let pending = composer.pending_states.clone();
        composer.compose(|ctx| {
            let _ = watched.get();
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new());
            ctx.end_node();
        });
        pending
    };

    watched.set(1);
    assert!(pending.is_empty(), "Composer drop 后不应收到 State 通知");
}

#[test]
fn test_runtime_frame_restores_tls_after_panic_and_nested_drop() {
    let baseline_active = ACTIVE_SLOT_KEY.with(|slot| slot.get());
    let baseline_groups = GROUP_STACK.with(|groups| groups.borrow().clone());
    let baseline_stmts = STMT_STACK.with(|stmts| stmts.borrow().clone());

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _frame = begin_runtime_frame();
        assert_eq!(ACTIVE_SLOT_KEY.with(|slot| slot.get()), 0);
        assert!(GROUP_STACK.with(|groups| groups.borrow().is_empty()));
        assert!(STMT_STACK.with(|stmts| stmts.borrow().is_empty()));
        set_active_slot_key(99);
        GROUP_STACK.with(|groups| groups.borrow_mut().push(99));
        STMT_STACK.with(|stmts| stmts.borrow_mut().push((99, 99)));
        panic!("runtime frame rollback");
    }));
    assert!(result.is_err());
    assert_eq!(ACTIVE_SLOT_KEY.with(|slot| slot.get()), baseline_active);
    assert_eq!(
        GROUP_STACK.with(|groups| groups.borrow().clone()),
        baseline_groups
    );
    assert_eq!(
        STMT_STACK.with(|stmts| stmts.borrow().clone()),
        baseline_stmts
    );

    let outer = begin_runtime_frame();
    set_active_slot_key(21);
    GROUP_STACK.with(|groups| groups.borrow_mut().push(21));
    STMT_STACK.with(|stmts| stmts.borrow_mut().push((21, 21)));
    {
        let _inner = begin_runtime_frame();
        set_active_slot_key(22);
        GROUP_STACK.with(|groups| groups.borrow_mut().push(22));
        STMT_STACK.with(|stmts| stmts.borrow_mut().push((22, 22)));
    }
    assert_eq!(ACTIVE_SLOT_KEY.with(|slot| slot.get()), 21);
    assert_eq!(GROUP_STACK.with(|groups| groups.borrow().clone()), vec![21]);
    assert_eq!(
        STMT_STACK.with(|stmts| stmts.borrow().clone()),
        vec![(21, 21)]
    );
    drop(outer);
    assert_eq!(ACTIVE_SLOT_KEY.with(|slot| slot.get()), baseline_active);
    assert_eq!(
        GROUP_STACK.with(|groups| groups.borrow().clone()),
        baseline_groups
    );
    assert_eq!(
        STMT_STACK.with(|stmts| stmts.borrow().clone()),
        baseline_stmts
    );
}

#[test]
fn test_nested_composer_compose_preserves_outer_dependencies() {
    let outer_state = State::new(1i32);
    let inner_state = State::new(2i32);
    let mut outer = Composer::new();
    let mut inner = Composer::new();

    outer.compose(|_ctx| {
        assert_eq!(outer_state.get(), 1);
        inner.compose(|_ctx| {
            assert_eq!(inner_state.get(), 2);
        });
        assert_eq!(outer_state.get(), 1);
    });

    assert!(outer.slot_deps.contains_key(&outer_state.signal_id()));
    assert!(!outer.slot_deps.contains_key(&inner_state.signal_id()));
    assert!(inner.slot_deps.contains_key(&inner_state.signal_id()));
    assert!(!inner.slot_deps.contains_key(&outer_state.signal_id()));

    outer_state.set(3);
    assert!(outer.has_pending_states());
    assert!(!inner.has_pending_states());
    inner_state.set(4);
    assert!(inner.has_pending_states());
}

/// Layout-only invalidation can be consumed directly by layout() without compose().
#[test]
fn test_layout_only_pending_consumed_without_recompose() {
    let mut composer = Composer::new();
    let size = State::new(10.0f32);
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().size(&size, 10.0));
        ctx.end_node();
    });
    composer.layout(constraints);
    let root = composer.layout_root_idx().unwrap();
    let before = composer.arena_nodes()[root].measured_size.width;

    size.as_raw().set_animating(300.0);
    assert!(composer.has_pending_states());
    composer.layout(constraints);
    let root = composer.layout_root_idx().unwrap();
    let after = composer.arena_nodes()[root].measured_size.width;
    assert!(
        after > before + 10.0,
        "layout-only State 应直接触发重测：{} -> {}",
        before,
        after
    );
    assert!(!composer.has_pending_states());
}

/// A State read by both composition and layout must remain queued for compose
/// after layout-only classification marks its layout path dirty.
#[test]
fn test_mixed_compose_layout_pending_reaches_recompose() {
    let mut composer = Composer::new();
    let size = State::new(10.0f32);
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

    composer.compose(|ctx| {
        assert_eq!(size.get(), 10.0);
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().size(&size, 10.0));
        ctx.end_node();
    });
    composer.layout(constraints);
    let root = composer.layout_root_idx().unwrap();
    let before = composer.arena_nodes()[root].measured_size.width;

    size.as_raw().set_animating(300.0);
    assert!(composer.has_pending_states());
    assert!(composer.recompose(|ctx| {
        assert_eq!(size.get(), 300.0);
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new().size(&size, 10.0));
        ctx.end_node();
    }));
    assert!(
        !composer.has_pending_states(),
        "mixed invalidation should be consumed by recompose"
    );

    composer.layout(constraints);
    let root = composer.layout_root_idx().unwrap();
    let after = composer.arena_nodes()[root].measured_size.width;
    assert!(
        after > before + 10.0,
        "mixed State should still drive layout: {before} -> {after}"
    );
}

/// Scroll offsets are paint-only: `render_pass1` and `semantics_tree` read `state.offset`
/// directly at paint/export time, so plain scrolling must not dirty composition scopes
/// (which added 1.5-1.9 ms in release on `date_picker_demo` and prevented hitting 300 Hz).
/// Components that need offset in composition (`LazyList`, `Scrollbar`) read it in `build`.
#[test]
fn plain_scroll_offset_stays_paint_only_and_wakes_redraw() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::modifier::ScrollState>);

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let ss = ctx.remember(|| crate::modifier::ScrollState::new()).get();
            *holder.borrow_mut() = Some(ss.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new().vertical_scroll(ss.clone()));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer);
    let sid = holder.borrow().as_ref().unwrap().offset.signal_id();
    assert!(
        !composer.slot_deps.contains_key(&sid),
        "plain scroll modifier must not register a compose-phase dependency"
    );

    let _ = crate::runtime::state::take_paint_redraw();
    holder.borrow().as_ref().unwrap().scroll_to(50.0, 200.0);
    assert!(
        crate::runtime::state::take_paint_redraw(),
        "programmatic scroll_to must request a paint-only redraw"
    );
    build(&mut composer);
    assert!(
        composer.compose_dirty_count == 0,
        "scroll offset change must not dirty composition slots (dirty_count={})",
        composer.compose_dirty_count
    );
}

/// A panic from late node cleanup must restore the last committed dependency graph.
/// This is narrower than a SlotTable transaction: only dependency maps and signal
/// subscriptions are rolled back here.
#[test]
fn test_compose_late_cleanup_panic_restores_dependency_graph() {
    let mut composer = Composer::new();
    let committed = State::new(1i32);
    let failed = State::new(2i32);
    let committed_for_remove = committed.clone();

    composer.compose(|ctx| {
        let _ = committed.get();
        ctx.start_leaf_with_remove(
            1,
            Modifier::new(),
            Box::new(move || {
                committed_for_remove.as_raw().set_animating(3);
                panic!("late compose cleanup panic");
            }),
        );
        ctx.end_node();
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));
    assert!(composer.slot_deps.contains_key(&committed.signal_id()));

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        composer.compose(|ctx| {
            let _ = failed.get();
            ctx.start_leaf(2, Modifier::new());
            ctx.end_node();
        });
    }));
    assert!(result.is_err(), "late cleanup should panic");
    assert!(
        composer.slot_deps.contains_key(&committed.signal_id()),
        "panic must restore the committed compose dependency"
    );
    assert!(
        !composer.slot_deps.contains_key(&failed.signal_id()),
        "failed compose dependency must not remain committed"
    );
    assert!(
        !composer.has_pending_states(),
        "failed-frame notifications must be removed during dependency rollback"
    );

    committed.as_raw().set_animating(4);
    assert!(
        composer.has_pending_states(),
        "restored signal must remain subscribed"
    );
    composer.pending_states.drain();
    failed.as_raw().set_animating(4);
    assert!(
        !composer.has_pending_states(),
        "failed signal must be unsubscribed after rollback"
    );
}

/// Crash-boundary (P3-3) precondition verification: after a content panic (caught by catch_unwind),
/// restoring normal content the next frame should self-heal — the slot table / dependency buffers (DEP_MODE residue cleared by begin)
/// rebuild from the half-state, leaving no garbage.
#[test]
fn test_compose_runtime_snapshot_restores_key_context_after_panic() {
    let mut composer = Composer::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        composer.compose(|ctx| {
            ctx.key("failed-key", |ctx| {
                let _ = ctx.next_key();
                panic!("runtime snapshot panic");
            });
        });
    }));
    assert!(result.is_err());
    assert!(composer.scope_source_stack.is_empty());
    assert!(composer.key_override_stack.is_empty());
    assert!(composer.slot_table.path.is_empty());
    assert!(composer.slot_table.child_counters.len() == 1);

    composer.compose(|ctx| {
        let key = ctx.key("recovered-key", |ctx| ctx.next_key());
        ctx.start_leaf(key, Modifier::new());
        ctx.end_node();
    });
    assert!(
        composer.layout_root_idx().is_some(),
        "next compose should rebuild after rollback"
    );
}

#[test]
fn test_compose_panic_recovers_next_frame() {
    let mut composer = Composer::new();
    let should_panic = std::cell::Cell::new(true);

    let content = |ctx: &mut ComposeCtx| {
        if should_panic.get() {
            panic!("模拟用户 content panic");
        }
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new());
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    };

    // Frame 1: panic (caught by the outer catch_unwind — here we directly verify the panic does happen)
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        composer.compose(content);
    }));
    assert!(r.is_err(), "帧1 应 panic（模拟渲染路径崩溃边界触发）");

    // Frame 2: restore normal content → self-heal
    should_panic.set(false);
    composer.compose(content);
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));
    assert!(
        composer.layout_root_idx().is_some(),
        "panic 后下帧应自愈（树重建）"
    );
    let root_idx = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[root_idx].children.len(),
        1,
        "自愈后结构正确"
    );
}

/// The batch boundary, clause 1: a write during a compose PASS is not acted on by that pass, and is
/// not lost either — the next pass re-enters the group that reads it.
///
/// The existing test above proves the notification stays queued. This one proves the other half, which
/// is the one a user can see: the queued notification still DRIVES a recomposition, on the next pass.
#[test]
fn test_a_write_during_content_recomposes_the_next_pass() {
    let mut composer = Composer::new();
    let state = State::new(0i32);
    let runs = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let write_once = std::cell::Cell::new(true);

    let mut pass = |composer: &mut Composer, write: bool| {
        let runs = runs.clone();
        let state = state.clone();
        let write = write && write_once.replace(false);
        composer.compose(move |ctx| {
            let value = state.get();
            runs.set(runs.get() + 1);
            if write {
                // A write during content — a user callback, or a task completing on another thread.
                state.as_raw().set_animating(value + 1);
            }
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new());
            ctx.end_node();
        });
    };

    pass(&mut composer, true);
    assert_eq!(runs.get(), 1, "the writing pass runs the group once");
    assert!(
        composer.has_pending_states(),
        "a write during content must remain queued, not be consumed by the pass that made it"
    );

    // The next pass sees the queued notification and re-enters the group.
    let runs_next = runs.clone();
    let state_next = state.clone();
    assert!(composer.recompose(move |ctx| {
        let value = state_next.get();
        runs_next.set(runs_next.get() + 1);
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new());
        ctx.end_node();
        let _ = value;
    }));
    assert_eq!(
        runs.get(),
        2,
        "the next pass re-enters the group — the notification was not lost"
    );
    assert!(
        !composer.has_pending_states(),
        "and the next pass consumes it"
    );
}

/// The batch boundary, clause 2: a write DURING MEASURE is not consumed by the layout pass that
/// produced it — the layout pass drains before it measures.
///
/// This is the clause that keeps a frame from acting on its own output: a measure callback that writes
/// a state (an animation tick, a scroll correction) must not extend the layout it is already inside.
///
/// The write has to be provoked by forcing a re-measure, and that is the whole difficulty of this test:
/// with unchanged constraints every node FOLDS (returns its cached size without running its closure), so
/// a first version of this test asserted on a frame where the callback never ran at all. The measured
/// value is asserted too — "something is pending" is not evidence that the write happened.
#[test]
fn test_a_write_during_measure_is_next_layout_batch() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    // A constraint that differs by one pixel invalidates every node's fold, so this frame really
    // measures (the same trick `layout_forced` uses in the bench).
    let forced = crate::layout::constraints::Constraints::new(0.0, 501.0, 0.0, 500.0);
    // `width_source` is read during measure (a layout dependency); `written_by_measure` is written by
    // that same measure callback, and has a layout dependency of its own through a second node.
    let width_source = State::new(20.0f32);
    let written_by_measure = State::new(0.0f32);
    // `AtomicBool` rather than `Cell`: a measure closure has to be `Send`.
    let write_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

    let width_flag = write_flag.clone();
    let written = written_by_measure.clone();
    let width_for_measure = width_source.clone();
    let measure_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_for_closure = measure_calls.clone();
    // Both leaves go inside ONE container: at the top level each desc overwrites `arena.root`, so a
    // second top-level node is materialized but never measured (its callbacks never run). A first
    // version of this test had the two leaves at top level and asserted on a closure that never ran.
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        ctx.start_container(root_key, Modifier::new(), crate::layout::BoxLayout::new());
        let key = ctx.next_key();
        let effect = written.clone();
        let flag = width_flag.clone();
        let calls = calls_for_closure.clone();
        ctx.start_leaf(
            key,
            Modifier::new()
                .width(move || {
                    calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let w = width_for_measure.get();
                    if flag.load(std::sync::atomic::Ordering::Relaxed) {
                        effect.as_raw().set_animating(w + 1.0);
                    }
                    w
                })
                .height(10.0),
        );
        ctx.end_node();
        // A second node reads the written state during measure, giving it a layout dependency.
        let read_key = ctx.next_key();
        let source = written_by_measure.clone();
        ctx.start_leaf(
            read_key,
            Modifier::new()
                .width(move || source.get().max(1.0))
                .height(10.0),
        );
        ctx.end_node();
        ctx.end_node();
    });
    composer.layout(constraints);
    let written_id = written_by_measure.signal_id();
    assert!(
        composer.layout_deps.contains_key(&written_id),
        "precondition: the written state must have a layout dependency, or the tail drop would eat it"
    );

    // Frame 2: the write happens during this frame's measure.
    write_flag.store(true, std::sync::atomic::Ordering::Relaxed);
    let source_a = width_source.clone();
    let source_b = written_by_measure.clone();
    let calls_frame2 = measure_calls.clone();
    let write_flag_frame2 = write_flag.clone();
    let effect_frame2 = written_by_measure.clone();
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        ctx.start_container(root_key, Modifier::new(), crate::layout::BoxLayout::new());
        let key = ctx.next_key();
        let calls = calls_frame2.clone();
        let flag = write_flag_frame2.clone();
        let effect = effect_frame2.clone();
        ctx.start_leaf(
            key,
            Modifier::new()
                .width(move || {
                    calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let w = source_a.get();
                    if flag.load(std::sync::atomic::Ordering::Relaxed) {
                        effect.as_raw().set_animating(w + 1.0);
                    }
                    w
                })
                .height(10.0),
        );
        ctx.end_node();
        let read_key = ctx.next_key();
        ctx.start_leaf(
            read_key,
            Modifier::new()
                .width(move || source_b.get().max(1.0))
                .height(10.0),
        );
        ctx.end_node();
        ctx.end_node();
    });
    composer.layout(forced);
    assert_eq!(
        measure_calls.load(std::sync::atomic::Ordering::Relaxed),
        2,
        "the measure closure must have run once per layout pass (a fold would skip it)"
    );
    assert_eq!(
        written_by_measure.get(),
        21.0,
        "precondition: the measure callback ran and wrote (without a forced re-measure everything \
         folds and the write never happens)"
    );
    assert!(
        composer.has_pending_states(),
        "a write during measure must remain queued for the next batch, not extend this layout"
    );
    assert_eq!(
        composer.pending_state_count(),
        1,
        "and it must be queued exactly once"
    );

    // And the next layout pass consumes it.
    write_flag.store(false, std::sync::atomic::Ordering::Relaxed);
    composer.layout(forced);
    assert!(
        !composer.has_pending_states(),
        "the next layout pass consumes the queued write"
    );
}

/// The batch boundary, clause 3: it is per PHASE, not per frame — a LAYOUT-ONLY write made during
/// compose IS consumed by that same frame's layout, because layout has not measured yet.
///
/// This is deliberate (`consume_layout_pending` runs at the top of layout precisely so a layout-only
/// state does not need a whole extra frame), and it is the asymmetry that makes "only the next batch"
/// the wrong way to state the rule: what is guaranteed is that a phase never consumes what was
/// enqueued while it was running.
///
/// The write has to happen on a state that ALREADY has a subscriber, which is why this test runs a
/// quiet frame first: a notification reaches the queue only through a subscription, so a write to a
/// state nobody has read yet enqueues nothing at all (there is no one to notify — the value is simply
/// read fresh by the layout that follows). A first version of this test wrote on the very first frame
/// and asserted the write was queued; it was not, and not because anything consumed it.
#[test]
fn test_a_layout_only_write_during_compose_is_consumed_by_that_frames_layout() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let width = State::new(20.0f32);

    // The state is read only during measure → a layout-only dependency.
    let build = |composer: &mut Composer, write: Option<f32>| {
        let w = width.clone();
        let write_target = width.clone();
        composer.compose(move |ctx| {
            let root_key = ctx.next_key();
            ctx.start_container(root_key, Modifier::new(), crate::layout::BoxLayout::new());
            let leaf_key = ctx.next_key();
            ctx.start_leaf(
                leaf_key,
                Modifier::new().width(move || w.get()).height(10.0),
            );
            ctx.end_node();
            ctx.end_node();
            if let Some(value) = write {
                // A write from inside content, now that the state has a subscriber.
                write_target.set(value);
            }
        });
    };

    // Frame 1 (quiet): subscribe the composer to `width` through the measure that reads it.
    build(&mut composer, None);
    composer.layout(constraints);
    assert!(
        !composer.has_pending_states(),
        "precondition: a quiet frame leaves nothing queued"
    );

    // Frame 2: write it from content.
    build(&mut composer, Some(99.0));
    assert!(
        composer.has_pending_states(),
        "a layout-only write during compose is queued (compose does not consume it)"
    );
    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    composer.layout(constraints);
    let measured = composer.arena_nodes()[leaf].measured_size.width;
    assert_eq!(
        measured, 99.0,
        "the same frame's layout consumed the layout-only write and measured the NEW value — \
         layout runs after compose, so there is nothing stale to protect"
    );
    assert!(
        !composer.has_pending_states(),
        "and the layout pass consumed it"
    );
}

/// Two top-level nodes in one compose: only ONE of them becomes the tree's root.
///
/// `materialize_node` assigns `arena.root = Some(index)` for every desc whose parent is `None`, so a
/// second top-level desc silently REPLACES the first as the root — the first is materialized into the
/// arena and then never measured, never painted, and never collected by the layout maps. A real
/// application never hits this (the root comes from `app_root!`/`run_app!`, one container), but a
/// hand-written test or an overlay composer can, and the symptom is a node whose callbacks never run:
/// this was found by a boundary test whose measure closure never fired.
///
/// The behaviour is pinned rather than changed: making the root a synthetic container would move every
/// node's index and id, which the node-reuse, shared-element and semantics paths all index by. What
/// this test buys is that the next person meets the rule in a test name instead of in a mystery.
#[test]
fn test_only_one_top_level_node_becomes_the_root() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    composer.compose(|ctx| {
        let first = ctx.next_key();
        ctx.start_leaf(first, Modifier::new().size(10.0, 10.0));
        ctx.end_node();
        let second = ctx.next_key();
        ctx.start_leaf(second, Modifier::new().size(20.0, 20.0));
        ctx.end_node();
    });
    composer.layout(constraints);

    let root = composer.layout_root_idx().expect("a root");
    let nodes = composer.arena_nodes();
    assert_eq!(nodes.len(), 2, "both nodes were materialized");
    assert_eq!(
        nodes[root].measured_size.width, 20.0,
        "the LAST top-level desc is the root (the second leaf here)"
    );
    assert_eq!(
        composer.prev_node_by_key.len(),
        1,
        "and the first leaf is not in the layout index either — it is unreachable from the root"
    );
}

/// A notification generated after compose drains its batch remains queued for the
/// next batch instead of being consumed by the current frame.
#[test]
fn test_compose_notification_during_frame_is_next_batch() {
    let mut composer = Composer::new();
    let state = State::new(0i32);
    let notify_once = std::cell::Cell::new(true);

    composer.compose(|_ctx| {
        let _ = state.get();
        if notify_once.replace(false) {
            state.as_raw().set_animating(1);
        }
    });

    assert!(
        composer.has_pending_states(),
        "in-frame notification must remain pending"
    );
    assert!(composer.recompose(|_ctx| {
        let _ = state.get();
    }));
    assert!(
        !composer.has_pending_states(),
        "the next batch should consume the notification"
    );
}

/// A State read at the very root of a composer's content — no scope, no node — must still
/// subscribe: the read registers against the root fallback key.
#[test]
fn test_root_level_read_subscribes_the_composer() {
    let mut composer = Composer::new();
    let state = State::new(0i32);
    composer.compose(|_ctx| {
        let _ = state.get();
    });
    state.set(1);
    assert!(
        composer.has_pending_states(),
        "a root read must leave the composer subscribed"
    );
}

/// A panic after compose consumes its pending batch must restore that batch for
/// a retry; this guard does not attempt the larger SlotTable transaction.
#[test]
fn test_compose_pending_batch_restored_after_panic() {
    use std::panic::AssertUnwindSafe;

    let mut composer = Composer::new();
    let state = State::new(0i32);
    composer.compose(|_ctx| {
        let _ = state.get();
    });
    state.as_raw().set_animating(1);
    let state_id = state.signal_id();
    assert!(composer.pending_states.pending_ids().contains(&state_id));

    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        composer.compose(|_ctx| {
            let _ = state.get();
            panic!("compose batch panic");
        });
    }));
    assert!(result.is_err());
    assert!(
        composer.pending_states.pending_ids().contains(&state_id),
        "panic must restore the consumed compose batch"
    );

    assert!(composer.recompose(|_ctx| {
        let _ = state.get();
    }));
    assert!(
        !composer.has_pending_states(),
        "retry should consume the restored batch"
    );
}

/// Combined scenario: after a drain, notifications arriving within the frame and the already-consumed batch are both preserved on panic recovery —
/// the consumed IDs are restored (deduplicated), new notifications stay in the queue waiting for the next batch (nothing lost, nothing duplicated).
#[test]
fn test_panic_restore_keeps_both_consumed_batch_and_in_frame_notification() {
    use std::panic::AssertUnwindSafe;

    let mut composer = Composer::new();
    let state_a = State::new(0i32);
    let state_b = State::new(0i32);
    // Set up dependencies: state_a and state_b are both read by compose
    composer.compose(|_ctx| {
        let _ = state_a.get();
        let _ = state_b.get();
    });

    // Before entering the next frame: activate both states
    state_a.as_raw().set_animating(1);
    state_b.as_raw().set_animating(1);
    let id_a = state_a.signal_id();
    let id_b = state_b.signal_id();
    let pending = composer.pending_states.pending_ids();
    assert!(pending.contains(&id_a) && pending.contains(&id_b));

    // Within the frame: drain consumes id_a (assuming id_a is consumed first), then a new notification id_b arrives in the frame;
    // panic at the end of the frame → Drop restores the consumed id_a while id_b stays in the queue
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        composer.compose(|_ctx| {
            let _ = state_a.get();
            let _ = state_b.get();
            // Simulate an in-frame new notification: set state_b after the drain, before the panic
            // (a real in-frame set is triggered by a user callback; here we simulate directly)
            if std::cell::Cell::new(true).take() {
                state_b.as_raw().set_animating(2);
            }
            panic!("compose panic after in-frame notification");
        });
    }));
    assert!(result.is_err());

    // After recovery: id_a (the consumed batch) is restored, id_b (the in-frame new notification) is kept —
    // both are in the queue (one entry each after dedup)
    let recovered = composer.pending_states.pending_ids();
    assert!(recovered.contains(&id_a), "consumed batch must be restored");
    assert!(
        recovered.contains(&id_b),
        "in-frame notification must remain queued"
    );
    assert_eq!(
        recovered.iter().filter(|&&id| id == id_a).count(),
        1,
        "restore must not duplicate restored IDs"
    );
}

/// Helper: checks the Slot tree depth-first for any leftover desc (an artifact of a panicked frame). The test below is its only
/// caller, so the lib build cannot see the use.
#[allow(dead_code)]
fn slot_tree_has_residual_desc(slot: &Slot) -> bool {
    if slot.desc.is_some() {
        return true;
    }
    slot.children.iter().any(slot_tree_has_residual_desc)
}

/// A panic after a slot wrote its desc (Enter path) but before collect_desc_tree
/// must not let the residual desc leak into the next compose frame: reset() at the
/// start of compose discards unconsumed descs, so a Clean-reused slot cannot be
/// materialized from a stale desc.
#[test]
fn test_panic_residual_desc_cleared_by_next_compose_reset() {
    use std::panic::AssertUnwindSafe;

    let mut composer = Composer::new();

    // Frame 1: start_restartable_group writes desc on the Enter path, then panics (simulating the render-path crash boundary)
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                    panic!("panic after desc write");
                }
            }
            ctx.end_restartable_group();
        });
    }));
    assert!(result.is_err(), "frame 1 must panic");

    // With SlotTable rollback, the uncommitted slot and its desc are removed immediately on unwind.
    assert!(
        !slot_tree_has_residual_desc(&composer.slot_table.root_slot),
        "rollback must leave no residual desc on the slot tree after panic"
    );

    // Frame 2: composes cleanly from the rolled-back slot tree.
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new());
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });

    // After a successful frame ends, all descs have been consumed by collect_desc_tree.
    assert!(
        !slot_tree_has_residual_desc(&composer.slot_table.root_slot),
        "no residual desc may remain after a successful frame"
    );
    assert!(composer.layout_root_idx().is_some(), "frame 2 must materialize cleanly");
}

/// A notification for a read removed during compose must not leave a stale
/// pending ID that keeps the Composer awake forever.
#[test]
fn test_removed_read_notification_during_compose_is_dropped() {
    let mut composer = Composer::new();
    let watched = State::new(0i32);
    let trigger = State::new(false);

    composer.compose(|_ctx| {
        let _ = watched.get();
        let _ = trigger.get();
    });

    trigger.as_raw().set_animating(true);
    composer.compose(|_ctx| {
        let _ = trigger.get();
        watched.as_raw().set_animating(1);
    });

    assert!(
        !composer.has_pending_states(),
        "removed read must not leave a stale pending ID"
    );
}

/// Data-driven structural change: the State changes → root Enter → the newly added leaf takes effect.
/// (source-level structural changes do not trigger under Skip semantics — mirroring Compose: structural changes must be data-driven)
#[test]
fn test_data_driven_structure_change() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<i32>>);

    let build = |composer: &mut Composer, two_leaves: bool| {
        composer.compose(|ctx| {
            let s = ctx.remember(|| 0i32);
            *holder.borrow_mut() = Some(s.clone());
            ctx.start_scope();
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = s.get();
                    {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new());
                        ctx.end_node();
                    }
                    if two_leaves {
                        {
                            let k = ctx.next_key();
                            ctx.start_leaf(k, Modifier::new());
                            ctx.end_node();
                        }
                    }
                }
            }
            ctx.end_restartable_group();
            ctx.end_scope();
        });
    };

    // Frame 1: 1 leaf (Enter)
    build(&mut composer, false);
    let root = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[root].children.len(),
        1,
        "帧1 应有 1 leaf"
    );

    // Frame 2: s changes → Enter → 2 leaves (data-driven structural change)
    let s = holder.borrow().clone().unwrap();
    s.set(1);
    build(&mut composer, true);
    let root = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[root].children.len(),
        2,
        "数据驱动结构变化：s.set → Enter → 新增 leaf 应生效"
    );
    eprintln!("[struct-change] ok: 1 leaf → 2 leaf（数据驱动）");

    // Frame 3: s changes again → structure falls back to 1 leaf (non-reused nodes are reclaimed)
    let s = holder.borrow().clone().unwrap();
    s.set(2);
    build(&mut composer, false);
    let root = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[root].children.len(),
        1,
        "结构回退：移除 leaf 应生效（未复用节点回收）"
    );
}

/// Regression test (23ad6a7): key stability under Skip/Enter alternation —
/// simulated demo scenario: frame 1 all Enter → frame 2 partially Skip (Row's content does not run,
/// its inner next_key disappears — a global counter would shift, the per-path counter does not drift) →
/// frame 3 all Enter — the key point: the scroll's node keys in frame 3 are identical to frame 1 (reuse hits).
#[test]
fn test_key_stable_across_skip_enter() {
    let mut composer = Composer::new();
    let count_holder = std::cell::RefCell::new(None::<State<i32>>);
    let row_holder = std::cell::RefCell::new(None::<State<i32>>);

    // Simulated: root Column → [Row(Text+spacer+Button), scroll Column(2 sections × (title+box))]
    // row_state drives the Row (unchanged in frame 2 → Row Skips → its 3 inner next_keys disappear — a global
    // counter would shift the scroll's keys; the per-path counter does not drift)
    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let count = ctx.remember(|| 0i32);
            *count_holder.borrow_mut() = Some(count.clone());
            let row_state = ctx.remember(|| 0i32);
            *row_holder.borrow_mut() = Some(row_state.clone());
            ctx.start_scope();
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = count.get(); // root dependency (registered in the root scope — count changes in frame 2 → root Enter)
                    // Row (its dependency row_state unchanged in frame 2 → Clean → Skip — content does not run)
                    let row_key = ctx.next_key();
                    match ctx.start_restartable_group(
                        row_key,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let _ = row_state.get(); // Row dependency
                            {
                                let k = ctx.next_key();
                                ctx.start_leaf(k, Modifier::new());
                                ctx.end_node();
                            }
                            {
                                let k = ctx.next_key();
                                ctx.start_leaf(k, Modifier::new());
                                ctx.end_node();
                            }
                            {
                                let k = ctx.next_key();
                                ctx.start_leaf(k, Modifier::new());
                                ctx.end_node();
                            }
                        }
                    }
                    ctx.end_restartable_group();
                    // scroll Column (depends on count — Enters in frame 2: count changed → scroll reruns)
                    let scroll_key = ctx.next_key();
                    match ctx.start_restartable_group(
                        scroll_key,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let _ = count.get(); // scroll dependency (count changes in frame 2 → scroll Enter)
                            for _ in 0..2 {
                                {
                                    let k = ctx.next_key();
                                    ctx.start_leaf(k, Modifier::new());
                                    ctx.end_node();
                                } // title
                                let g = ctx.next_key();
                                match ctx.start_restartable_group(
                                    g,
                                    Modifier::new(),
                                    crate::layout::BoxLayout::new(),
                                ) {
                                    GroupStatus::Skip => {}
                                    GroupStatus::Enter => {
                                        let k = ctx.next_key();
                                        ctx.start_leaf(k, Modifier::new());
                                        ctx.end_node();
                                    }
                                }
                                ctx.end_restartable_group();
                            }
                        }
                    }
                    ctx.end_restartable_group();
                }
            }
            ctx.end_restartable_group();
            ctx.end_scope();
        });
    };

    // Frame 1: all Enter (count + row_state first seen → dirty)
    build(&mut composer);
    let n1 = composer.arena.nodes.len();
    eprintln!("[key-stable] 帧1 nodes={}", n1);

    // Frame 2: count changes (root/scroll Enter) but row_state unchanged → **Row Skip** (its
    // 3 inner next_keys disappear — the old global counter would shift the scroll's keys → no reuse → arena growth;
    // the per-path counter is constant → the scroll's node keys match frame 1 → full reuse)
    let s = count_holder.borrow().clone().unwrap();
    s.set(1);
    build(&mut composer);
    eprintln!(
        "[key-stable] 帧2 clean={} dirty={}",
        composer.compose_clean_count, composer.compose_dirty_count
    );
    let n2 = composer.arena.nodes.len();
    eprintln!("[key-stable] 帧2 nodes={}", n2);
    assert_eq!(
        n1, n2,
        "Row Skip 时 scroll 节点 key 应稳定（每路径 counter）——旧全局 counter 会平移 → arena 增长"
    );
}

/// Regression test (TextField input not showing bug): the text content changes (dependency registered on the parent container →
/// the leaf slot is Clean) → the reused node must re-measure (comparing the node's last_text snapshot) —
/// otherwise constant folding + cached_paragraph's old content → rendering paints the stale text.
#[test]
fn test_text_content_change_remeasures() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<String>>);

    // Simulated TextField: an external value State (dependency registered in the container scope) + a TextContent leaf
    let build = |composer: &mut Composer, text: &str| {
        composer.compose(|ctx| {
            let value = ctx.remember(|| "".to_string());
            *holder.borrow_mut() = Some(value.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = value.get(); // dependency registered on the container scope (mirroring TextField)
                    let k = ctx.next_key();
                    // TextContent leaf (content comes from value — but the text is snapshotted at build time)
                    let modifier =
                        Modifier::new().push(crate::modifier::ModifierElement::TextContent {
                            content: text.to_string(),
                            font_size: 14.0,
                            color: crate::graphics::Color::from_argb(255, 0, 0, 0),
                            font_weight: crate::text::FontWeight::NORMAL,
                            font_style: crate::text::FontSlant::Upright,
                            max_lines: usize::MAX,
                            align: crate::text::TextAlign::Left,
                            overflow: crate::text::TextOverflow::Clip,
                            soft_wrap: true,
                            letter_spacing: 0.0,
                            line_height: None,
                            min_lines: 1,
                            underline: false,
                            line_through: false,
                            font_family: None,
                            on_text_layout: None,
                            auto_size: None,
                        });
                    ctx.start_leaf(k, modifier);
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer, "");
    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    let w1 = composer.arena_nodes()[leaf].measured_size.width;
    eprintln!("[text-change] frame1 w={}", w1);

    // Frame 2: value changes (container Enter) + new content ("hello") → the leaf is reused but its content changed → must re-measure
    let s = holder.borrow().clone().unwrap();
    s.set("hello".to_string());
    build(&mut composer, "hello");
    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    let w2 = composer.arena_nodes()[leaf].measured_size.width;
    eprintln!("[text-change] frame2 w={}", w2);
    assert!(
        w2 > w1,
        "文本内容变化后复用 leaf 应重测（宽度变）：frame1 w={} frame2 w={}（冻结则 bug 复发）",
        w1,
        w2
    );
}

/// A text STYLE change must re-measure too, not just a content change.
///
/// The comparison used to run against a node's whole cached `Modifier`, so every field the text carries
/// was compared; it now runs against that node's [`crate::layout::node::TextSnapshot`], which is cheaper
/// but only as faithful as the fields the snapshot copies. The one that bites hardest is the colour: an alpha
/// 0→1 fade changes nothing about the size, so a folded measurement would keep painting the cached
/// paragraph with its TRANSPARENT colour and the text would never appear — the reason the original
/// check compares colour at all. This test changes nothing but the colour, and requires the leaf to be
/// dirty after compose (i.e. before layout gets a chance to fold it).
#[test]
fn test_text_style_change_remeasures() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<String>>);

    let build = |composer: &mut Composer, alpha: u8| {
        composer.compose(|ctx| {
            let value = ctx.remember(|| "".to_string());
            *holder.borrow_mut() = Some(value.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = value.get(); // dependency registered on the container scope (mirroring TextField)
                    let k = ctx.next_key();
                    let modifier =
                        Modifier::new().push(crate::modifier::ModifierElement::TextContent {
                            content: "hello".to_string(),
                            font_size: 14.0,
                            // The only thing that differs between the two frames.
                            color: crate::graphics::Color::from_argb(alpha, 0, 0, 0),
                            font_weight: crate::text::FontWeight::NORMAL,
                            font_style: crate::text::FontSlant::Upright,
                            max_lines: usize::MAX,
                            align: crate::text::TextAlign::Left,
                            overflow: crate::text::TextOverflow::Clip,
                            soft_wrap: true,
                            letter_spacing: 0.0,
                            line_height: None,
                            min_lines: 1,
                            underline: false,
                            line_through: false,
                            font_family: None,
                            on_text_layout: None,
                            auto_size: None,
                        });
                    ctx.start_leaf(k, modifier);
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
    };

    build(&mut composer, 0); // invisible
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));
    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    assert!(
        !composer.arena_nodes()[leaf].dirty,
        "precondition: frame 1 measured and folded"
    );

    // Frame 2: alpha 0 → 255 (container Enter, leaf slot still Clean) → must be judged as changed
    let s = holder.borrow().clone().unwrap();
    s.set("trigger".to_string());
    build(&mut composer, 255);
    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    assert!(
        composer.arena_nodes()[leaf].dirty,
        "a colour change must re-measure the reused leaf (otherwise the paragraph keeps the old paint)"
    );
}

#[test]
fn test_stmt_key_stable_across_structure_change() {
    let mut composer = Composer::new();
    // Simulating `#[composable]` macro injection: frame 1 composes two nodes inside statement 5; before frame 2 one statement is inserted
    // (a runtime structural change — but statement ids are source positions, unaffected) → keys should stay stable.
    let mut keys_frame1 = Vec::new();
    composer.compose(|ctx| {
        let _ = ctx.start_scope_keyed(0xABCD);
        ctx.push_stmt(5);
        let k1 = ctx.next_key();
        ctx.start_leaf(k1, Modifier::new());
        ctx.end_node();
        let k2 = ctx.next_key();
        ctx.start_leaf(k2, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.end_scope();
        keys_frame1.push((k1, k2));
    });
    let mut keys_frame2 = Vec::new();
    composer.compose(|ctx| {
        let _ = ctx.start_scope_keyed(0xABCD);
        ctx.push_stmt(3); // simulating the "new statement inserted earlier" (added before statement 5 in the source)
        ctx.pop_stmt();
        ctx.push_stmt(5); // original statement 5 — id unchanged
        let k1 = ctx.next_key();
        ctx.start_leaf(k1, Modifier::new());
        ctx.end_node();
        let k2 = ctx.next_key();
        ctx.start_leaf(k2, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.end_scope();
        keys_frame2.push((k1, k2));
    });
    assert_eq!(
        keys_frame1[0], keys_frame2[0],
        "同语句 id 跨帧 key 应稳定（结构变化不漂移）"
    );
}

#[test]
fn test_stmt_key_differs_by_stmt_id() {
    let mut composer = Composer::new();
    let mut keys = Vec::new();
    composer.compose(|ctx| {
        let _ = ctx.start_scope_keyed(0xABCD);
        ctx.push_stmt(1);
        let k1 = ctx.next_key();
        ctx.start_leaf(k1, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.push_stmt(2);
        let k2 = ctx.next_key();
        ctx.start_leaf(k2, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.end_scope();
        keys.push((k1, k2));
    });
    assert_ne!(keys[0].0, keys[0].1, "不同语句 id → 不同 key");
}

#[test]
fn test_key_override_stable() {
    let mut composer = Composer::new();
    let mut keys = Vec::new();
    for _ in 0..2 {
        composer.compose(|ctx| {
            let _ = ctx.start_scope_keyed(0xABCD);
            let k = ctx.key("scroll_list", |ctx| {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new());
                ctx.end_node();
                k
            });
            ctx.end_scope();
            keys.push(k);
        });
    }
    assert_eq!(keys[0], keys[1], "显式 key() 跨帧稳定");
}

#[test]
fn test_key_override_differs_from_stmt() {
    let mut composer = Composer::new();
    let mut keys = Vec::new();
    composer.compose(|ctx| {
        let _ = ctx.start_scope_keyed(0xABCD);
        ctx.push_stmt(1);
        let k1 = ctx.next_key();
        ctx.start_leaf(k1, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        let k2 = ctx.key("other", |ctx| {
            let k = ctx.next_key();
            ctx.start_leaf(k, Modifier::new());
            ctx.end_node();
            k
        });
        ctx.end_scope();
        keys.push((k1, k2));
    });
    assert_ne!(keys[0].0, keys[0].1, "显式 key() 与语句 key 不同空间");
}

#[test]
fn test_stmt_guard_drops_on_scope_exit() {
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let _ = ctx.start_scope_keyed(0xABCD);
        // enter_stmt inside the block — at the block end (simulating an early return/break) the guard drop pops automatically
        {
            let _g = ctx.enter_stmt(7);
            // seq = chain hash (position component) — only assert the id and a "non-zero seq" (value not fixed)
            let (id, seq) = STMT_STACK.with(|s| s.borrow().last().copied()).unwrap();
            assert_eq!(id, 7, "guard 生效：栈顶 id=7");
            let _ = seq;
        } // block exit — guard drop
        assert!(
            STMT_STACK.with(|s| s.borrow().is_empty()),
            "提前退出后栈应自动恢复（无泄漏）"
        );
        // explicit pop pairing while the guard is alive (the guard still holds — popping once more on drop is harmless)
        let _g8 = ctx.enter_stmt(8);
        ctx.pop_stmt(); // explicit pairing also works
        drop(_g8);
        ctx.end_scope();
    });
}

/// for-loop iteration key regression (after seq became positional): the row container statement's seq = its sibling
/// index in the slot tree — start_slot runs unconditionally every frame (Skip frames included) → the index is stable across frames =
/// the iteration position. Statements inside the content closure (run only on Enter) inherit the iteration
/// position (outer_seq) of the outer row statement. After scrolling some rows Skip → the row container's index is unchanged → keys stay stable
/// (preventing text29 from colliding with text0 — the root cause of the old execution-counter mechanism drifting on Skip frames).
#[test]
fn test_stmt_seq_inherits_outer_iteration_position() {
    use crate::layout::components::Column;
    use std::cell::RefCell;
    let mut composer = Composer::new();
    let keys_first = RefCell::new(Vec::new());
    let keys_recompose = RefCell::new(Vec::new());
    // Record the row container key (the next_key after enter_stmt(6) — a real composition scenario)
    let mut scene = |composer: &mut Composer, skip_before: usize| {
        // the Column is passed a changing spacing every frame → forced Enter (content reruns) —
        // simulating scrolling that re-runs the Column; the row container itself is clean + parameters unchanged → content Skips
        composer.compose(crate::compose!(|ctx| {
            Column::new().spacing(skip_before as f32).build(ctx, |ctx| {
                for i in 0..30u32 {
                    // row container statement (runs every iteration) — seq = sibling index = iteration position
                    let _g = ctx.enter_stmt(6);
                    let k = ctx.next_key();
                    match ctx.start_restartable_group(
                        k,
                        Modifier::new(),
                        crate::layout::BoxLayout::new(),
                    ) {
                        crate::runtime::composer::GroupStatus::Skip => {}
                        crate::runtime::composer::GroupStatus::Enter => {
                            // statements inside content (run only on Enter) — inherit the outer iteration position
                            let _g2 = ctx.enter_stmt(7);
                            let _ = ctx.next_key();
                            drop(_g2);
                        }
                    }
                    ctx.end_restartable_group();
                    drop(_g);
                    if i >= skip_before as u32 {
                        keys_recompose.borrow_mut().push(k);
                    }
                }
            });
        }));
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 400.0, 0.0, 600.0,
        ));
    };
    // First frame: all 30 rows Enter (everything runs)
    scene(&mut composer, 0);
    keys_first
        .borrow_mut()
        .extend(keys_recompose.borrow().iter().copied());
    keys_recompose.borrow_mut().clear();
    // Recomposition: the first 29 rows' content Skips (started but not Entered), row 30 Enters —
    // the row containers' indexes are still 0..29 (start_slot is unconditional) → row 30's key matches the first frame
    scene(&mut composer, 29);
    assert_eq!(
        keys_first.borrow()[29],
        keys_recompose.borrow()[0],
        "content 内语句继承外层迭代位置——滚动后 key 与首帧一致（防 text29 撞 text0）"
    );
    assert_ne!(
        keys_first.borrow()[0],
        keys_first.borrow()[29],
        "迭代 key 互异——30 行 key 全同（无 seq 分量时代）会让槽树错乱"
    );
}

/// Cross-function seq isolation regression: statement ids of different `#[composable]` functions each start from 0 —
/// seq comes from the slot tree's sibling position (next_sibling_index) — functions A/B occupy different scope slots,
/// their child_counters are independent → seq is naturally isolated (function B's row count changes do not affect A's keys).
#[test]
fn test_stmt_seq_isolated_across_functions() {
    let mut composer = Composer::new();
    let mut keys_a = Vec::new();
    let mut keys_b = Vec::new();
    composer.compose(|ctx| {
        // function A (scope 0xAAAA): 3 iterations
        let _ = ctx.start_scope_keyed(0xAAAA);
        for _ in 0..3 {
            ctx.push_stmt(1);
            keys_a.push(ctx.next_key());
            ctx.pop_stmt();
        }
        ctx.end_scope();
        // function B (scope 0xBBBB): statement ids also start from 1 — positions independent of A
        let _ = ctx.start_scope_keyed(0xBBBB);
        ctx.push_stmt(1);
        keys_b.push(ctx.next_key());
        ctx.pop_stmt();
        ctx.end_scope();
    });
    // New semantics (seq = chain-hash position): A's 3 iteration positions are mutually distinct (row instances distinguished);
    // B's position includes the sibling ordinal of "A before it" — differing from B_alone's (no A) position is correct
    // behavior (different position = different key = each independent, not "cardinality leakage")
    assert_ne!(keys_a[0], keys_a[1], "函数 A 内迭代位置互异（行实例区分）");
    assert_ne!(keys_a[1], keys_a[2], "函数 A 内迭代位置互异（行实例区分）");
}

/// Misalignment bug regression: the **same statement id** (the same push_stmt(5)) inside two different scopes (different source hashes)
/// must produce different keys — under the old bug (start_scope_keyed pushed None twice → scope=0)
/// the same stmt id collided across functions → node reuse misaligned (nest_demo row 0 ↔ [extra] button)
#[test]
fn test_scope_isolates_stmt_key_across_functions() {
    let mut composer = Composer::new();
    let mut keys = Vec::new();
    composer.compose(|ctx| {
        // function A (hash A)
        let _ = ctx.start_scope_keyed(0xAAAA);
        ctx.push_stmt(5);
        let k_a = ctx.next_key();
        ctx.start_leaf(k_a, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.end_scope();
        // function B (hash B — different)
        let _ = ctx.start_scope_keyed(0xBBBB);
        ctx.push_stmt(5); // the same statement id
        let k_b = ctx.next_key();
        ctx.start_leaf(k_b, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.end_scope();
        keys.push((k_a, k_b));
    });
    // Assert that the key bases (high bits) differ — under the old bug (scope=0) both functions had the same base (only the counter distinguished them)
    let base_a = keys[0].0 >> 32;
    let base_b = keys[0].1 >> 32;
    assert_ne!(
        base_a, base_b,
        "不同 scope 的 key 基必须不同（scope 隔离）——旧 bug 下 base 相同（scope=0）跨函数碰撞"
    );
}

/// Mixing manual start_scope (push None) with the macro's start_scope_keyed (push Some) — pairing is correct
#[test]
fn test_mixed_manual_and_keyed_scope_pairing() {
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let _ = ctx.start_scope_keyed(0xAAAA);
        {
            // manual scope (None — does not overwrite the outer Some)
            let _ = ctx.start_scope();
            ctx.end_scope();
        }
        ctx.push_stmt(7);
        let k = ctx.next_key();
        ctx.start_leaf(k, Modifier::new());
        ctx.end_node();
        ctx.pop_stmt();
        ctx.end_scope();
        // the outer keyed scope's source should be preserved (not clobbered by the manual scope's None)
        assert_eq!(STMT_STACK.with(|s| s.borrow().len()), 0, "stmt 栈应清空");
    });
}

/// Phase 5 integration test: container component parameter (spacing) equality skip —
/// parameter changed → Enter (content reruns); parameter unchanged + slot clean → Skip (content does not run)
#[test]
fn test_component_param_change_forces_reenter() {
    use crate::layout::components::Column;
    let mut composer = Composer::new();
    let mut run_count = std::cell::Cell::new(0);

    // Frame 1: spacing 0 (first frame — Enter)
    composer.compose(|ctx| {
        Column::new().spacing(0.0).build(ctx, |ctx| {
            run_count.set(run_count.get() + 1);
            let _ = ctx;
        });
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 800.0, 0.0, 600.0,
    )); // the reuse index is updated in layout
    assert_eq!(run_count.get(), 1, "首帧 content 执行");

    // Frame 2: spacing 10 (parameter changed → Enter — content reruns)
    run_count.set(0);
    composer.compose(|ctx| {
        Column::new().spacing(10.0).build(ctx, |ctx| {
            run_count.set(run_count.get() + 1);
            let _ = ctx;
        });
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 800.0, 0.0, 600.0,
    ));
    assert_eq!(run_count.get(), 1, "参数变化 → content 重跑");

    // Frame 3: spacing 10 (parameter unchanged + clean → Skip — content does not run)
    run_count.set(0);
    composer.compose(|ctx| {
        Column::new().spacing(10.0).build(ctx, |ctx| {
            run_count.set(run_count.get() + 1);
            let _ = ctx;
        });
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 800.0, 0.0, 600.0,
    ));
    assert_eq!(run_count.get(), 0, "参数未变 → Skip（content 不执行）");
}

/// The container Skip decision's modifier comparison, pinned from the outside: a REBUILT modifier with
/// the same numbers still Skips (the content does not re-run), and a changed number still Enters.
///
/// This is the safety net for the change that made the comparison read the arena node's modifier instead
/// of a copy parked in the slot: both halves must survive, and a version of this test that only checked
/// the Enter half would pass with the comparison removed entirely.
#[test]
fn test_container_modifier_comparison_skips_rebuilt_modifiers_and_enters_on_change() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let runs = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let padding = std::cell::Cell::new(8.0f32);

    let mut frame = |composer: &mut Composer| {
        let runs = runs.clone();
        let pad = padding.get();
        composer.compose(move |ctx| {
            let key = ctx.next_key();
            // A modifier with a COMPARABLE parameter (padding is a number) and a rebuilt-every-frame
            // closure (the content), which is what makes "same numbers" the interesting case.
            match ctx.start_restartable_group(
                key,
                Modifier::new().padding(pad),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    runs.set(runs.get() + 1);
                    let leaf = ctx.next_key();
                    ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(constraints);
    };

    frame(&mut composer);
    assert_eq!(runs.get(), 1, "frame 1 builds the content");
    let root = composer.layout_root_idx().unwrap();
    let key = composer.arena_nodes()[root].slot_key;

    // Rebuilt modifier, same number → Skip (content does NOT re-run).
    frame(&mut composer);
    assert_eq!(
        runs.get(),
        1,
        "a rebuilt-but-numerically-equal modifier must still Skip"
    );

    // Changed number → Enter (content re-runs).
    padding.set(16.0);
    frame(&mut composer);
    assert_eq!(
        runs.get(),
        2,
        "a changed modifier parameter must re-run the content"
    );

    // And the node carries the new value, which is what the next frame's comparison reads.
    let root = composer.layout_root_idx().unwrap();
    let node_pad = composer.arena_nodes()[root]
        .modifier
        .get_padding_horizontal()
        .0;
    assert_eq!(
        node_pad, 16.0,
        "the applied modifier must hold the new padding"
    );
    assert_ne!(key, 0, "sanity: the container has a real slot key");
}

/// A second compose in the SAME frame still Skips an unchanged container.
///
/// This is what `compose`'s refill of `prev_node_by_key` is for. The map is drained by the frame's first
/// materialize, so without the refill the container's Skip decision would find no node to compare its
/// modifier against, and every group would Enter on the second pass — a full re-run of the tree on frames
/// where a notification arrived mid-compose, which the app's frame loop produces precisely so such
/// notifications are not lost. With the refill the second pass behaves like the first: unchanged
/// containers keep what they built.
#[test]
fn test_second_compose_in_a_frame_still_skips_unchanged_containers() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let runs = std::rc::Rc::new(std::cell::Cell::new(0usize));

    let mut build = |composer: &mut Composer| {
        let runs = runs.clone();
        composer.compose(move |ctx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(
                key,
                Modifier::new().padding(8.0),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    runs.set(runs.get() + 1);
                    let leaf = ctx.next_key();
                    ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
    };

    build(&mut composer);
    composer.layout(constraints);
    assert_eq!(runs.get(), 1, "frame 1 builds the content");

    // Second compose in the SAME frame (no layout between them): the index was drained by the first
    // materialize, and the refill is what lets this pass compare modifiers at all.
    build(&mut composer);
    assert_eq!(
        runs.get(),
        1,
        "the second compose in a frame must Skip an unchanged container — if this reads 2, the index \
         was empty and every group re-entered"
    );

    // …and a THIRD pass still sees the same thing (the refill is not a one-shot).
    build(&mut composer);
    assert_eq!(
        runs.get(),
        1,
        "later passes in the same frame behave the same way"
    );
}

/// After a parameter change the layout layer must update (should-fix regression: Enter marks dirty —
/// otherwise measure_node's constant folding returns the previous frame's size / child positions)
#[test]
fn test_param_change_updates_layout() {
    use crate::layout::components::Column;
    use crate::layout::node::find_node_by_id;
    let mut composer = Composer::new();
    let root_id = std::cell::Cell::new(0u64);

    // Frame 1: spacing 0, two child Texts
    composer.compose(crate::compose!(|ctx| {
        Column::new().spacing(0.0).build(ctx, |ctx| {
            crate::components::text::Text::new("a").build(ctx);
            crate::components::text::Text::new("b").build(ctx);
        });
    }));
    let c = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);
    composer.layout(c);

    // Frame 2: spacing 10 — parameter changed → Enter + dirty → layout updates
    composer.compose(crate::compose!(|ctx| {
        Column::new().spacing(10.0).build(ctx, |ctx| {
            crate::components::text::Text::new("a").build(ctx);
            crate::components::text::Text::new("b").build(ctx);
        });
    }));
    composer.layout(c);
    let nodes = &composer.arena.nodes;
    // b's position (relative to the Column — after spacing 10 it should be greater than with spacing 0)
    // the child Texts' positions (relative to the Column): a at 0, b after a's height + spacing
    let positions: Vec<f32> = nodes
        .iter()
        .filter(|n| n.slot_key != 0 && n.measured_size.height > 0.0)
        .map(|n| n.position.y)
        .collect();
    assert!(positions.len() >= 2, "两个子节点应有 position");
    let max_y = positions.iter().cloned().fold(0.0_f32, f32::max);
    assert!(
        max_y >= 19.0 + 10.0 - 0.5,
        "参数变化后子位置应反映 spacing=10（b 应在 a 高 19 + spacing 10 之后——实际 {positions:?}）"
    );
}

/// ③ Layout-tree independent cache boundary: node slots removed by structural changes should be recycled for reuse (free pool) —
/// the arena capacity must not keep growing with structural changes
#[test]
fn test_arena_recycles_freed_slots() {
    use crate::components::text::Text;
    use crate::layout::components::Column;
    let mut composer = Composer::new();
    let show = crate::runtime::state::State::new(true);
    let c = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);

    // Frame 1: show=true — includes the extra branch (3 Texts)
    let mut cap1 = 0;
    composer.compose(crate::compose!(|ctx| {
        Column::new().build(ctx, |ctx| {
            Text::new("a").build(ctx);
            if show.get() {
                Text::new("b").build(ctx);
                Text::new("c").build(ctx);
            }
        });
    }));
    composer.layout(c);
    cap1 = composer.arena.nodes.len();
    assert!(cap1 >= 4, "帧1 应有 4+ 节点（根+3 Text）");

    // Frame 2: show=false — the extra branch is removed (2 nodes freed)
    show.set(false);
    composer.compose(crate::compose!(|ctx| {
        Column::new().build(ctx, |ctx| {
            Text::new("a").build(ctx);
            if show.get() {
                Text::new("b").build(ctx);
                Text::new("c").build(ctx);
            }
        });
    }));
    composer.layout(c);

    // Frame 3: show=true — the branch is recreated — slots should be reused (capacity must not keep growing)
    show.set(true);
    composer.compose(crate::compose!(|ctx| {
        Column::new().build(ctx, |ctx| {
            Text::new("a").build(ctx);
            if show.get() {
                Text::new("b").build(ctx);
                Text::new("c").build(ctx);
            }
        });
    }));
    composer.layout(c);
    let cap3 = composer.arena.nodes.len();
    assert!(
        cap3 <= cap1 + 2,
        "槽位应复用（帧3 容量 {cap3} 不应远超帧1 {cap1}——free 池回收）"
    );
}

#[test]
fn test_materialize_structure_change_window_insert() {
    // Structural-change regression: inserting an if branch (Window scenario) — the slot tree rebuilds — the materialized tree should be complete
    let mut composer = Composer::new();
    // show must be created via remember (owner-queue binding — notify is pushed directly to this Composer)
    let mut show: Option<crate::runtime::state::State<bool>> = None;

    // Frame 1: false (no Window branch)
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                show = Some(ctx.remember(|| false));
                let _ = show.as_ref().unwrap().get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
            }
        }
        ctx.end_restartable_group();
    });
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(composer.arena_nodes()[r].children.len(), 2, "帧1 应 2 leaf");

    // Frame 2: true (Window branch inserted — structural change)
    show.as_ref().unwrap().set(true);
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let _ = show.as_ref().unwrap().get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
                if show.as_ref().unwrap().get() {
                    {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new());
                        ctx.end_node();
                    }
                }
            }
        }
        ctx.end_restartable_group();
    });
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].children.len(),
        2,
        "帧2 应 2 leaf（if 插入后）"
    );

    // Frame 3: false (structure falls back)
    show.as_ref().unwrap().set(false);
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let _ = show.as_ref().unwrap().get();
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
            }
        }
        ctx.end_restartable_group();
    });
    let r = composer.layout_root_idx().unwrap();
    eprintln!(
        "[t3] root children={} nodes={}",
        composer.arena_nodes()[r].children.len(),
        composer.arena_nodes().len()
    );
    for c in composer.arena_nodes()[r].children.clone() {
        eprintln!(
            "[t3] child key={} dirty={}",
            composer.arena_nodes()[c].slot_key >> 32,
            composer.arena_nodes()[c].dirty
        );
    }
    assert_eq!(
        composer.arena_nodes()[r].children.len(),
        1,
        "帧3 应 1 leaf（回退）"
    );
}

#[test]
fn test_materialize_skip_restores_subtree() {
    // Skip restore (the core materialization path): frame 2 has no State change / no parameter change → the container Skips →
    // content does not run → materialization restores the whole subtree from prev_node_by_key (children re-attached)
    let mut composer = Composer::new();
    let c = crate::layout::constraints::Constraints::new(0.0, 100.0, 0.0, 100.0);

    // Frame 1: Enter — container + 2 leaves
    composer.compose(|ctx| {
        let key = ctx.next_key();
        match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new()) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(c);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(composer.arena_nodes()[r].children.len(), 2, "帧1 应 2 leaf");

    // Frame 2: no change → the container Skips (content does not run) → materialization restores the previous frame's subtree
    composer.compose(|ctx| {
        let key = ctx.next_key();
        match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new()) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                panic!("帧2 应 Skip（content 不应执行）");
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(c);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].children.len(),
        2,
        "Skip 应恢复上帧 2 leaf"
    );
    for ci in composer.arena_nodes()[r].children.clone() {
        let n = &composer.arena_nodes()[ci];
        assert!(!n.dirty, "恢复的 leaf 不应 dirty（缓存测量保留）");
        assert!(
            n.cached_constraints.is_some(),
            "恢复的 leaf 应保留测量缓存（cached_constraints）"
        );
        assert_eq!(
            n.slot_key,
            composer.arena_nodes()[r]
                .children
                .iter()
                .find(|&&x| x == ci)
                .map(|_| composer.arena_nodes()[ci].slot_key)
                .unwrap(),
            "恢复的 leaf slot_key 保留"
        );
    }
}

/// Review-fix regression: the reuse path must refresh the layout_direction snapshot.
/// Frame 1 has no direction element → Ltr; frame 2 adds layout_direction(Rtl) to the modifier →
/// param_eq differs → Enter reuses the old node → the snapshot must be updated to Rtl
/// (before the fix only the fresh-node path set the snapshot; reused nodes kept the old Ltr → padding mirroring broke)
#[test]
fn test_materialize_reuse_refreshes_layout_direction() {
    use crate::layout::LayoutDirection;
    let mut composer = Composer::new();
    let c = crate::layout::constraints::Constraints::new(0.0, 100.0, 0.0, 100.0);

    composer.compose(|ctx| {
        let key = ctx.next_key();
        match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new()) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new());
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(c);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].layout_direction,
        LayoutDirection::Ltr,
        "帧1 无方向元素 → Ltr"
    );

    // Frame 2: the modifier adds layout_direction(Rtl) → param_eq unequal → Enter reuses the old node
    composer.compose(|ctx| {
        let key = ctx.next_key();
        match ctx.start_restartable_group(
            key,
            Modifier::new().layout_direction(LayoutDirection::Rtl),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => panic!("方向变化应 Enter（param_eq 不等）"),
            GroupStatus::Enter => {
                let k = ctx.next_key();
                ctx.start_leaf(k, Modifier::new());
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(c);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].layout_direction,
        LayoutDirection::Rtl,
        "复用路径必须刷新方向快照（modifier 覆盖 > theme）"
    );
}

/// Semantic role-switch regression (audit §3.5 leftover scenario): when a TextField input leaf (with IME/cursor
/// callbacks) switches to a plain Text (no callbacks), the leftover IME/cursor state must be cleaned up —
/// otherwise the new Text node still holds the old IME callbacks, polluting the render/input paths.
#[test]
fn test_materialize_reuse_clears_stale_textfield_state_on_role_switch() {
    let mut composer = Composer::new();
    let c = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);

    // Frame 1: a TextField input leaf — attaches IME callbacks (mirroring text_field.rs's set_current_node_ime_callback)
    let mut leaf_key = 0u64;
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let k = ctx.next_key();
                leaf_key = k;
                ctx.start_leaf(k, Modifier::new());
                ctx.set_current_node_ime_callback(Box::new(
                    |_text: &str, _c: Option<(usize, usize)>| {},
                ));
                ctx.set_current_node_ime_edit_callback(Box::new(
                    |_edit: crate::layout::node::ImeEdit| {},
                ));
                ctx.set_current_node_cursor_and_callback(0, false, Box::new(|_i: usize| {}));
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(c);
    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    assert!(
        composer.arena_nodes()[leaf].ime_callback.borrow().is_some(),
        "帧1 应有 IME 回调（TextField 场景）"
    );
    assert!(
        composer.arena_nodes()[leaf]
            .ime_edit_callback
            .borrow()
            .is_some(),
        "帧1 应有 IME 提交/删除回调（TextField 场景）"
    );

    // Frame 2: the same position becomes a plain Text — no IME/cursor callbacks → the reused node should clean up leftovers
    // the root container gets a size parameter to force Enter (otherwise nothing changes → Skip means build never runs)
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new().size(100.0, 100.0),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                let k = ctx.next_key();
                assert_eq!(k, leaf_key, "同位置 leaf key 应稳定");
                // plain Text leaf: TextContent only, no IME/cursor callbacks
                let modifier =
                    Modifier::new().push(crate::modifier::ModifierElement::TextContent {
                        content: "plain".to_string(),
                        font_size: 14.0,
                        color: crate::graphics::Color::from_argb(255, 0, 0, 0),
                        font_weight: crate::text::FontWeight::NORMAL,
                        font_style: crate::text::FontSlant::Upright,
                        max_lines: usize::MAX,
                        align: crate::text::TextAlign::Left,
                        overflow: crate::text::TextOverflow::Clip,
                        soft_wrap: true,
                        letter_spacing: 0.0,
                        line_height: None,
                        min_lines: 1,
                        underline: false,
                        line_through: false,
                        font_family: None,
                        on_text_layout: None,
                        auto_size: None,
                    });
                ctx.start_leaf(k, modifier);
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(c);

    let root = composer.layout_root_idx().unwrap();
    let leaf = composer.arena_nodes()[root].children[0];
    let has_text = composer.arena_nodes()[leaf].has_text_content;
    assert!(
        has_text,
        "帧2 leaf 应有 has_text_content=true（modifier 含 TextContent）"
    );
    assert!(
        composer.arena_nodes()[leaf].ime_callback.borrow().is_none(),
        "角色切换后 IME 回调应被清理（残留会污染普通 Text）"
    );
    assert!(
        composer.arena_nodes()[leaf]
            .ime_edit_callback
            .borrow()
            .is_none(),
        "角色切换后 IME 提交/删除回调应被清理"
    );
    assert!(
        composer.arena_nodes()[leaf]
            .cursor_callback
            .borrow()
            .is_none(),
        "角色切换后 cursor 回调应被清理"
    );
}

/// RTL global-switch fix regression: the direction is captured into the desc inside the composition-time provides scope —
/// materialization runs after the composition callback (the theme's provider has already exited its scope),
/// before the fix, reading the theme at materialization time always gave Ltr → offset/padding mirroring broke entirely (user-reported:
/// "everything moving in the same direction" was the root cause). This test verifies that the desc carries the direction.
#[test]
fn test_compose_captures_direction_in_provides_scope() {
    use crate::theme::WiniaTheme;
    let mut composer = Composer::new();
    let c = crate::layout::constraints::Constraints::new(0.0, 100.0, 0.0, 100.0);

    // Simulating the demo's global switch: with_theme_and_direction(Rtl) wraps the composition callback
    composer.compose(|ctx| {
        WiniaTheme::with_theme_and_direction(
            WiniaTheme::colors(),
            crate::layout::LayoutDirection::Rtl,
            ctx,
            |ctx| {
                let key = ctx.next_key();
                ctx.start_leaf(key, Modifier::new());
                ctx.end_node();
            },
        );
    });
    composer.layout(c);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].layout_direction,
        crate::layout::LayoutDirection::Rtl,
        "组合期 provides 作用域内必须捕获 Rtl（物化期读 theme 会退回 Ltr）"
    );

    // Control group: no provides → Ltr
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        let key = ctx.next_key();
        ctx.start_leaf(key, Modifier::new());
        ctx.end_node();
    });
    composer.layout(c);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].layout_direction,
        crate::layout::LayoutDirection::Ltr,
        "无 provides 作用域默认 Ltr"
    );
}

// ═══════════════════════════════════════════════════════════
// P3-1 Skip-restore robustness tests (structural signatures)
// ═══════════════════════════════════════════════════════════

/// T2: State-driven structural-change regression — an if branch added/removed (show_b State) → root Enters and rebuilds,
/// position A must not reuse B's cache, and no leftovers remain after B is removed.
#[test]
fn test_skip_recovery_structure_change_by_state() {
    let mut composer = Composer::new();
    let holder = std::cell::RefCell::new(None::<State<bool>>);

    let build = |composer: &mut Composer, holder: &std::cell::RefCell<Option<State<bool>>>| {
        composer.compose(|ctx| {
            let show_b = ctx.remember(|| true);
            *holder.borrow_mut() = Some(show_b.clone());
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    // A leaf (always present)
                    {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new());
                        ctx.end_node();
                    }
                    // B branch (controlled by show_b)
                    if show_b.get() {
                        let k = ctx.next_key();
                        ctx.start_leaf(k, Modifier::new().size(100.0, 50.0));
                        ctx.end_node();
                    }
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer, &holder);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].children.len(),
        2,
        "帧1 应有 A+B 两个 leaf"
    );

    // Frame 2: show_b=false (State-driven → root Enter → content reruns → the B branch is not built)
    holder.borrow().as_ref().unwrap().set(false);
    build(&mut composer, &holder);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].children.len(),
        1,
        "帧2 应只剩 A（B 移除）"
    );
    // A is kept normally; it must not reuse B's cache (B's size 100x50)
    let a = composer.arena_nodes()[r].children[0];
    assert!(
        composer.arena_nodes()[a].measured_size.width < 100.0,
        "A 不应复用 B 的缓存（B 的 width=100 不应出现在 A）——width={}",
        composer.arena_nodes()[a].measured_size.width
    );

    // Frame 3: B is restored
    holder.borrow().as_ref().unwrap().set(true);
    build(&mut composer, &holder);
    let r = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[r].children.len(),
        2,
        "帧3 应恢复 A+B"
    );
}

/// `SlotTable::slot_count_bound` must be an UPPER bound on what materialize builds.
///
/// Two `Vec::reserve` calls are sized from it — the layout arena in `materialize` and the live-key set
/// in `collect_live_keys` — and both are only worth anything if the number is at least as large as what
/// is about to be built. The first version of this test's target read `root_slot.children_count`, which
/// `end_slot` maintains for every slot EXCEPT the root (nothing ever ends the root), so it held its
/// constructor value of 1: both reserves asked for two elements and neither ever did anything, while
/// the hasher that shipped with them took the credit. This asserts the bound against the tree that
/// materialize actually produced, which is the property the callers rely on.
#[test]
fn test_slot_count_bound_is_an_upper_bound_on_materialized_nodes() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    for rows in [1usize, 8, 64] {
        composer.compose(|ctx| {
            let key = ctx.next_key();
            // The container carries a size that CHANGES with `rows`, which is what makes it Enter: with
            // an unchanged parameter the group Skips and the leaves below are never composed — a first
            // version of this test built 2 nodes for all three shapes and therefore asserted nothing.
            match ctx.start_restartable_group(
                key,
                Modifier::new().size(100.0 + rows as f32, 100.0),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    for _ in 0..rows {
                        let leaf = ctx.next_key();
                        ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                        ctx.end_node();
                    }
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(constraints);
        let bound = composer.slot_table.slot_count_bound();
        let built = composer.arena.nodes.len();
        assert!(
            built > rows,
            "{rows} rows: materialize built only {built} nodes — the frame skipped, so this test would \
             assert nothing (its first version did exactly that)"
        );
        assert!(
            bound >= built,
            "{rows} rows: the bound says {bound} nodes but materialize built {built} — a reserve sized \
             from it asks for less than the frame needs, which is how both of this round's reserves came \
             out as no-ops"
        );
        // And it must still be a BOUND, not a constant: the slot tree for N leaves holds the container,
        // the leaves, and the group's own slot.
        assert!(
            bound <= built * 2 + 4,
            "{rows} rows: the bound ({bound}) is far above what was built ({built}) — it is meant to be \
             the slot tree's node count, not a constant"
        );
    }
}

/// A slot whose key moved to a different index among its siblings keeps its slots — the reorder case.
///
/// `start_slot` used to look for a matching key only AT the current index (or a sibling whose path-hash
/// prefix matched there) and otherwise truncated the parent's children from that index. Statement
/// order cannot change on its own, so the only way a key arrives at an index it did not occupy is an
/// explicit `ctx.key` list that reordered — and there the truncation threw away exactly the slots the
/// key exists to keep. Measured with this shape, two keyed subtrees swapped: both were recreated on
/// every flip.
///
/// Teeth: drop the keyed lookup (keep only the index match) and `created` counts 4 instead of 2.
#[test]
fn a_keyed_sibling_that_moves_keeps_its_slots() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 400.0, 0.0, 400.0);
    let reversed = State::new(false);
    let flag = reversed.clone();
    let created = std::cell::Cell::new(0u32);

    let mut recompose = |composer: &mut Composer, created: &std::cell::Cell<u32>| {
        composer.compose(|ctx| {
            let flip = flag.get();
            let order: [u64; 2] = if flip { [2, 1] } else { [1, 2] };
            for id in order {
                ctx.key(id, |ctx| {
                    let key = ctx.next_key();
                    match ctx.start_restartable_group(
                        key,
                        Modifier::new(),
                        crate::layout::box_layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let _ = ctx.remember(|| created.set(created.get() + 1));
                        }
                    }
                    ctx.end_restartable_group();
                });
            }
        });
        composer.layout(constraints);
    };

    recompose(&mut composer, &created);
    assert_eq!(created.get(), 2, "two keyed subtrees, one slot each");
    reversed.set(true);
    recompose(&mut composer, &created);
    assert_eq!(
        created.get(),
        2,
        "the order flipped and both kept their slots"
    );
    reversed.set(false);
    recompose(&mut composer, &created);
    assert_eq!(created.get(), 2, "…and back");
}

/// `keyed_range` is the loop form of `ctx.key`: the same prefix/index pair keeps each child's slots
/// across frames instead of assigning them by position.
#[test]
fn keyed_range_keeps_each_indexed_child_s_slots() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 400.0, 0.0, 400.0);
    let created = std::cell::Cell::new(0u32);

    let mut frame = |composer: &mut Composer| {
        composer.compose(|ctx| {
            ctx.keyed_range("range", 3, |ctx, index| {
                let key = ctx.next_key();
                match ctx.start_restartable_group(
                    key,
                    Modifier::new(),
                    crate::layout::box_layout::BoxLayout::new(),
                ) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        let _ = ctx.remember(|| {
                            assert!(index < 3);
                            created.set(created.get() + 1);
                        });
                    }
                }
                ctx.end_restartable_group();
            });
        });
        composer.layout(constraints);
    };

    frame(&mut composer);
    assert_eq!(created.get(), 3, "one slot for each index");
    frame(&mut composer);
    assert_eq!(
        created.get(),
        3,
        "the same prefix/index pairs keep their slots"
    );
}

/// The generic iterator form keys by item identity; reversing the iterator must not recreate
/// the children.
#[test]
fn keyed_for_each_keeps_item_identity_when_the_order_changes() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 400.0, 0.0, 400.0);
    let reversed = State::new(false);
    let flag = reversed.clone();
    let created = std::cell::Cell::new(0u32);

    let mut frame = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let mut items = vec![("a", 1), ("b", 2)];
            if flag.get() {
                items.reverse();
            }
            ctx.keyed_for_each(
                items,
                |item| item.0,
                |ctx, item| {
                    let key = ctx.next_key();
                    match ctx.start_restartable_group(
                        key,
                        Modifier::new(),
                        crate::layout::box_layout::BoxLayout::new(),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            let _ = ctx.remember(|| {
                                assert!(item.1 > 0);
                                created.set(created.get() + 1);
                            });
                        }
                    }
                    ctx.end_restartable_group();
                },
            );
        });
        composer.layout(constraints);
    };

    frame(&mut composer);
    assert_eq!(created.get(), 2, "one slot for each item");
    reversed.set(true);
    frame(&mut composer);
    assert_eq!(created.get(), 2, "the reversed items keep their keys");
}

/// A slot can survive a compose UNVISITED and outside a skipped subtree, so `collect_live_keys` is
/// not equivalent to "every slot in the tree".
///
/// That equivalence is tempting: the live-key set costs a ~4000-insert walk per frame at 800 rows, all
/// to answer a handful of lookups, and if the tree only ever held live slots the set could be replaced
/// by recording the keys that LEAVE the tree (a rare, small event). This test is the reason that
/// replacement is not safe, and its shape is the point: the tree below shrinks an INNER group's
/// contents while the outer group re-enters. The outer group's own pruning only drops its direct
/// children, and the inner group's slot was visited, so the extra leaves stay in the tree with nothing
/// to prune them.
///
/// The number has to be read DURING the frame (`Composer::live_residue` is captured by `compose`
/// itself): materialize consumes the `desc`/`skip_modifier` markers that identify a skipped subtree, so
/// the same tree counted afterwards looks like it has far more residue than it did while composing —
/// which is exactly how a first version of this test came out with 9 slots that were all live.
#[test]
fn test_live_keys_exclude_unvisited_slots() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let tick = State::new(0i32);
    let holder = std::cell::RefCell::new((0u32, 0u32));

    // `outer` re-enters every frame (it reads `tick`); inside it a SCOPE emits a variable number of
    // leaves. A scope is the interesting container: it is visited and never skips, and unlike a
    // restartable group it does not prune its children either (`end_scope` is `end_slot`), so nothing
    // on the path drops the leaves that stopped being composed.
    let build = |composer: &mut Composer, holder: &std::cell::RefCell<(u32, u32)>| {
        let (groups, leaves) = *holder.borrow();
        composer.compose(|ctx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new())
            {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    let _ = tick.get();
                    for _ in 0..groups {
                        let _scope = ctx.start_scope_keyed(0x5C0FE0DE);
                        for _ in 0..leaves {
                            let leaf = ctx.next_key();
                            ctx.start_leaf(leaf, Modifier::new().size(10.0, 10.0));
                            ctx.end_node();
                        }
                        ctx.end_scope();
                    }
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(constraints);
    };

    // 3 groups x 3 leaves, then the interiors shrink to 1: the outer group re-enters, so nothing
    // skips its way out of being counted.
    *holder.borrow_mut() = (3, 3);
    tick.set(tick.get() + 1);
    build(&mut composer, &holder);
    assert_eq!(
        composer.live_residue, 0,
        "a frame with no leftovers has no residue"
    );

    *holder.borrow_mut() = (3, 1);
    tick.set(tick.get() + 1);
    build(&mut composer, &holder);
    assert_eq!(
        composer.live_residue, 0,
        "non-movable end_scope now prunes unvisited children immediately, leaving no stale residue"
    );
}

/// T3: direct verification of the structural signature — manually construct "cached children count != desc children count",
/// the materialize_node Skip restore should give up (rebuild + keep the key pending reclaim, preventing mismatches and leaks).
#[test]
fn test_skip_recovery_sig_mismatch_direct() {
    let mut composer = Composer::new();
    // Frame 1: root + 2 leaves
    composer.compose(|ctx| {
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
                {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
            }
        }
        ctx.end_restartable_group();
    });
    composer.layout(crate::layout::constraints::Constraints::new(
        0.0, 500.0, 0.0, 500.0,
    ));
    let old_root = composer.layout_root_idx().unwrap();
    let old_root_key = composer.arena_nodes()[old_root].slot_key;
    let leaf0_key = composer.arena_nodes()[composer.arena_nodes()[old_root].children[0]].slot_key;

    // Manually construct the Skip desc: root has only 1 child (2 children cached — signatures differ)
    let desc = crate::runtime::materialize::DescNode {
        key: old_root_key,
        skip: true,
        claimed: None,
        modifier: Modifier::new(),
        preserve_modifier: true,
        policy: None,
        on_remove: None,
        dirty: false,
        registrar: None,
        clear_registrar: false,
        focus_color: None,
        selection_color: None,
        composing_color: None,
        cursor_index: None,
        cursor_visible: None,
        cursor_visible_visual: None,
        cursor_callback: None,
        display_focused: None,
        ime_callback: None,
        ime_edit_callback: None,
        composing_range: None,
        direction: crate::layout::LayoutDirection::Ltr,
        leaf_updates: None,
        children: vec![crate::runtime::materialize::DescNode {
            key: leaf0_key,
            skip: true,
            claimed: None,
            modifier: Modifier::new(),
            preserve_modifier: true,
            policy: None,
            on_remove: None,
            dirty: false,
            registrar: None,
            clear_registrar: false,
            focus_color: None,
            selection_color: None,
            composing_color: None,
            cursor_index: None,
            cursor_visible: None,
            cursor_visible_visual: None,
            cursor_callback: None,
            display_focused: None,
            ime_callback: None,
            ime_edit_callback: None,
            composing_range: None,
            direction: crate::layout::LayoutDirection::Ltr,
            leaf_updates: None,
            children: vec![],
        }],
    };
    composer.arena.root = None; // simulating the start of a new frame's materialization
    let new_root =
        crate::runtime::materialize::materialize_node(&mut composer, desc, None).unwrap();

    // Assert: signatures differ → rebuild (new_root != old_root) instead of restoring the cache
    assert_ne!(new_root, old_root, "签名不等应重建而非恢复缓存");
    // the old root is not reused (not in reused_nodes); its key stays in prev_node_by_key (freed at the end of compose)
    assert!(
        !composer.reused_nodes.contains(old_root),
        "旧节点不应标记复用（待回收）"
    );
    assert!(
        composer.prev_node_by_key.contains_key(&old_root_key),
        "key 应保留待回收（否则旧节点 arena 泄漏）"
    );
}

/// A skipped subtree whose slots are all inert is claimed in place, and the shape is verified.
///
/// The claim is what makes an idle frame cheap (`docs/benchmarks.md`), and its whole safety rests on
/// `try_claim_skipped_subtree`'s walk: the arena must hold exactly this subtree, node for node. These
/// two tests pin both halves — that the claim fires on an idle frame, and that a stale arena shape
/// makes it BAIL rather than keep a tree that no longer matches the slots.
#[test]
fn test_skipped_subtree_is_claimed_in_place() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new())
            {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    for _ in 0..3 {
                        let leaf = ctx.next_key();
                        ctx.start_leaf(leaf, Modifier::new().size(20.0, 10.0));
                        ctx.end_node();
                    }
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(constraints);
    };

    build(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let kids: Vec<usize> = composer.arena_nodes()[root].children.clone();
    assert_eq!(
        kids.len(),
        3,
        "precondition: three leaves under the container"
    );
    assert_eq!(composer.skip_claims, 0, "frame 1 entered: nothing to claim");

    // Frame 2: the container's slot is clean and nothing reads state → it Skips with every slot inert.
    build(&mut composer);
    assert_eq!(
        composer.skip_claims, 1,
        "the skipped subtree must be claimed in place"
    );
    let root2 = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[root2].children,
        kids,
        "the claimed subtree is the SAME nodes in the SAME order (nothing was rebuilt)"
    );

    // Frame 3: still idle → claimed again (the claim leaves the slots in the state it found them).
    build(&mut composer);
    assert_eq!(composer.skip_claims, 1, "a second idle frame claims again");
}

/// A stale arena shape must make the claim bail — and the fallback must repair the tree.
///
/// This is the failure the whole verification exists for: if the arena no longer matches the slot
/// tree, keeping it in place would render a structure that the slots do not describe. Corrupting the
/// arena by hand is the only way to reach that state deliberately.
#[test]
fn test_stale_arena_shape_makes_the_claim_bail() {
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 500.0, 0.0, 500.0);
    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(key, Modifier::new(), crate::layout::BoxLayout::new())
            {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    for i in 0..2 {
                        let leaf = ctx.next_key();
                        // Distinct keys of the same shape, so a reorder is the only difference.
                        ctx.start_leaf(leaf, Modifier::new().size(20.0 + i as f32, 10.0));
                        ctx.end_node();
                    }
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(constraints);
    };

    build(&mut composer);
    build(&mut composer);
    assert_eq!(
        composer.skip_claims, 1,
        "precondition: the idle frame claims"
    );

    // Corrupt the arena: swap the container's two children. The slots still say [a, b].
    let root = composer.layout_root_idx().unwrap();
    let before: Vec<usize> = composer.arena_nodes()[root].children.clone();
    assert_eq!(before.len(), 2);
    {
        let nodes = composer.arena_nodes_mut();
        nodes[root].children.swap(0, 1);
    }

    // The next idle frame must notice and rebuild from the slots instead of trusting the arena.
    build(&mut composer);
    assert!(
        composer.skip_claim_bails >= 1,
        "a shape mismatch must reject the container's claim"
    );
    let root = composer.layout_root_idx().unwrap();
    assert_eq!(
        composer.arena_nodes()[root].children,
        before,
        "the fallback rebuilds the children in SLOT order (the corruption is repaired)"
    );
    // The two leaves are inert subtrees in their own right and are still claimed — the rejection is
    // per subtree, which is what keeps a single stale subtree from costing the whole frame.
    assert_eq!(
        composer.skip_claims, 2,
        "the leaves are claimed even though their parent bailed"
    );
}

/// T4: same count, different content (A→B at the same position) — keep the restore (Compose's positional-reuse semantics; no forced Enter)
#[test]
fn test_skip_recovery_same_count_different_content() {
    let mut composer = Composer::new();
    let content = std::cell::Cell::new(0u32);

    let build = |composer: &mut Composer, content: &std::cell::Cell<u32>| {
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            match ctx.start_restartable_group(
                root_key,
                Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    // a single leaf at the same position (count always 1) — content controlled by the cell (no state driving it)
                    let _ = content.get();
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
    };

    build(&mut composer, &content);
    // Frame 2: the content cell changes but no state notify → slot clean + same parameters → Skip (restore)
    content.set(1);
    build(&mut composer, &content);
    // Key assertion: frame 2 is all Skip (clean count > 0) — same count, same position keeps the restore (Compose semantics)
    assert!(
        composer.compose_clean_count > 0,
        "数量相同内容不同应保持 Skip（clean_count={}）",
        composer.compose_clean_count
    );
}

// ═══════════════════════════════════════════════════════════
// app_root! root-entry macro — stable key tests (T7)
// ═══════════════════════════════════════════════════════════

/// T7: under app_root! coverage, component call sites inside the root closure get statement-level stable keys —
/// after if-branch structural additions/removals, a component at the same position keeps its key and remember state.
#[test]
fn test_app_root_stable_keys_across_structure_change() {
    let mut composer = Composer::new();
    let show_holder = std::cell::RefCell::new(None::<State<bool>>);
    // Record component B's key (asserted across frames)
    let b_key = std::cell::Cell::new(None::<u64>);

    // the root entry uses app_root! (the macro injects statement-level keys — call sites in the root closure are stable)
    let root = crate::app_root!(|ctx: &mut ComposeCtx| {
        let show = ctx.remember(|| true);
        *show_holder.borrow_mut() = Some(show.clone());
        let root_key = ctx.next_key();
        match ctx.start_restartable_group(
            root_key,
            Modifier::new(),
            crate::layout::BoxLayout::new(),
        ) {
            crate::runtime::composer::GroupStatus::Skip => {}
            crate::runtime::composer::GroupStatus::Enter => {
                // component A (wrapped in an if branch — the structural-change scenario)
                if show.get() {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                }
                // component B (always present — its key should stay stable across structural changes)
                let k2 = ctx.next_key();
                ctx.start_leaf(k2, Modifier::new().size(50.0, 20.0));
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    });

    let build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            root(ctx);
        });
        composer.layout(crate::layout::constraints::Constraints::new(
            0.0, 500.0, 0.0, 500.0,
        ));
        // record the slot_key of component B (the last leaf)
        let r = composer.layout_root_idx().unwrap();
        let children = composer.arena_nodes()[r].children.clone();
        let b = children[children.len() - 1];
        b_key.set(Some(composer.arena_nodes()[b].slot_key));
    };

    // Frame 1: [A, B]
    build(&mut composer);
    let k1 = b_key.get().unwrap();
    // the show state id (asserted to persist across frames)
    let show_id = show_holder.borrow().as_ref().unwrap().id();

    // Frame 2: show=false → [B] (A removed — a structural change).
    // ⚠ seq positionalization (plan B): B's seq = its sibling index — after A is removed, B goes from index 1 to 0
    // → key changes → B's leaf is rebuilt. This is a known boundary of structural change (start itself is skipped)
    // (Compose's group-stack position has the same semantics: structural change = position memory reset); B is stateless, so the rebuild has no
    // visual impact. show's remember is outside the if (the root closure's first statement, index always 0) → still stable.
    show_holder.borrow().as_ref().unwrap().set(false);
    build(&mut composer);
    let k2 = b_key.get().unwrap();
    // the B node still exists (a leaf after the rebuild)
    assert!(b_key.get().is_some(), "B 组件应存在（重建）");

    // Frame 3: show=true → [A, B] (A restored — B's index returns to 1)
    show_holder.borrow().as_ref().unwrap().set(true);
    build(&mut composer);
    let k3 = b_key.get().unwrap();
    assert_eq!(
        k1, k3,
        "A 恢复后 B 的 key 应回到帧1 值（index 回到 1）——key 由兄弟位置决定"
    );

    // the remember state (show) persists across structural changes (the same State id — the root closure's first statement has a stable index)
    assert_eq!(
        show_holder.borrow().as_ref().unwrap().id(),
        show_id,
        "remember 状态应跨结构变化保留（语句级 key 稳定）"
    );
}

/// Regression (direct verification of the original bug from doc 1.3): **remember additions/removals inside a conditional branch do not affect
/// the remembers of statements outside the branch** — statement ids are fixed at compile time + per-base independent counting:
/// the if branch's (statement 1) remembers count under their own base, while a (statement 0) / c (statement 2)
/// have independent bases — toggling show shifts the ordinals inside the if without touching a/c's keys.
#[test]
fn test_conditional_branch_remember_does_not_drift_siblings() {
    let mut composer = Composer::new();
    let show = crate::runtime::state::State::new(true);
    let a_holder = std::cell::RefCell::new(None::<crate::runtime::state::State<i32>>);
    let b_holder = std::cell::RefCell::new(None::<crate::runtime::state::State<i32>>);
    let c_holder = std::cell::RefCell::new(None::<crate::runtime::state::State<i32>>);

    let build = |composer: &mut Composer| {
        composer.compose(crate::compose!(|ctx| {
            let a = ctx.remember(|| 0i32); // statement 0
            *a_holder.borrow_mut() = Some(a.clone());
            if show.get() {
                // remember inside statement 1 (injected by the if) — the whole branch is added/removed when show toggles
                let b = ctx.remember(|| 1i32);
                *b_holder.borrow_mut() = Some(b.clone());
            }
            let c = ctx.remember(|| 2i32); // statement 2 — independent base
            *c_holder.borrow_mut() = Some(c.clone());
        }));
    };

    // Frame 1: show=true — a/c plus b inside the if are all created
    build(&mut composer);
    let a1 = a_holder.borrow().clone().unwrap().id();
    let b1 = b_holder.borrow().clone().unwrap().id();
    let c1 = c_holder.borrow().clone().unwrap().id();

    // Frame 2: show=false — the if branch's remember disappears (structural change) → the ordinals inside the if shift
    show.set(false);
    build(&mut composer);
    let a2 = a_holder.borrow().clone().unwrap().id();
    let c2 = c_holder.borrow().clone().unwrap().id();
    assert_eq!(
        a1, a2,
        "a（语句 0）的 State 应跨 if 分支增删保留——跨语句不漂移"
    );
    assert_eq!(
        c1, c2,
        "c（语句 2）的 State 应跨 if 分支增删保留——跨语句不漂移"
    );

    // Frame 3: show=true — b is restored (a new State — structural change = reset, as intended)
    show.set(true);
    build(&mut composer);
    let a3 = a_holder.borrow().clone().unwrap().id();
    let b3 = b_holder.borrow().clone().unwrap().id();
    let c3 = c_holder.borrow().clone().unwrap().id();
    assert_eq!(a1, a3, "a 恢复帧仍应保留");
    assert_eq!(c1, c3, "c 恢复帧仍应保留");
    assert_ne!(b1, b3, "b must be recreated after leaving and re-entering the branch");
}

#[test]
fn conditional_forget_runs_on_branch_exit_and_scope_prunes_unvisited_children() {
    use std::sync::{Arc, Mutex};
    let mut composer = Composer::new();
    let show = crate::runtime::state::State::new(true);
    let log = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let build = |composer: &mut Composer| {
        let log = log.clone();
        let show = show.clone();
        composer.compose(crate::compose!(|ctx| {
            let _scope = ctx.start_scope_callchain(0xB100_0001);
            if show.get() {
                let log_a = log.clone();
                ctx.remember_on_forget(move || log_a.lock().unwrap().push("branch_a"));
                let log_b = log.clone();
                ctx.remember_on_forget(move || log_b.lock().unwrap().push("branch_b"));
                let _child = ctx.start_scope_callchain(0xB100_0002);
                let log_c = log.clone();
                ctx.remember_on_forget(move || log_c.lock().unwrap().push("child_scope"));
            }
        }));
    };
    build(&mut composer);
    assert!(log.lock().unwrap().is_empty(), "active branch must not run forgets");
    // Leaving the branch must run child-scope forget and branch forgets in reverse order.
    show.set(false);
    build(&mut composer);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["child_scope", "branch_b", "branch_a"]
    );
    // Re-entering and exiting again confirms fresh registration works cleanly.
    log.lock().unwrap().clear();
    show.set(true);
    build(&mut composer);
    assert!(log.lock().unwrap().is_empty());
    show.set(false);
    build(&mut composer);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["child_scope", "branch_b", "branch_a"]
    );
}

/// Semantic boundary verification (not a bug — Compose behaves the same): **within the same statement**, a change in the remember count
/// → ordinals shift → state resets (predictable). Documented explicitly so it is not mistaken for a drift bug.
#[test]
fn test_same_stmt_remember_count_change_resets() {
    let mut composer = Composer::new();
    let show_extra = crate::runtime::state::State::new(true);
    let first_holder = std::cell::RefCell::new(None::<crate::runtime::state::State<i32>>);

    let build = |composer: &mut Composer| {
        composer.compose(crate::compose!(|ctx| {
            if show_extra.get() {
                // two remembers in the same statement — the count changes with show_extra
                let _x = ctx.remember(|| 1i32); // seq 0
                let y = ctx.remember(|| 2i32); // seq 1
                *first_holder.borrow_mut() = Some(y.clone());
            } else {
                let y = ctx.remember(|| 2i32); // only one remains — seq 0 (x's former slot)
                *first_holder.borrow_mut() = Some(y.clone());
            }
        }));
    };

    build(&mut composer);
    let id1 = first_holder.borrow().clone().unwrap().id();
    // the remember count in the same statement goes 2→1 → ordinals shift → y gets x's former key → State resets
    show_extra.set(false);
    build(&mut composer);
    let id2 = first_holder.borrow().clone().unwrap().id();
    assert_ne!(
        id1, id2,
        "同语句内 remember 数量变化 = 序号平移 = 重置（Compose 语义，非漂移 bug——明确记录）"
    );
}

mod derived_expression_tests {
    use super::*;
    use crate::layout::BoxLayout;
    use crate::layout::constraints::Constraints;
    use crate::modifier::Modifier;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn a_derived_value_reenters_its_reader_only_when_it_changes() {
        let source = crate::runtime::state::State::new(0.0f32);
        let owner_enters = Rc::new(Cell::new(0usize));
        let reader_enters = Rc::new(Cell::new(0usize));
        let source_in = source.clone();
        let owner_in = owner_enters.clone();
        let reader_in = reader_enters.clone();

        let mut composer = Composer::new();
        let mut frame = |composer: &mut Composer| {
            let source = source_in.clone();
            let owner = owner_in.clone();
            let reader = reader_in.clone();
            composer.compose(move |ctx: &mut ComposeCtx| {
                let owner_key = ctx.next_key();
                match ctx.start_restartable_group(owner_key, Modifier::new(), BoxLayout::new()) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        owner.set(owner.get() + 1);
                        // The derived expression, read in the owning scope.
                        let past = source.get() > 300.0;

                        // The reader: its only declared param is the DERIVED value.
                        let reader_key = ctx.next_key();
                        ctx.changed(&past);
                        match ctx.start_restartable_group(
                            reader_key,
                            Modifier::new(),
                            BoxLayout::new(),
                        ) {
                            GroupStatus::Skip => {}
                            GroupStatus::Enter => {
                                reader.set(reader.get() + 1);
                            }
                        }
                        ctx.end_restartable_group();
                    }
                }
                ctx.end_restartable_group();
            });
            // A group can only Skip when the previous frame left a cached subtree to restore.
            composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        };

        frame(&mut composer);
        assert_eq!(
            (owner_enters.get(), reader_enters.get()),
            (1, 1),
            "the first frame enters both"
        );

        // CONTROL: an idle frame Skips both, so the counts below mean something.
        frame(&mut composer);
        assert_eq!(
            (owner_enters.get(), reader_enters.get()),
            (1, 1),
            "CONTROL: an idle frame Skips"
        );

        // The source moves three times and the derived value stays false.
        for value in [10.0f32, 120.0, 299.0] {
            source.set(value);
            frame(&mut composer);
        }
        assert_eq!(
            owner_enters.get(),
            4,
            "the scope that owns the READ re-runs for every source change — that is the cost of a \
             derived expression, and what a `derivedStateOf`-style state object would avoid"
        );
        assert_eq!(
            reader_enters.get(),
            1,
            "but the reader must NOT re-run: its declared param never changed"
        );

        // The derived value flips.
        source.set(301.0);
        frame(&mut composer);
        assert_eq!(
            reader_enters.get(),
            2,
            "and it re-runs when the value it declared changes"
        );
        assert_eq!(owner_enters.get(), 5);
    }

    /// The flip side of the same rule, and why every component declares its params: a group that
    /// declares nothing and reads nothing is NEVER re-entered, so it keeps what it composed with even
    /// when the value it was built from changed in the scope above it.
    #[test]
    fn a_group_that_declares_nothing_keeps_what_it_was_built_with() {
        let source = crate::runtime::state::State::new(0.0f32);
        let enters = Rc::new(Cell::new(0usize));
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let source_in = source.clone();
        let enters_in = enters.clone();
        let seen_in = seen.clone();

        let mut composer = Composer::new();
        let mut frame = |composer: &mut Composer| {
            let source = source_in.clone();
            let enters = enters_in.clone();
            let seen = seen_in.clone();
            composer.compose(move |ctx: &mut ComposeCtx| {
                let value = source.get();
                let key = ctx.next_key();
                // NOTE: no `ctx.changed(&value)` — this is the mistake this test records.
                match ctx.start_restartable_group(key, Modifier::new(), BoxLayout::new()) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        enters.set(enters.get() + 1);
                        seen.borrow_mut().push(value);
                    }
                }
                ctx.end_restartable_group();
            });
            composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        };

        frame(&mut composer);
        source.set(42.0);
        frame(&mut composer);

        assert_eq!(
            seen.borrow().as_slice(),
            &[0.0],
            "a group with no declared params is not re-entered, so it keeps the value it composed \
             with — declaring what you read is what makes a component update"
        );
        assert_eq!(enters.get(), 1);
    }
}

/// A remembered handle is slot-owned: `init` runs once, and every later composition of the same call
/// site gets the same instance rather than a fresh one wrapped in `State`.
#[test]
fn remember_value_keeps_the_same_handle_and_initializes_once() {
    use crate::composable;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    thread_local! {
        static INITS: Cell<u32> = const { Cell::new(0) };
        static SEEN: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    #[composable]
    fn host(ctx: &mut ComposeCtx) {
        let handle: Rc<Cell<u32>> = ctx.remember_value(|| {
            INITS.with(|count| count.set(count.get() + 1));
            Rc::new(Cell::new(0))
        });
        handle.set(handle.get() + 1);
        SEEN.with(|seen| seen.borrow_mut().push(handle.get()));
    }

    INITS.with(|count| count.set(0));
    SEEN.with(|seen| seen.borrow_mut().clear());
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);
    for _ in 0..3 {
        composer.compose(|ctx| host(ctx));
        composer.layout(constraints);
    }

    assert_eq!(
        INITS.with(|count| count.get()),
        1,
        "init runs once per slot"
    );
    assert_eq!(
        SEEN.with(|seen| seen.borrow().clone()),
        vec![1, 2, 3],
        "the same handle carries its counter across recompositions"
    );
}

/// The keyed form ignores the statement ordinal, so changing the key re-initializes on purpose.
#[test]
fn remember_value_at_key_reinitializes_when_the_key_changes() {
    use crate::composable;
    use std::cell::Cell;

    thread_local! {
        static INITS: Cell<u32> = const { Cell::new(0) };
    }

    #[composable]
    fn host(ctx: &mut ComposeCtx, key: u64) {
        let value: u64 = ctx.remember_value_at_key(key, || {
            INITS.with(|count| count.set(count.get() + 1));
            key
        });
        assert_eq!(
            value, key,
            "the stored value follows the key it was built for"
        );
    }

    INITS.with(|count| count.set(0));
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);

    composer.compose(|ctx| host(ctx, 10));
    composer.layout(constraints);
    composer.compose(|ctx| host(ctx, 10));
    composer.layout(constraints);
    assert_eq!(
        INITS.with(|count| count.get()),
        1,
        "an unchanged key keeps the value"
    );

    composer.compose(|ctx| host(ctx, 11));
    composer.layout(constraints);
    assert_eq!(
        INITS.with(|count| count.get()),
        2,
        "a new key initializes again"
    );
}

/// Two `remember_value` calls in one statement must not share a slot (the ordinal disambiguates them).
#[test]
fn sibling_remember_value_calls_in_one_statement_stay_distinct() {
    use crate::composable;
    use std::cell::RefCell;

    thread_local! {
        static SEEN: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
    }

    #[composable]
    fn host(ctx: &mut ComposeCtx) {
        let pair: (u32, u32) = (ctx.remember_value(|| 1), ctx.remember_value(|| 2));
        SEEN.with(|seen| seen.borrow_mut().push(pair));
    }

    SEEN.with(|seen| seen.borrow_mut().clear());
    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);
    for _ in 0..2 {
        composer.compose(|ctx| host(ctx));
        composer.layout(constraints);
    }

    assert_eq!(
        SEEN.with(|seen| seen.borrow().clone()),
        vec![(1, 2), (1, 2)],
        "each call site keeps its own value"
    );
}

/// A cache hit does not run the closure, so the reads it made earlier have to be re-registered by hand.
/// Without that, a composition reading a cached `DerivedValue` would never be invalidated again.
#[test]
fn a_derived_value_cache_hit_still_registers_the_read() {
    use crate::components::text::Text;
    use crate::composable;
    use crate::runtime::state::{DerivedValue, State};

    #[composable]
    fn host(ctx: &mut ComposeCtx, value: &DerivedValue<f32>) {
        Text::new(format!("{}", value.get())).build(ctx);
    }

    let source = State::new(1.0f32);
    let derived = DerivedValue::new({
        let source = source.clone();
        move || source.get() * 2.0
    });
    // Warm the cache outside any composition, so the pass below is a pure hit.
    assert_eq!(derived.get(), 2.0);

    let mut composer = Composer::new();
    let constraints = crate::layout::constraints::Constraints::new(0.0, 800.0, 0.0, 600.0);
    composer.compose(|ctx| host(ctx, &derived));
    composer.layout(constraints);

    let expected = source.state_id();
    assert!(
        composer
            .compose_slot_reads
            .values()
            .any(|ids| ids.contains(&expected)),
        "a cache hit must re-register the states the computation read"
    );
}

mod cleanup_tests {
    use super::*;
    use crate::runtime::state::State;
    use std::sync::{Arc, Mutex};

    /// Compose runs forgotten callbacks in reverse order of registration: the thing set up last is
    /// torn down first. The slot used to keep them in a `HashMap`, whose iteration order made the
    /// relative order of two dependent cleanups effectively random.
    #[test]
    fn forgotten_callbacks_run_in_reverse_registration_order() {
        let log: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let show = State::new(true);
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            if show.get() {
                // A real container, so the removal pass truncates its slot subtree instead of
                // leaving the callbacks on the root slot until the whole composer is dropped.
                crate::layout::Column::new().build(ctx, |ctx| {
                    let first = log.clone();
                    ctx.remember_on_forget(move || first.lock().unwrap().push("first"));
                    let second = log.clone();
                    ctx.remember_on_forget(move || second.lock().unwrap().push("second"));
                });
            }
        });
        assert!(
            log.lock().unwrap().is_empty(),
            "nothing is forgotten while the branch lives"
        );

        show.set(false);
        composer.compose(|_ctx| {});
        assert_eq!(*log.lock().unwrap(), vec!["second", "first"]);
    }

    /// A cleanup is user code. Running it mid-pass let a write it made feed the very pass that was
    /// tearing it down; queued for the commit drain, the write is next-pass input.
    #[test]
    fn a_cleanup_write_is_only_visible_to_the_next_pass() {
        let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
        let show = State::new(true);
        let published = State::new(false);
        let mut composer = Composer::new();

        composer.compose(|ctx| {
            seen.lock().unwrap().push(published.get());
            if show.get() {
                crate::layout::Column::new().build(ctx, |ctx| {
                    let published = published.clone();
                    ctx.remember_on_forget(move || published.set(true));
                });
            }
        });
        show.set(false);
        composer.compose(|ctx| {
            seen.lock().unwrap().push(published.get());
        });
        assert_eq!(
            *seen.lock().unwrap(),
            vec![false, false],
            "the removal pass must not observe its own cleanup"
        );

        composer.compose(|ctx| {
            seen.lock().unwrap().push(published.get());
        });
        assert_eq!(*seen.lock().unwrap(), vec![false, false, true]);
    }

    /// One panicking cleanup must not strand the rest: they were already taken out of the queue, so
    /// a plain loop would drop them unrun. The panic still reaches the caller, after every other
    /// cleanup has had its turn.
    #[test]
    fn a_panicking_cleanup_does_not_strand_the_others() {
        let ran: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let show = State::new(true);
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            if show.get() {
                crate::layout::Column::new().build(ctx, |ctx| {
                    let third = ran.clone();
                    ctx.remember_on_forget(move || third.lock().unwrap().push("third"));
                    let second = ran.clone();
                    ctx.remember_on_forget(move || second.lock().unwrap().push("second"));
                    ctx.remember_on_forget(|| panic!("cleanup exploded"));
                });
            }
        });

        show.set(false);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            composer.compose(|_ctx| {});
        }));
        assert!(outcome.is_err(), "the panic is still reported");
        assert_eq!(
            *ran.lock().unwrap(),
            vec!["second", "third"],
            "the panicking cleanup runs first (LIFO) and the other two still run"
        );
    }

    #[test]
    fn a_write_during_compose_keeps_a_newer_request_epoch_outstanding() {
        let mut composer = Composer::new();
        let counter: State<i32> = State::new(0);
        let writer = counter.clone();
        let reader = counter.clone();
        let write_during_pass = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag = write_during_pass.clone();
        let build = move |ctx: &mut ComposeCtx| {
            let value = reader.get();
            if flag.swap(false, std::sync::atomic::Ordering::AcqRel) {
                writer.set(value + 1);
            }
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new().size(10.0, 10.0));
            ctx.end_node();
        };
        composer.compose(build.clone());
        assert_eq!(counter.get(), 1, "the write during the pass landed");
        assert!(
            composer.acknowledged_request_epoch < composer.pending_states.request_epoch(),
            "a request enqueued while the pass ran is not covered by that pass's snapshot"
        );
        assert!(
            composer.pending_states.pending_ids().contains(&counter.signal_id()),
            "the state stays queued for the next pass"
        );
        composer.compose(build);
        assert_eq!(counter.get(), 1);
        assert_eq!(
            composer.acknowledged_request_epoch,
            composer.pending_states.request_epoch(),
            "a quiet pass acknowledges exactly the epoch it drained"
        );
        assert!(!composer.pending_states.pending_ids().contains(&counter.signal_id()));
    }

    /// Checks the section 2 ownership invariant: walking the children lists from the root reaches
    /// each live node exactly once, and every non-root live node names its structural parent
    /// through `parent_slot_key`.
    fn assert_structural_ownership(composer: &Composer, context: &str) {
        let nodes = &composer.arena.nodes;
        let Some(root) = composer.arena.root else {
            return;
        };
        let mut reaches = vec![0u32; nodes.len()];
        let mut stack = vec![root];
        while let Some(idx) = stack.pop() {
            reaches[idx] += 1;
            stack.extend(nodes[idx].children.iter().copied());
        }
        for (idx, count) in reaches.iter().enumerate() {
            assert!(
                *count <= 1,
                "{context}: node {idx} is reached {count} times from the root"
            );
        }
        for (idx, node) in nodes.iter().enumerate() {
            if reaches[idx] == 0 || idx == root {
                continue;
            }
            let Some(parent_key) = node.parent_slot_key else {
                panic!("{context}: live node {idx} has no parent_slot_key");
            };
            let parents: Vec<usize> = (0..nodes.len())
                .filter(|&p| reaches[p] > 0 && nodes[p].children.contains(&idx))
                .collect();
            assert_eq!(parents.len(), 1, "{context}: node {idx} must have one structural parent");
            assert_eq!(
                nodes[parents[0]].slot_key, parent_key,
                "{context}: node {idx} names the wrong parent"
            );
        }
        // The allocator must not offer a slot that a live node still occupies, and it must not
        // list one index twice.
        let mut freed = std::collections::HashSet::new();
        for &idx in &composer.arena.free {
            assert!(freed.insert(idx), "{context}: slot {idx} is free twice");
            assert_eq!(reaches[idx], 0, "{context}: free slot {idx} is still reachable");
        }
        // The reuse index describes exactly the live tree: one entry per reachable node, and each
        // entry resolves back to the node that owns the key.
        let live: Vec<usize> = (0..nodes.len()).filter(|&idx| reaches[idx] > 0).collect();
        assert_eq!(
            composer.prev_node_by_key.len(),
            live.len(),
            "{context}: the reuse index does not have one entry per live node"
        );
        for idx in live {
            let key = nodes[idx].slot_key;
            let resolved = composer
                .prev_node_by_key
                .get(&key)
                .and_then(|handle| handle.resolve(nodes));
            assert_eq!(
                resolved,
                Some(idx),
                "{context}: key {key:016x} does not resolve back to node {idx}"
            );
        }
    }

    #[test]
    fn structural_ownership_survives_insert_move_and_remove() {
        let mut composer = Composer::new();
        let order: State<Vec<u32>> = State::new(vec![1, 2, 3]);
        let source = order.clone();
        let build = move |ctx: &mut ComposeCtx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
            for id in source.get() {
                ctx.key(id, |ctx| {
                    let leaf = ctx.next_key();
                    ctx.start_leaf(leaf, Modifier::new().size(40.0, 10.0));
                    ctx.end_node();
                });
            }
            ctx.end_node();
        };
        composer.compose(build.clone());
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        assert_structural_ownership(&composer, "initial");
        order.set(vec![3, 1, 4]);
        composer.compose(build.clone());
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        assert_structural_ownership(&composer, "after a move and an insert");
        order.set(vec![4]);
        composer.compose(build);
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        assert_structural_ownership(&composer, "after removals");
    }

    #[test]
    fn arena_invariants_survive_a_replaced_subcomposition() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;

        #[derive(Debug)]
        struct SubBox;
        impl MeasurePolicy for SubBox {
            fn measure(
                &self,
                _nodes: &mut Vec<LayoutNode>,
                _policies: &[Box<dyn MeasurePolicy>],
                _children: &[usize],
                constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                let size = crate::layout::subcompose::subcompose(constraints, |ctx| {
                    let key = ctx.next_key();
                    ctx.start_leaf(key, Modifier::new().size(25.0, 15.0));
                    ctx.end_node();
                });
                (size, Vec::new())
            }

            fn place(
                &self,
                _nodes: &mut Vec<LayoutNode>,
                _children: &[usize],
                _placements: &[Placement],
            ) {
            }
        }

        let mut composer = Composer::new();
        composer.compose(|ctx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
            let owner = ctx.next_key();
            ctx.start_container(owner, Modifier::new(), SubBox);
            ctx.end_node();
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        assert_structural_ownership(&composer, "after the first adoption");
        let root = composer.arena.root.unwrap();
        let owner = composer.arena.nodes[root].children[0];
        let first = composer.arena.nodes[owner]
            .subcomposed_child
            .expect("the parked content was adopted");
        assert!(composer.arena.nodes[owner].children.contains(&first));

        composer.layout(Constraints::new(0.0, 250.0, 0.0, 300.0));
        assert_structural_ownership(&composer, "after a replaced adoption");
        let second = composer.arena.nodes[owner]
            .subcomposed_child
            .expect("the replacement was adopted");
        assert_ne!(first, second, "the second layout adopts a new subtree");
        assert_eq!(
            composer.arena.free.iter().filter(|&&idx| idx == first).count(),
            1,
            "the replaced subtree is freed once the pass commits"
        );
    }

    #[test]
    fn a_policy_read_in_place_lands_in_the_place_read_set() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;

        #[derive(Debug)]
        struct ReadsInPlace {
            state: State<i32>,
        }
        impl MeasurePolicy for ReadsInPlace {
            fn measure(
                &self,
                _n: &mut Vec<LayoutNode>,
                _p: &[Box<dyn MeasurePolicy>],
                _c: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                (Size::new(50.0, 20.0), Vec::new())
            }
            fn place(&self, _n: &mut Vec<LayoutNode>, _c: &[usize], _p: &[Placement]) {
                let _ = self.state.get();
            }
        }

        let mut composer = Composer::new();
        let read = State::new(0i32);
        let policy_state = read.clone();
        composer.compose(|ctx| {
            let key = ctx.next_key();
            ctx.start_container(
                key,
                Modifier::new(),
                ReadsInPlace {
                    state: policy_state.clone(),
                },
            );
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        let root = composer.layout_root_idx().unwrap();
        let slot_key = composer.arena.nodes[root].slot_key;
        assert!(
            composer
                .place_slot_reads
                .get(&slot_key)
                .is_some_and(|reads| reads.contains(&read.signal_id())),
            "the read made inside place is recorded against the placing slot"
        );
        assert!(
            composer
                .layout_slot_reads
                .get(&slot_key)
                .is_none(),
            "a read made only inside place does not enter the measurement read graph"
        );
        assert!(
            composer
                .place_deps
                .get(&read.signal_id())
                .is_some_and(|keys| keys.contains(&slot_key)),
            "a placement-only read lands in the dedicated place_deps reverse table"
        );
        assert!(
            !composer.layout_deps.contains_key(&read.signal_id()),
            "a placement-only read does not enter the measure reverse table"
        );
        assert!(
            composer.place_slot_reads.values().all(|reads| reads.len() == 1),
            "no other slot has place reads"
        );

        read.set(1);
        composer.consume_layout_pending();
        assert!(
            composer.place_dirty_keys.contains(&slot_key),
            "the invalidation is classified as placement-only"
        );
        assert!(
            !composer.layout_dirty_keys.contains(&slot_key),
            "it is not classified as a measurement invalidation"
        );
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        assert!(
            composer.place_dirty_keys.is_empty(),
            "the layout pass consumes the classified keys"
        );
        assert!(
            composer
                .place_slot_reads
                .get(&slot_key)
                .is_some_and(|reads| reads.contains(&read.signal_id())),
            "the layout pass records the placement read again"
        );
    }

    #[test]
    fn a_policy_that_does_not_read_state_in_place_keeps_no_recipe() {
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
            for _ in 0..3 {
                let leaf = ctx.next_key();
                ctx.start_leaf(leaf, Modifier::new().size(40.0, 10.0));
                ctx.end_node();
            }
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        let root_idx = composer.layout_root_idx().unwrap();
        let root = &composer.arena.nodes[root_idx];
        assert_eq!(root.children.len(), 3);
        assert!(
            root.placements_cache.is_empty(),
            "a policy whose place reads no state cannot be place-only invalidated, so no recipe is kept"
        );
    }

    #[test]
    fn a_place_only_invalidation_replays_place_without_measuring() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct PlaceOffset {
            state: State<f32>,
            measured: Arc<AtomicUsize>,
            placed: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for PlaceOffset {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.measured.fetch_add(1, Ordering::Relaxed);
                let mut placements = Vec::new();
                for &child in children {
                    let (size, _) = crate::layout::node::measure_node(
                        nodes,
                        policies,
                        child,
                        Constraints::new(0.0, 50.0, 0.0, 20.0),
                    );
                    placements.push(Placement {
                        size,
                        position: crate::unit::Offset::ZERO,
                    });
                }
                (Size::new(100.0, 100.0), placements)
            }
            fn place(
                &self,
                nodes: &mut Vec<LayoutNode>,
                children: &[usize],
                placements: &[Placement],
            ) {
                self.placed.fetch_add(1, Ordering::Relaxed);
                let y = self.state.get();
                for (i, &child) in children.iter().enumerate() {
                    nodes[child].position =
                        crate::unit::Offset::new(placements[i].position.x, y);
                }
            }
        }

        let measured = Arc::new(AtomicUsize::new(0));
        let placed = Arc::new(AtomicUsize::new(0));
        let offset = State::new(0.0f32);
        let mut composer = Composer::new();
        let (state_for_compose, measured_for_compose, placed_for_compose) =
            (offset.clone(), measured.clone(), placed.clone());
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new(),
                PlaceOffset {
                    state: state_for_compose.clone(),
                    measured: measured_for_compose.clone(),
                    placed: placed_for_compose.clone(),
                },
            );
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 20.0));
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root_idx].children[0];
        assert_eq!(composer.arena.nodes[child].position.y, 0.0);
        assert_eq!(measured.load(Ordering::Relaxed), 1);
        let placed_once = placed.load(Ordering::Relaxed);
        let root_key = composer.arena.nodes[root_idx].slot_key;
        assert_eq!(
            composer.arena.nodes[root_idx].placements_cache.len(),
            1,
            "a policy that reads state in place keeps its recipe"
        );

        offset.set(30.0);
        composer.layout(bounds);
        assert_eq!(
            composer.arena.nodes[child].position.y, 30.0,
            "place replayed with the cached recipe reads the new offset"
        );
        assert_eq!(
            measured.load(Ordering::Relaxed), 1,
            "the placement-only pass did not measure again"
        );
        assert_eq!(
            placed.load(Ordering::Relaxed),
            placed_once + 1,
            "place ran exactly once more"
        );
        assert!(
            composer
                .place_slot_reads
                .get(&root_key)
                .is_some_and(|reads| reads.contains(&offset.signal_id())),
            "the placement read is still recorded after the replay"
        );
        assert!(
            !composer
                .layout_slot_reads
                .get(&root_key)
                .is_some_and(|reads| reads.contains(&offset.signal_id())),
            "the measurement read set is untouched"
        );
    }

    #[test]
    fn a_place_only_invalidation_skips_ancestor_measure_and_falls_back_on_baseline_change() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct CountingBox {
            measured: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for CountingBox {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.measured.fetch_add(1, Ordering::Relaxed);
                let mut placements = Vec::with_capacity(children.len());
                for &child in children {
                    let (size, _) = crate::layout::node::measure_node(
                        nodes,
                        policies,
                        child,
                        constraints,
                    );
                    placements.push(Placement {
                        size,
                        position: crate::unit::Offset::ZERO,
                    });
                }
                (Size::new(120.0, 120.0), placements)
            }
            fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], placements: &[Placement]) {
                for (i, &child) in children.iter().enumerate() {
                    nodes[child].position = placements[i].position;
                }
            }
        }

        #[derive(Debug)]
        struct PlaceChild {
            y_state: State<f32>,
            baseline_state: State<f32>,
            report_baseline: bool,
            measured: Arc<AtomicUsize>,
            placed: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for PlaceChild {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.measured.fetch_add(1, Ordering::Relaxed);
                let mut placements = Vec::with_capacity(children.len());
                for &child in children {
                    let (size, _) = crate::layout::node::measure_node(
                        nodes,
                        policies,
                        child,
                        Constraints::new(0.0, 60.0, 0.0, 20.0),
                    );
                    placements.push(Placement {
                        size,
                        position: crate::unit::Offset::ZERO,
                    });
                }
                (Size::new(80.0, 80.0), placements)
            }
            fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], _p: &[Placement]) {
                self.placed.fetch_add(1, Ordering::Relaxed);
                let y = self.y_state.get();
                for &child in children {
                    nodes[child].position = crate::unit::Offset::new(0.0, y);
                }
            }
            fn alignment_lines(
                &self,
                _nodes: &[LayoutNode],
                _children: &[usize],
            ) -> Option<Vec<(crate::layout::AlignmentLine, f32)>> {
                self.report_baseline.then(|| {
                    vec![(crate::layout::AlignmentLine::FIRST_BASELINE, self.baseline_state.get())]
                })
            }
        }

        let root_m = Arc::new(AtomicUsize::new(0));
        let mid_m = Arc::new(AtomicUsize::new(0));
        let child_m = Arc::new(AtomicUsize::new(0));
        let child_p = Arc::new(AtomicUsize::new(0));
        let y_state = State::new(0.0f32);
        let baseline_state = State::new(10.0f32);
        let mut composer = Composer::new();
        let (rm, mm, cm, cp, ys, bs) = (
            root_m.clone(),
            mid_m.clone(),
            child_m.clone(),
            child_p.clone(),
            y_state.clone(),
            baseline_state.clone(),
        );
        composer.compose(move |ctx| {
            let r = ctx.next_key();
            ctx.start_container(r, Modifier::new(), CountingBox { measured: rm.clone() });
            let m = ctx.next_key();
            ctx.start_container(m, Modifier::new(), CountingBox { measured: mm.clone() });
            let c = ctx.next_key();
            ctx.start_container(
                c,
                Modifier::new(),
                PlaceChild {
                    y_state: ys.clone(),
                    baseline_state: bs.clone(),
                    report_baseline: false,
                    measured: cm.clone(),
                    placed: cp.clone(),
                },
            );
            let l = ctx.next_key();
            ctx.start_leaf(l, Modifier::new().size(40.0, 20.0));
            ctx.end_node();
            ctx.end_node();
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 200.0, 0.0, 200.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let mid_idx = composer.arena.nodes[root_idx].children[0];
        let placed_idx = composer.arena.nodes[mid_idx].children[0];
        let leaf_idx = composer.arena.nodes[placed_idx].children[0];
        assert_eq!(root_m.load(Ordering::Relaxed), 1);
        assert_eq!(mid_m.load(Ordering::Relaxed), 1);
        assert_eq!(child_m.load(Ordering::Relaxed), 1);
        let placed_once = child_p.load(Ordering::Relaxed);

        // Plain placement change: ancestors MUST NOT re-measure.
        y_state.set(24.0);
        composer.layout(bounds);
        assert_eq!(composer.arena.nodes[leaf_idx].position.y, 24.0);
        assert_eq!(root_m.load(Ordering::Relaxed), 1, "root must skip measure");
        assert_eq!(mid_m.load(Ordering::Relaxed), 1, "mid ancestor must skip measure");
        assert_eq!(child_m.load(Ordering::Relaxed), 1, "placed node must skip measure");
        assert_eq!(child_p.load(Ordering::Relaxed), placed_once + 1);
        assert!(composer.place_dirty_keys.is_empty());
        assert!(composer.layout_dirty_keys.is_empty());

        // Same tree with baseline reporting: changing the inherited alignment line must fall back
        // to measuring ancestors so baseline-aligned parents re-run.
        let root_m2 = Arc::new(AtomicUsize::new(0));
        let mid_m2 = Arc::new(AtomicUsize::new(0));
        let child_m2 = Arc::new(AtomicUsize::new(0));
        let child_p2 = Arc::new(AtomicUsize::new(0));
        let y2 = State::new(0.0f32);
        let b2 = State::new(10.0f32);
        let mut c2 = Composer::new();
        let (rm2, mm2, cm2, cp2, y2c, b2c) = (
            root_m2.clone(),
            mid_m2.clone(),
            child_m2.clone(),
            child_p2.clone(),
            y2.clone(),
            b2.clone(),
        );
        c2.compose(move |ctx| {
            let r = ctx.next_key();
            ctx.start_container(r, Modifier::new(), CountingBox { measured: rm2.clone() });
            let m = ctx.next_key();
            ctx.start_container(m, Modifier::new(), CountingBox { measured: mm2.clone() });
            let c = ctx.next_key();
            ctx.start_container(
                c,
                Modifier::new(),
                PlaceChild {
                    y_state: y2c.clone(),
                    baseline_state: b2c.clone(),
                    report_baseline: true,
                    measured: cm2.clone(),
                    placed: cp2.clone(),
                },
            );
            let l = ctx.next_key();
            ctx.start_leaf(l, Modifier::new().size(40.0, 20.0));
            ctx.end_node();
            ctx.end_node();
            ctx.end_node();
            ctx.end_node();
        });
        c2.layout(bounds);
        assert_eq!(root_m2.load(Ordering::Relaxed), 1);
        assert_eq!(mid_m2.load(Ordering::Relaxed), 1);
        b2.set(18.0);
        c2.layout(bounds);
        assert_eq!(root_m2.load(Ordering::Relaxed), 2, "baseline change must re-measure root");
        assert_eq!(mid_m2.load(Ordering::Relaxed), 2, "baseline change must re-measure mid");
    }

    #[test]
    fn a_placement_only_replay_matches_a_full_measure() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct PlaceOffsetVersioned {
            state: State<f32>,
            version: State<f32>,
            measured: Arc<AtomicUsize>,
            placed: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for PlaceOffsetVersioned {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.measured.fetch_add(1, Ordering::Relaxed);
                let _ = self.version.get();
                let mut placements = Vec::new();
                for &child in children {
                    let (size, _) = crate::layout::node::measure_node(
                        nodes,
                        policies,
                        child,
                        Constraints::new(0.0, 50.0, 0.0, 20.0),
                    );
                    placements.push(Placement {
                        size,
                        position: crate::unit::Offset::ZERO,
                    });
                }
                (Size::new(100.0, 100.0), placements)
            }
            fn place(
                &self,
                nodes: &mut Vec<LayoutNode>,
                children: &[usize],
                placements: &[Placement],
            ) {
                self.placed.fetch_add(1, Ordering::Relaxed);
                let y = self.state.get();
                for (i, &child) in children.iter().enumerate() {
                    nodes[child].position =
                        crate::unit::Offset::new(placements[i].position.x, y);
                }
            }
        }

        let measured = Arc::new(AtomicUsize::new(0));
        let placed = Arc::new(AtomicUsize::new(0));
        let offset = State::new(0.0f32);
        let version = State::new(0.0f32);
        let mut composer = Composer::new();
        let (offset_for_compose, version_for_compose) = (offset.clone(), version.clone());
        let (measured_for_compose, placed_for_compose) = (measured.clone(), placed.clone());
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new(),
                PlaceOffsetVersioned {
                    state: offset_for_compose.clone(),
                    version: version_for_compose.clone(),
                    measured: measured_for_compose.clone(),
                    placed: placed_for_compose.clone(),
                },
            );
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 20.0));
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root_idx].children[0];
        assert_eq!(measured.load(Ordering::Relaxed), 1);

        offset.set(30.0);
        composer.layout(bounds);
        let replay_x = composer.arena.nodes[child].position.x;
        let replay_y = composer.arena.nodes[child].position.y;
        let replay_child_size = composer.arena.nodes[child].measured_size;
        let replay_root_size = composer.arena.nodes[root_idx].measured_size;
        assert_eq!(replay_y, 30.0);
        assert_eq!(
            measured.load(Ordering::Relaxed), 1,
            "the offset change was served by the replay alone"
        );

        // A state read inside measure forces the ordinary path for the same tree.
        version.set(1.0);
        composer.layout(bounds);
        assert_eq!(
            measured.load(Ordering::Relaxed), 2,
            "a measurement read forces a full measure"
        );
        assert_eq!(composer.arena.nodes[child].position.x, replay_x);
        assert_eq!(
            composer.arena.nodes[child].position.y, replay_y,
            "replayed placement matches the full-measure placement"
        );
        assert_eq!(composer.arena.nodes[child].measured_size, replay_child_size);
        assert_eq!(composer.arena.nodes[root_idx].measured_size, replay_root_size);
        assert_eq!(placed.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn a_layout_panic_restores_every_geometry_field_of_the_snapshot() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Debug)]
        struct GeometryOraclePolicy {
            arm: Arc<AtomicBool>,
        }
        impl MeasurePolicy for GeometryOraclePolicy {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                if self.arm.load(Ordering::Relaxed) {
                    let node = &mut nodes[children[0]];
                    node.measured_size = Size::new(777.0, 888.0);
                    node.position = crate::unit::Offset::new(13.0, 17.0);
                    node.focused = !node.focused;
                    node.scroll_viewport_height = 123.0;
                    node.scroll_viewport_width = 234.0;
                    node.scroll_content_height = 345.0;
                    node.scroll_content_width = 456.0;
                    node.scroll_reverse = !node.scroll_reverse;
                    node.subcomposed = !node.subcomposed;
                    panic!("geometry oracle");
                }
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 50.0, 0.0, 20.0),
                );
                (
                    Size::new(100.0, 100.0),
                    vec![Placement { size, position: crate::unit::Offset::ZERO }],
                )
            }
            fn place(
                &self,
                nodes: &mut Vec<LayoutNode>,
                children: &[usize],
                _placements: &[Placement],
            ) {
                if !self.arm.load(Ordering::Relaxed) {
                    let node = &mut nodes[children[0]];
                    node.position = crate::unit::Offset::new(3.0, 4.0);
                    node.focused = true;
                    node.scroll_viewport_height = 11.0;
                    node.scroll_viewport_width = 22.0;
                    node.scroll_content_height = 33.0;
                    node.scroll_content_width = 44.0;
                    node.scroll_reverse = true;
                    node.subcomposed = true;
                }
            }
        }

        for oracle in [false, true] {
        let arm = Arc::new(AtomicBool::new(false));
        let mut composer = Composer::new();
        composer.geometry_snapshot_oracle = oracle;
        let arm_for_compose = arm.clone();
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new(),
                GeometryOraclePolicy { arm: arm_for_compose.clone() },
            );
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 20.0));
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root_idx].children[0];
        let baseline = {
            let node = &composer.arena.nodes[child];
            (
                node.measured_size,
                node.position,
                node.focused,
                node.scroll_viewport_height,
                node.scroll_viewport_width,
                node.scroll_content_height,
                node.scroll_content_width,
                node.scroll_reverse,
                node.subcomposed,
            )
        };
        assert_eq!(baseline.1.x, 3.0);
        assert_eq!(baseline.1.y, 4.0);
        assert!(baseline.2, "the baseline has a focused child");
        assert_eq!(baseline.3, 11.0);
        assert!(baseline.7, "the baseline has scroll_reverse set");
        assert!(baseline.8, "the baseline is subcomposed");

        let larger = Constraints::new(0.0, 310.0, 0.0, 310.0);
        arm.store(true, Ordering::Relaxed);
        let panicked = catch_unwind(AssertUnwindSafe(|| composer.layout(larger))).is_err();
        assert!(panicked, "the armed policy must stop the layout pass");
        let node = &composer.arena.nodes[child];
        assert_eq!((node.measured_size, node.position), (baseline.0, baseline.1), "size and position");
        assert_eq!(node.focused, baseline.2, "focused");
        assert_eq!(node.scroll_viewport_height, baseline.3, "viewport height");
        assert_eq!(node.scroll_viewport_width, baseline.4, "viewport width");
        assert_eq!(node.scroll_content_height, baseline.5, "content height");
        assert_eq!(node.scroll_content_width, baseline.6, "content width");
        assert_eq!(node.scroll_reverse, baseline.7, "scroll_reverse");
        assert_eq!(node.subcomposed, baseline.8, "subcomposed");
        }
    }

    #[test]
    fn a_layout_panic_after_a_real_child_measure_restores_engine_written_scroll_fields() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Debug)]
        struct PanicAfterChildMeasure {
            armed: Arc<AtomicBool>,
        }
        impl MeasurePolicy for PanicAfterChildMeasure {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                if self.armed.load(Ordering::Relaxed) {
                    // A taller viewport: the scroll modifier's viewport height is written by the
                    // measure engine, not by this policy.
                    let _ = crate::layout::node::measure_node(
                        nodes,
                        policies,
                        children[0],
                        Constraints::new(0.0, 40.0, 0.0, 60.0),
                    );
                    assert_eq!(nodes[children[0]].scroll_viewport_height, 60.0);
                    panic!("after a real child measure");
                }
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 40.0, 0.0, 20.0),
                );
                (
                    Size::new(100.0, 100.0),
                    vec![Placement { size, position: crate::unit::Offset::ZERO }],
                )
            }
            fn place(
                &self,
                _nodes: &mut Vec<LayoutNode>,
                _children: &[usize],
                _placements: &[Placement],
            ) {
            }
        }

        let armed = Arc::new(AtomicBool::new(false));
        let mut composer = Composer::new();
        let armed_for_compose = armed.clone();
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new(),
                PanicAfterChildMeasure { armed: armed_for_compose.clone() },
            );
            let scroll = ctx.next_key();
            ctx.start_leaf(
                scroll,
                Modifier::new().vertical_scroll(crate::modifier::ScrollState::new()),
            );
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root_idx].children[0];
        assert_eq!(
            composer.arena.nodes[child].scroll_viewport_height, 20.0,
            "the baseline viewport height comes from the first measure"
        );

        armed.store(true, Ordering::Relaxed);
        let larger = Constraints::new(0.0, 310.0, 0.0, 310.0);
        let panicked = catch_unwind(AssertUnwindSafe(|| composer.layout(larger))).is_err();
        assert!(panicked, "the armed policy must stop the layout pass");
        assert_eq!(
            composer.arena.nodes[child].scroll_viewport_height, 20.0,
            "the journal alone restores the engine-written scroll viewport"
        );
    }

    #[test]
    fn a_failed_layout_restores_the_scroll_limit_and_the_retry_rewrites_it() {
        use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
        use crate::prelude::Size;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Debug)]
        struct ViewportPolicy {
            armed: Arc<AtomicBool>,
            viewport: Arc<std::sync::atomic::AtomicU32>,
        }
        impl MeasurePolicy for ViewportPolicy {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                let viewport = self.viewport.load(Ordering::Relaxed) as f32;
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 200.0, 0.0, viewport),
                );
                if self.armed.load(Ordering::Relaxed) {
                    panic!("after the scroll limit write-back");
                }
                (
                    Size::new(200.0, 20.0),
                    vec![Placement { size, position: crate::unit::Offset::ZERO }],
                )
            }
            fn place(
                &self,
                _nodes: &mut Vec<LayoutNode>,
                _children: &[usize],
                _placements: &[Placement],
            ) {
            }
        }

        fn build(
            ctx: &mut crate::runtime::composer::ComposeCtx,
            scroll: &crate::modifier::ScrollState,
            armed: &Arc<AtomicBool>,
            viewport: &Arc<std::sync::atomic::AtomicU32>,
        ) {
            // A composition reader of the limit gives the failed write-back a notification target.
            let _ = scroll.fling_limit.get();
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new(),
                ViewportPolicy { armed: armed.clone(), viewport: viewport.clone() },
            );
            let scroll_node = ctx.next_key();
            ctx.start_container(
                scroll_node,
                Modifier::new().vertical_scroll(scroll.clone()),
                crate::layout::BoxLayout::new(),
            );
            let child = ctx.next_key();
            ctx.start_leaf(child, Modifier::new().size(100.0, 100.0));
            ctx.end_node();
            ctx.end_node();
            ctx.end_node();
        }

        for oracle in [false, true] {
            let scroll = crate::modifier::ScrollState::new();
            let armed = Arc::new(AtomicBool::new(false));
            let viewport = Arc::new(std::sync::atomic::AtomicU32::new(20));
            let mut composer = Composer::new();
            composer.geometry_snapshot_oracle = oracle;
            let scroll_for_build = scroll.clone();
            let armed_for_build = armed.clone();
            let viewport_for_build = viewport.clone();
            composer.compose(|ctx| build(ctx, &scroll_for_build, &armed_for_build, &viewport_for_build));
            let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
            composer.layout(bounds);
            assert_eq!(scroll.fling_limit.peek(), 80.0, "content 100 minus viewport 20");
            viewport.store(60, Ordering::Relaxed);
            let scroll_for_build = scroll.clone();
            let armed_for_build = armed.clone();
            let viewport_for_build = viewport.clone();
            assert!(composer.recompose(|ctx| build(ctx, &scroll_for_build, &armed_for_build, &viewport_for_build)));
            assert_eq!(scroll.fling_limit.peek(), 80.0, "recomposition alone does not write the limit");

            armed.store(true, Ordering::Relaxed);
            let larger = Constraints::new(0.0, 310.0, 0.0, 310.0);
            let panicked = catch_unwind(AssertUnwindSafe(|| composer.layout(larger))).is_err();
            assert!(panicked, "the armed policy must stop the layout pass");
            assert_eq!(
                scroll.fling_limit.peek(),
                80.0,
                "the failed pass wrote 40 (content 100 minus viewport 60); rollback restores 80"
            );
            assert!(
                composer.pending_states.pending_ids().contains(&scroll.fling_limit.state_id()),
                "the failed write stays queued so the next pass retries it"
            );
            // The retry succeeds: the same component now lays out against the larger viewport.
            armed.store(false, Ordering::Relaxed);
            let scroll_for_build = scroll.clone();
            let armed_for_build = armed.clone();
            let viewport_for_build = viewport.clone();
            composer.recompose(|ctx| build(ctx, &scroll_for_build, &armed_for_build, &viewport_for_build));
            composer.layout(larger);
            assert_eq!(scroll.fling_limit.peek(), 40.0, "content 100 minus viewport 60");
        }
    }

    #[test]
    fn an_ambient_direction_change_reflows_reused_row_children() {
        use crate::layout::{LayoutDirection, Row};
        fn build(ctx: &mut crate::runtime::composer::ComposeCtx, direction: &State<LayoutDirection>) {
            let dir = direction.get();
            ctx.provide(&[crate::layout::direction::provided(dir)], |ctx| {
                Row::new().modifier(Modifier::new().fill_max_width()).build(ctx, |ctx| {
                    let first = ctx.next_key();
                    ctx.start_leaf(first, Modifier::new().size(20.0, 10.0));
                    ctx.end_node();
                    let second = ctx.next_key();
                    ctx.start_leaf(second, Modifier::new().size(30.0, 10.0));
                    ctx.end_node();
                });
            });
        }
        let direction = State::new(LayoutDirection::Ltr);
        let mut composer = Composer::new();
        composer.compose(|ctx| build(ctx, &direction));
        let bounds = Constraints::new(0.0, 100.0, 0.0, 100.0);
        composer.layout(bounds);
        let root = composer.layout_root_idx().unwrap();
        let children = composer.arena.nodes[root].children.clone();
        let positions = |composer: &Composer| {
            children.iter().map(|&c| composer.arena.nodes[c].position.x).collect::<Vec<_>>()
        };
        assert_eq!(positions(&composer), vec![0.0, 20.0], "LTR packs the first child at the start edge");
        direction.set(LayoutDirection::Rtl);
        assert!(composer.recompose(|ctx| build(ctx, &direction)));
        composer.layout(bounds);
        assert_eq!(composer.arena.nodes[root].children, children, "the row and its children are reused");
        assert_eq!(positions(&composer), vec![80.0, 50.0], "RTL mirrors the two placements in the 100px row");
        direction.set(LayoutDirection::Ltr);
        assert!(composer.recompose(|ctx| build(ctx, &direction)));
        composer.layout(bounds);
        assert_eq!(positions(&composer), vec![0.0, 20.0], "switching back restores the LTR placements");
    }

    #[test]
    fn a_rolled_back_layout_restores_the_arena_free_lists() {
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new().size(10.0, 10.0));
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        fn one_rollback(composer: &mut Composer, oracle: bool) {
            composer.geometry_snapshot_oracle = oracle;
            let mut transaction =
                crate::runtime::composer::transactions::LayoutTransaction::new(composer);
            let node = composer
                .arena
                .alloc(crate::layout::node::LayoutNode::new(Modifier::new(), None));
            let policy = composer
                .arena
                .alloc_policy(Box::new(crate::layout::ColumnLayout::new()));
            composer.arena.nodes[node].measure_policy = Some(policy);
            composer.arena.free_node(node);
            // Take the slot back off the free list, so rollback has to undo a pop as well as pushes.
            let reused = composer
                .arena
                .alloc(crate::layout::node::LayoutNode::new(Modifier::new(), None));
            assert_eq!(reused, node, "the freed slot is reused first");
            unsafe { transaction.rollback_for_test() };
        }
        let before_nodes = composer.arena.nodes.len();
        let before_free = composer.arena.free.clone();
        let before_policies = composer.arena.free_policies.clone();
        for oracle in [false, true] {
            one_rollback(&mut composer, oracle);
            assert_eq!(composer.arena.nodes.len(), before_nodes, "the pass's nodes are truncated");
            assert_eq!(composer.arena.free, before_free, "the allocation journal restores the node list");
            assert_eq!(
                composer.arena.free_policies, before_policies,
                "the allocation journal restores the policy list"
            );
        }
    }

    #[test]
    fn a_rolled_back_pass_relinks_a_deferred_child_and_commit_frees_it() {
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            let root_key = ctx.next_key();
            ctx.start_container(root_key, Modifier::new(), crate::layout::ColumnLayout::new());
            let child_key = ctx.next_key();
            ctx.start_leaf(child_key, Modifier::new().size(10.0, 10.0));
            ctx.end_node();
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        let root = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root].children[0];
        let child_key = composer.arena.nodes[child].slot_key;
        let before_nodes = composer.arena.nodes.len();
        let before_free = composer.arena.free.clone();

        let mut transaction =
            crate::runtime::composer::transactions::LayoutTransaction::new(&mut composer);
        crate::runtime::composer::record_child_links_preimage_for(composer.arena.arena_id, &composer.arena.nodes, root);
        composer.arena.nodes[root].children.clear();
        composer.arena.nodes[root].subcomposed_child = None;
        assert!(crate::runtime::composer::defer_node_free_for(composer.arena.arena_id, child));
        unsafe { transaction.rollback_for_test() };
        assert_eq!(composer.arena.nodes[root].children, vec![child], "rollback restores the links");
        assert_eq!(
            composer.arena.nodes[child].slot_key, child_key,
            "the deferred child keeps its content"
        );
        assert_eq!(
            composer.arena.free, before_free,
            "a rolled-back replacement does not free the child"
        );
        assert_eq!(composer.arena.nodes.len(), before_nodes);

        let mut transaction =
            crate::runtime::composer::transactions::LayoutTransaction::new(&mut composer);
        crate::runtime::composer::record_child_links_preimage_for(composer.arena.arena_id, &composer.arena.nodes, root);
        composer.arena.nodes[root].children.clear();
        composer.arena.nodes[root].subcomposed_child = None;
        assert!(crate::runtime::composer::defer_node_free_for(composer.arena.arena_id, child));
        transaction.commit();
        assert!(
            composer.arena.free.contains(&child),
            "commit frees the node the replacement detached"
        );
        assert!(composer.arena.nodes[root].children.is_empty());
    }

    #[test]
    fn a_lazy_layout_dependency_snapshot_restores_the_table_it_captured() {
        let mut composer = Composer::new();
        let width = State::new(40.0f32);
        let read = width.clone();
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::ColumnLayout::new());
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(&read, 10.0));
            ctx.end_node();
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        assert!(
            !composer.layout_deps.is_empty(),
            "the size closure registered a measurement read"
        );
        let before = composer.layout_deps.clone();
        let mut transaction =
            crate::runtime::composer::transactions::LayoutTransaction::new(&mut composer);
        transaction.capture_layout_deps(&composer.layout_deps);
        composer.layout_deps.clear();
        unsafe { transaction.rollback_for_test() };
        assert_eq!(
            composer.layout_deps, before,
            "rollback puts back exactly the table the capture took"
        );
    }

    /// §5: a frame that could not finish layout must not be presented. Layout is transactional and
    /// the window frame catches the panic, but the guard that matters here is `layout_valid`: the
    /// failed pass must leave it false so the next frame re-measures instead of early-returning onto
    /// geometry the pass never committed.
    #[test]
    fn a_failed_layout_keeps_the_next_frame_from_early_returning() {
        use crate::layout::Placement;
        use crate::prelude::Size;
        use std::panic::{catch_unwind, AssertUnwindSafe};
        use std::sync::atomic::{AtomicBool, AtomicUsize};

        #[derive(Debug)]
        struct ArmedPolicy {
            arm: Arc<AtomicBool>,
            measures: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for ArmedPolicy {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                if self.arm.load(Ordering::Relaxed) {
                    panic!("armed measure");
                }
                self.measures.fetch_add(1, Ordering::Relaxed);
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 50.0, 0.0, 20.0),
                );
                (
                    Size::new(100.0, 100.0),
                    vec![Placement { size, position: crate::unit::Offset::ZERO }],
                )
            }
            fn place(
                &self,
                nodes: &mut Vec<LayoutNode>,
                children: &[usize],
                _placements: &[Placement],
            ) {
                nodes[children[0]].position = crate::unit::Offset::new(1.0, 2.0);
            }
        }

        let arm = Arc::new(AtomicBool::new(false));
        let measures = Arc::new(AtomicUsize::new(0));
        let mut composer = Composer::new();
        let policy = ArmedPolicy { arm: arm.clone(), measures: measures.clone() };
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), policy);
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 20.0));
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        composer.layout(bounds);
        assert!(composer.layout_valid, "the committed pass leaves the tree laid out");
        let measured_before = measures.load(Ordering::Relaxed);
        assert!(measured_before > 0, "the container measured its child");

        arm.store(true, Ordering::Relaxed);
        let larger = Constraints::new(0.0, 310.0, 0.0, 310.0);
        let panicked = catch_unwind(AssertUnwindSafe(|| composer.layout(larger))).is_err();
        assert!(panicked, "the armed policy must stop the layout pass");
        assert!(
            !composer.layout_valid,
            "a failed pass must not claim the tree is laid out"
        );

        arm.store(false, Ordering::Relaxed);
        // Same constraints the failed pass was given: only the `layout_valid` guard can force the
        // retry, since the constraint comparison would otherwise let the pass early-return.
        composer.layout(larger);
        assert!(composer.layout_valid, "the retry commits the pass");
        assert!(
            measures.load(Ordering::Relaxed) > measured_before,
            "the retry measured the tree again instead of presenting the failed pass"
        );
    }

    #[test]
    fn a_rootless_layout_clears_place_reads_before_reverse_rebuild() {
        use crate::layout::Placement;
        use crate::prelude::Size;

        #[derive(Debug)]
        struct PlaceReadPolicy {
            offset: State<f32>,
        }
        impl MeasurePolicy for PlaceReadPolicy {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 50.0, 0.0, 20.0),
                );
                (size, vec![Placement { size, position: crate::unit::Offset::ZERO }])
            }
            fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], _p: &[Placement]) {
                nodes[children[0]].position.y = self.offset.get();
            }
        }

        let offset = State::new(4.0f32);
        let read = offset.clone();
        let mut composer = Composer::new();
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), PlaceReadPolicy { offset: read.clone() });
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 20.0));
            ctx.end_node();
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 200.0, 0.0, 200.0));
        assert!(!composer.place_slot_reads.is_empty(), "place read must be recorded");

        composer.arena.root = None;
        composer.layout(Constraints::new(0.0, 200.0, 0.0, 200.0));
        assert!(
            composer.place_slot_reads.is_empty(),
            "a rootless layout must clear placement reads"
        );
        assert!(composer.layout_deps.is_empty(), "reverse layout deps must stay empty");
    }

    #[test]
    fn a_layout_rollback_restores_epochs_policies_and_clears_place_dirty() {
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new().size(20.0, 10.0));
            ctx.end_node();
        });
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        let root = composer.layout_root_idx().unwrap();
        let before_policies = composer.arena.policies.len();
        let before_struct = composer.index_structure_epoch;
        let before_dirty = composer.index_dirty_epoch;

        let mut tx = crate::runtime::composer::transactions::LayoutTransaction::new(&mut composer);
        composer.arena.nodes[root].place_dirty = true;
        composer.index_structure_epoch = before_struct.wrapping_add(10);
        composer.index_dirty_epoch = before_dirty.wrapping_add(20);
        composer.arena.policies.push(Box::new(crate::layout::ColumnLayout::new()));
        unsafe { tx.rollback_for_test() };

        assert!(!composer.arena.nodes[root].place_dirty, "rollback must clear place_dirty");
        assert_eq!(composer.arena.policies.len(), before_policies, "rollback must truncate new policies");
        assert_eq!(composer.index_structure_epoch, before_struct, "rollback must restore structure epoch");
        assert_eq!(composer.index_dirty_epoch, before_dirty, "rollback must restore dirty epoch");
    }

    #[test]
    fn commit_clears_undo_logs_and_frees_remaining_deferred_nodes_on_remove_panic() {
        use std::panic::{catch_unwind, AssertUnwindSafe};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let removed = Arc::new(AtomicUsize::new(0));
        let mut composer = Composer::new();
        let removed_first = removed.clone();
        let mut first = crate::layout::node::LayoutNode::new(Modifier::new(), None);
        first.on_remove = Some(Box::new(move || {
            removed_first.fetch_add(1, Ordering::Relaxed);
            panic!("first on_remove panicked");
        }));
        let removed_second = removed.clone();
        let mut second = crate::layout::node::LayoutNode::new(Modifier::new(), None);
        second.on_remove = Some(Box::new(move || {
            removed_second.fetch_add(1, Ordering::Relaxed);
        }));
        let idx_a = composer.arena.alloc(first);
        let idx_b = composer.arena.alloc(second);

        let mut tx = crate::runtime::composer::transactions::LayoutTransaction::new(&mut composer);
        composer.layout_slot_reads_undo.push((1, None));
        composer.place_slot_reads_undo.push((2, None));
        assert!(crate::runtime::composer::defer_node_free_for(composer.arena.arena_id, idx_a));
        assert!(crate::runtime::composer::defer_node_free_for(composer.arena.arena_id, idx_b));
        let result = catch_unwind(AssertUnwindSafe(|| tx.commit()));
        assert!(result.is_err(), "commit must propagate the first on_remove panic");
        assert!(composer.layout_slot_reads_undo.is_empty(), "layout undo log must be cleared before on_remove");
        assert!(composer.place_slot_reads_undo.is_empty(), "place undo log must be cleared before on_remove");
        assert_eq!(removed.load(Ordering::Relaxed), 2, "later deferred nodes must still be freed");
        assert!(composer.arena.free.contains(&idx_a) && composer.arena.free.contains(&idx_b));
    }

    #[test]
    fn geometry_journal_ignores_mismatched_arena_and_layout_host_restores_on_unwind() {
        use crate::layout::node::LayoutNode;
        use crate::layout::subcompose::{LayoutHostGuard, active_layout_arena_id};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut outer = Composer::new();
        let mut other = Composer::new();
        assert_ne!(outer.arena.arena_id, other.arena.arena_id);

        let outer_node = outer.arena.alloc(LayoutNode::default());
        let outer_free_before = outer.arena.free.clone();
        let other_node = other.arena.alloc(LayoutNode::default());
        other.arena.nodes[other_node].subcomposed = true;
        let other_extra = other.arena.alloc(LayoutNode::default());

        let mut tx = crate::runtime::composer::transactions::LayoutTransaction::new(&mut outer);
        // Mismatched arena writes must not leak into outer's journal frame.
        crate::runtime::composer::record_geometry_preimage_for(
            other.arena.arena_id,
            &other.arena.nodes,
            other_node,
        );
        assert!(!crate::runtime::composer::defer_node_free_for(
            other.arena.arena_id,
            other_node,
        ));
        other.arena.free_node(other_extra);
        let _reused = other.arena.alloc(LayoutNode::default());
        // Outer's own geometry write still records and rolls back cleanly.
        crate::runtime::composer::record_geometry_preimage_for(
            outer.arena.arena_id,
            &outer.arena.nodes,
            outer_node,
        );
        outer.arena.nodes[outer_node].subcomposed = true;
        unsafe { tx.rollback_for_test() };
        assert_eq!(outer.arena.free, outer_free_before, "foreign arena alloc/free must not corrupt outer free list");
        assert!(!outer.arena.nodes[outer_node].subcomposed, "outer pre-image must still roll back");

        // Nested LayoutHostGuard must restore outer session even if the inner scope panics.
        assert_eq!(active_layout_arena_id(), None);
        {
            let outer_arena = outer.arena.arena_id;
            let _outer_guard = LayoutHostGuard::arm(&mut outer);
            assert_eq!(active_layout_arena_id(), Some(outer_arena));
            let inner_arena = other.arena.arena_id;
            let res = catch_unwind(AssertUnwindSafe(|| {
                let _inner_guard = LayoutHostGuard::arm(&mut other);
                assert_eq!(active_layout_arena_id(), Some(inner_arena));
                panic!("simulated nested layout failure");
            }));
            assert!(res.is_err());
            assert_eq!(active_layout_arena_id(), Some(outer_arena));
        }
        assert_eq!(active_layout_arena_id(), None);
    }

    #[test]
    fn a_placement_only_replay_preserves_padding_and_offsets() {
        use crate::layout::Placement;
        use crate::prelude::Size;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct PaddedPlaceOffset {
            offset: State<f32>,
            measured: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for PaddedPlaceOffset {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.measured.fetch_add(1, Ordering::Relaxed);
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 50.0, 0.0, 20.0),
                );
                (Size::new(100.0, 100.0), vec![Placement { size, position: crate::unit::Offset::ZERO }])
            }
            fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], _p: &[Placement]) {
                nodes[children[0]].position = crate::unit::Offset::new(0.0, self.offset.get());
            }
        }

        let measured = Arc::new(AtomicUsize::new(0));
        let offset = State::new(5.0f32);
        let mut composer = Composer::new();
        let (offset_c, measured_c) = (offset.clone(), measured.clone());
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new().padding(12.0),
                PaddedPlaceOffset { offset: offset_c.clone(), measured: measured_c.clone() },
            );
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 20.0).offset(3.0, 7.0));
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 300.0, 0.0, 300.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root_idx].children[0];
        assert_eq!(composer.arena.nodes[child].position.x, 15.0);
        assert_eq!(composer.arena.nodes[child].position.y, 24.0);
        assert_eq!(measured.load(Ordering::Relaxed), 1);

        offset.set(20.0);
        composer.layout(bounds);
        assert_eq!(measured.load(Ordering::Relaxed), 1, "replay must skip measurement");
        assert_eq!(composer.arena.nodes[child].position.x, 15.0, "padding x + offset x must remain");
        assert_eq!(composer.arena.nodes[child].position.y, 39.0, "padding y + offset y + new place y must match");
    }

    #[test]
    fn a_guarded_place_dirty_node_falls_back_to_measure_instead_of_folding() {
        use crate::layout::Placement;
        use crate::modifier::ScrollState;
        use crate::prelude::Size;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct ScrollPlaceOffset {
            offset: State<f32>,
            measured: Arc<AtomicUsize>,
        }
        impl MeasurePolicy for ScrollPlaceOffset {
            fn measure(
                &self,
                nodes: &mut Vec<LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                _constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.measured.fetch_add(1, Ordering::Relaxed);
                let (size, _) = crate::layout::node::measure_node(
                    nodes,
                    policies,
                    children[0],
                    Constraints::new(0.0, 50.0, 0.0, 80.0),
                );
                (Size::new(50.0, 80.0), vec![Placement { size, position: crate::unit::Offset::ZERO }])
            }
            fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], _p: &[Placement]) {
                nodes[children[0]].position = crate::unit::Offset::new(0.0, self.offset.get());
            }
        }

        let measured = Arc::new(AtomicUsize::new(0));
        let offset = State::new(4.0f32);
        let scroll = ScrollState::new();
        let mut composer = Composer::new();
        let (offset_c, measured_c) = (offset.clone(), measured.clone());
        composer.compose(move |ctx| {
            let root = ctx.next_key();
            ctx.start_container(
                root,
                Modifier::new().height(40.0).vertical_scroll(scroll.clone()),
                ScrollPlaceOffset { offset: offset_c.clone(), measured: measured_c.clone() },
            );
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new().size(50.0, 80.0));
            ctx.end_node();
            ctx.end_node();
        });
        let bounds = Constraints::new(0.0, 100.0, 0.0, 100.0);
        composer.layout(bounds);
        let root_idx = composer.layout_root_idx().unwrap();
        let child = composer.arena.nodes[root_idx].children[0];
        assert_eq!(measured.load(Ordering::Relaxed), 1);
        assert_eq!(composer.arena.nodes[child].position.y, 4.0);

        offset.set(20.0);
        composer.layout(bounds);
        assert_eq!(measured.load(Ordering::Relaxed), 2, "scroll container must fall back to full measure");
        assert_eq!(composer.arena.nodes[child].position.y, 20.0, "new placement offset must apply");
        assert!(!composer.arena.nodes[root_idx].place_dirty, "fallback measure must clear place_dirty");
    }

    #[test]
    fn an_independent_label_inside_a_selection_container_uses_the_root_path() {
        use crate::text::selection::SelectionRegistrar;

        let value = State::new("alpha".to_string());
        let roots = std::cell::Cell::new(0);
        let mut composer = Composer::new();
        let reg = SelectionRegistrar::new();
        let build = |ctx: &mut ComposeCtx, roots: &std::cell::Cell<usize>| {
            roots.set(roots.get() + 1);
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            let read = value.clone();
            let reg_c = reg.clone();
            crate::text::selection::LOCAL_SELECTION_REGISTRAR.provides(reg_c, || {
                ctx.independent_label(move || read.get());
            });
            ctx.end_node();
        };
        assert!(composer.recompose(|ctx| build(ctx, &roots)));
        composer.layout(Constraints::new(0.0, 200.0, 0.0, 100.0));
        assert!(
            composer.independent_labels.is_empty(),
            "a selectable label must not bypass SelectionRegistrar updates"
        );
        roots.set(0);
        value.set("beta".to_string());
        assert!(composer.recompose(|ctx| build(ctx, &roots)));
        composer.layout(Constraints::new(0.0, 200.0, 0.0, 100.0));
        assert_eq!(roots.get(), 1, "updating a selectable label must recompose the root");
    }

    #[test]
    fn compose_dependency_rollback_preserves_concurrent_external_pending_write() {
        let state = State::new(0i32);
        let should_panic = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut composer = Composer::new();
        let st = state.clone();
        let flag = should_panic.clone();
        assert!(composer.recompose(|ctx| {
            let _ = st.get();
            let key = ctx.next_key();
            ctx.start_leaf(key, Modifier::new());
            ctx.end_node();
            if flag.load(std::sync::atomic::Ordering::Acquire) {
                // Simulate an external thread notifying a baseline signal right before unwinding.
                st.set(42);
                panic!("late compose panic");
            }
        }));
        let pending_before = composer.pending_states.len();
        assert_eq!(pending_before, 0);
        should_panic.store(true, std::sync::atomic::Ordering::Release);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let st = state.clone();
            let flag = should_panic.clone();
            composer.compose(|ctx| {
                let _ = st.get();
                let key = ctx.next_key();
                ctx.start_leaf(key, Modifier::new());
                ctx.end_node();
                if flag.load(std::sync::atomic::Ordering::Acquire) {
                    st.set(42);
                    panic!("late compose panic");
                }
            });
        }));
        assert!(res.is_err());
        assert!(
            composer.pending_states.pending_ids().contains(&state.signal_id()),
            "rollback must preserve external notifications on committed signals"
        );
    }

    #[test]
    fn per_arena_epochs_do_not_cross_invalidate_unrelated_composers() {
        let mut a = Composer::new();
        let mut b = Composer::new();
        let build = |ctx: &mut ComposeCtx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            let leaf = ctx.next_key();
            ctx.start_leaf(leaf, Modifier::new());
            ctx.end_node();
            ctx.end_node();
        };
        assert!(a.recompose(build));
        a.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        let epochs_a_before = a.arena.change_epochs();

        // Mutating an unrelated composer must not advance composer A's epochs.
        assert!(b.recompose(build));
        b.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        assert_eq!(a.arena.change_epochs(), epochs_a_before);
        assert_ne!(b.arena.change_epochs(), (1, 1));
    }

    /// Regression for clicking Light in date_picker_demo: inside `ctx.key(item_key, ...)`, skipping
    /// an earlier sibling container (e.g. Row 1) while a later sibling container (Row 2) enters
    /// must not shift `path_counters` and collide with the skipped sibling's descendant slot keys.
    #[test]
    fn skipped_sibling_inside_key_scope_does_not_collide_descendant_keys() {
        let mut composer = Composer::new();
        let trigger_row2 = State::new(0u32);
        let trigger_outer = State::new(0u32);
        let t2 = trigger_row2.clone();
        let to = trigger_outer.clone();
        let constraints = Constraints::new(0.0, 200.0, 0.0, 200.0);

        let build = |ctx: &mut ComposeCtx| {
            let _ = to.get();
            ctx.key("lazy-item", |ctx| {
                let item_k = ctx.next_key();
                match ctx.start_restartable_group(
                    item_k,
                    Modifier::new(),
                    crate::layout::BoxLayout::new(),
                ) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        let col_k = ctx.next_key();
                        match ctx.start_restartable_group(
                            col_k,
                            Modifier::new(),
                            crate::layout::BoxLayout::new(),
                        ) {
                            GroupStatus::Skip => {}
                            GroupStatus::Enter => {
                                for row in 0..3 {
                                    let rk = ctx.next_key();
                                    match ctx.start_restartable_group(
                                        rk,
                                        Modifier::new(),
                                        crate::layout::BoxLayout::new(),
                                    ) {
                                        GroupStatus::Skip => {}
                                        GroupStatus::Enter => {
                                            if row == 2 {
                                                let _ = t2.get();
                                            }
                                            let cell_k = ctx.next_key();
                                            ctx.start_leaf(cell_k, Modifier::new());
                                            ctx.end_node();
                                        }
                                    }
                                    ctx.end_restartable_group();
                                }
                            }
                        }
                        ctx.end_restartable_group();
                    }
                }
                ctx.end_restartable_group();
            });
        };

        assert!(composer.recompose(build));
        composer.layout(constraints);

        // Trigger a partial recomposition where Row 0 and Row 1 skip while Row 2 enters.
        // Without relative sibling-position isolation inside `ctx.key`, Row 2's `cell_k`
        // counter starts at 1 instead of 3 and collides with skipped Row 0's leaf slot key.
        t2.set(1);
        assert!(composer.recompose(build));
        composer.layout(constraints);
    }

    #[test]
    fn compose_dependency_undo_log_rolls_back_post_reconcile_panic() {
        let branch = State::new(true);
        let sig_b = State::new(10i32);
        let sig_c = State::new(20i32);
        let mut composer = Composer::new();
        let constraints = Constraints::new(0.0, 120.0, 0.0, 80.0);

        let build = |ctx: &mut ComposeCtx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            if branch.get() {
                ctx.key("branch-a", |ctx| {
                    let _ = sig_b.get();
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                });
            } else {
                ctx.key("branch-b", |ctx| {
                    let _ = sig_c.get();
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                });
            }
            ctx.end_node();
        };

        assert!(composer.recompose(build));
        composer.layout(constraints);

        let b_id = sig_b.signal_id();
        let c_id = sig_c.signal_id();
        let branch_id = branch.signal_id();
        let reads_before = composer.compose_slot_reads.clone();
        let slot_deps_before = composer.slot_deps.clone();
        let removed_before = composer.removed_slot_keys.clone();
        let layout_dirty_before = composer.layout_dirty_keys.clone();
        assert!(composer.slot_deps.contains_key(&b_id));
        assert!(!composer.slot_deps.contains_key(&c_id));

        // Inject a panic in the removed leaf's `on_remove`, which runs inside `free_node_skip`
        // AFTER `reconcile_compose_deps` has already mutated the graphs and unsubscribed `sig_b`.
        let root_idx = composer.arena.root.expect("root exists");
        let leaf_idx = composer.arena.nodes[root_idx].children[0];
        composer.arena.nodes[leaf_idx].on_remove = Some(Box::new(|| {
            panic!("on_remove panic after reconcile_compose_deps");
        }));

        branch.set(false);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            composer.compose(build);
        }));
        assert!(res.is_err(), "expected panic from on_remove during compose drain");

        assert_eq!(composer.compose_slot_reads, reads_before, "compose_slot_reads must roll back");
        assert_eq!(composer.slot_deps, slot_deps_before, "slot_deps must roll back");
        assert_eq!(composer.removed_slot_keys, removed_before, "removed_slot_keys must roll back");
        assert_eq!(composer.layout_dirty_keys, layout_dirty_before, "layout_dirty_keys must roll back");
        assert!(composer.signal_handles.contains_key(&b_id), "sig_b handle must be restored");
        assert!(!composer.signal_handles.contains_key(&c_id), "sig_c handle must be removed");
        assert!(
            composer.pending_states.pending_ids().contains(&branch_id),
            "baseline pending notification on branch must survive rollback"
        );
        assert!(
            !composer.pending_states.pending_ids().contains(&c_id),
            "notification on newly-added signal must not survive rollback"
        );

        // Verify `sig_b` is still subscribed to the composer queue after rollback.
        sig_b.set(99);
        assert!(
            composer.pending_states.pending_ids().contains(&b_id),
            "sig_b must remain subscribed after undo-log rollback"
        );
        composer.debug_assert_dependency_graphs();
    }

    #[test]
    fn slot_table_rollback_preserves_remembered_state_and_defers_forgets_on_content_panic() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let branch = State::new(true);
        let should_panic = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let forgot_a = Arc::new(AtomicUsize::new(0));
        let forgot_b = Arc::new(AtomicUsize::new(0));
        let observed_a = Arc::new(AtomicUsize::new(0));
        let observed_b = Arc::new(AtomicUsize::new(0));
        let mut composer = Composer::new();

        let build = |ctx: &mut ComposeCtx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            if branch.get() {
                ctx.key("branch-a", |ctx| {
                    let sa = ctx.remember(|| 77usize);
                    let fa = forgot_a.clone();
                    ctx.remember_on_forget(move || {
                        fa.fetch_add(1, Ordering::Relaxed);
                    });
                    if sa.peek() == 77 {
                        sa.set(770);
                    }
                    observed_a.store(sa.get(), Ordering::Relaxed);
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                });
                ctx.key("branch-b", |ctx| {
                    let sb = ctx.remember(|| 88usize);
                    let fb = forgot_b.clone();
                    ctx.remember_on_forget(move || {
                        fb.fetch_add(1, Ordering::Relaxed);
                    });
                    if sb.peek() == 88 {
                        sb.set(880);
                    }
                    observed_b.store(sb.get(), Ordering::Relaxed);
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                });
            } else {
                ctx.key("replacement", |ctx| {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                });
                if should_panic.load(Ordering::Acquire) {
                    panic!("content panic after truncating committed children");
                }
            }
            ctx.end_node();
        };

        assert!(composer.recompose(build));
        assert_eq!(observed_a.load(Ordering::Relaxed), 770);
        assert_eq!(observed_b.load(Ordering::Relaxed), 880);
        assert_eq!(forgot_a.load(Ordering::Relaxed), 0);
        assert_eq!(forgot_b.load(Ordering::Relaxed), 0);

        // Flip branch to trigger truncation, then panic mid-compose.
        observed_a.store(0, Ordering::Relaxed);
        observed_b.store(0, Ordering::Relaxed);
        branch.set(false);
        should_panic.store(true, Ordering::Release);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            composer.compose(build);
        }));
        assert!(res.is_err(), "expected panic during compose");
        assert_eq!(forgot_a.load(Ordering::Relaxed), 0, "rollback must not fire forget_a");
        assert_eq!(forgot_b.load(Ordering::Relaxed), 0, "rollback must not fire forget_b");

        // Flip back to the original branch; remembered state and dirty retry must both survive.
        should_panic.store(false, Ordering::Release);
        branch.set(true);
        assert!(composer.recompose(build));
        assert_eq!(observed_a.load(Ordering::Relaxed), 770, "slot A remembered value must survive rollback");
        assert_eq!(observed_b.load(Ordering::Relaxed), 880, "slot B remembered value must survive rollback");
        assert_eq!(forgot_a.load(Ordering::Relaxed), 0);
        assert_eq!(forgot_b.load(Ordering::Relaxed), 0);

        // A committing branch change must now fire both forgets exactly once.
        branch.set(false);
        assert!(composer.recompose(build));
        assert_eq!(forgot_a.load(Ordering::Relaxed), 1);
        assert_eq!(forgot_b.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn slot_table_rollback_restores_movable_store_after_panic() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let trigger = State::new(0u32);
        let should_panic = Arc::new(AtomicBool::new(false));
        let forgot = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(AtomicUsize::new(0));
        let mut composer = Composer::new();

        let build = |ctx: &mut ComposeCtx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            let _ = trigger.get();
            let movable = ctx.key("holder", |ctx| {
                let fp = should_panic.clone();
                let fg = forgot.clone();
                let sn = seen.clone();
                ctx.remember_movable_content(move |ctx| {
                    let val = ctx.remember(|| 123usize);
                    let fg_inner = fg.clone();
                    ctx.remember_on_forget(move || {
                        fg_inner.fetch_add(1, Ordering::Relaxed);
                    });
                    if val.peek() == 123 {
                        val.set(1230);
                    }
                    sn.store(val.get(), Ordering::Relaxed);
                    if fp.load(Ordering::Acquire) {
                        panic!("movable content panicked");
                    }
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new());
                    ctx.end_node();
                })
            });
            ctx.key("invoke", |ctx| movable.compose(ctx));
            ctx.end_node();
        };

        assert!(composer.recompose(build));
        assert_eq!(seen.load(Ordering::Relaxed), 1230);
        assert_eq!(forgot.load(Ordering::Relaxed), 0);

        // Mutate the remembered value so we can prove the original store (not a fresh one) survived.
        seen.store(0, Ordering::Relaxed);
        should_panic.store(true, Ordering::Release);
        trigger.set(1);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            composer.compose(build);
        }));
        assert!(res.is_err(), "expected panic inside movable content");
        assert_eq!(forgot.load(Ordering::Relaxed), 0, "movable forget must not fire on rollback");

        should_panic.store(false, Ordering::Release);
        trigger.set(2);
        assert!(composer.recompose(build));
        assert_eq!(seen.load(Ordering::Relaxed), 1230, "movable store must survive abort+rollback");
        assert_eq!(forgot.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn free_node_skip_panic_frees_all_dead_nodes_and_runs_remaining_on_remove() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let show = State::new(true);
        let ran_b = Arc::new(AtomicUsize::new(0));
        let mut composer = Composer::new();
        let constraints = Constraints::new(0.0, 120.0, 0.0, 80.0);

        let build = |ctx: &mut ComposeCtx| {
            let root = ctx.next_key();
            ctx.start_container(root, Modifier::new(), crate::layout::BoxLayout::new());
            if show.get() {
                ctx.key("dead-a", |ctx| {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new().on_globally_positioned(|_| {}));
                    ctx.end_node();
                });
                ctx.key("dead-b", |ctx| {
                    let k = ctx.next_key();
                    ctx.start_leaf(k, Modifier::new().on_globally_positioned(|_| {}));
                    ctx.end_node();
                });
            }
            ctx.end_node();
        };

        assert!(composer.recompose(build));
        composer.layout(constraints);
        let root_idx = composer.arena.root.expect("root exists");
        let a_idx = composer.arena.nodes[root_idx].children[0];
        let b_idx = composer.arena.nodes[root_idx].children[1];
        assert!(composer.arena.position_callback_nodes.contains(&a_idx));
        assert!(composer.arena.position_callback_nodes.contains(&b_idx));

        composer.arena.nodes[a_idx].on_remove = Some(Box::new(|| {
            panic!("on_remove panic on sibling A");
        }));
        let ran_b_cb = ran_b.clone();
        composer.arena.nodes[b_idx].on_remove = Some(Box::new(move || {
            ran_b_cb.fetch_add(1, Ordering::Relaxed);
        }));

        show.set(false);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            composer.compose(build);
        }));
        assert!(res.is_err(), "expected on_remove panic to propagate");
        assert_eq!(ran_b.load(Ordering::Relaxed), 1, "sibling B on_remove must still run");
        assert!(composer.arena.free.contains(&a_idx), "panicking node A must be returned to free list");
        assert!(composer.arena.free.contains(&b_idx), "sibling B must be returned to free list");
        assert!(!composer.arena.position_callback_nodes.contains(&a_idx));
        assert!(!composer.arena.position_callback_nodes.contains(&b_idx));
    }

    #[test]
    fn conservative_relayout_boundary_skips_root_and_falls_back_on_baseline_change() {
        use crate::layout::{AlignmentLine, Constraints, Placement, measure_node};
        use crate::prelude::Size;
        use crate::runtime::state::State;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct RootRow {
            calls: Arc<AtomicUsize>,
            tight_first: bool,
        }
        impl MeasurePolicy for RootRow {
            fn measure(
                &self,
                nodes: &mut Vec<crate::layout::node::LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.calls.fetch_add(1, Ordering::Relaxed);
                let first_c = if self.tight_first {
                    Constraints::fixed(120.0, 60.0)
                } else {
                    Constraints::new(0.0, 120.0, 0.0, 60.0)
                };
                let (s0, _) = measure_node(nodes, policies, children[0], first_c);
                let (s1, _) = measure_node(nodes, policies, children[1], Constraints::fixed(80.0, 60.0));
                (
                    Size::new(
                        (s0.width + s1.width).clamp(constraints.min_width, constraints.max_width),
                        s0.height.max(s1.height).clamp(constraints.min_height, constraints.max_height),
                    ),
                    vec![
                        Placement { size: s0, position: crate::unit::Offset::new(0.0, 0.0) },
                        Placement { size: s1, position: crate::unit::Offset::new(s0.width, 0.0) },
                    ],
                )
            }
            fn place(
                &self,
                nodes: &mut Vec<crate::layout::node::LayoutNode>,
                children: &[usize],
                placements: &[Placement],
            ) {
                for (&c, p) in children.iter().zip(placements.iter()) {
                    nodes[c].position = p.position;
                }
            }
        }

        #[derive(Debug)]
        struct FixedBoundary {
            calls: Arc<AtomicUsize>,
            loosen_child: bool,
        }
        impl MeasurePolicy for FixedBoundary {
            fn measure(
                &self,
                nodes: &mut Vec<crate::layout::node::LayoutNode>,
                policies: &[Box<dyn MeasurePolicy>],
                children: &[usize],
                constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.calls.fetch_add(1, Ordering::Relaxed);
                let child_c = if self.loosen_child {
                    constraints.loosen()
                } else {
                    constraints
                };
                let (child_s, _) = measure_node(nodes, policies, children[0], child_c);
                (
                    Size::new(
                        child_s.width.clamp(constraints.min_width, constraints.max_width),
                        child_s.height.clamp(constraints.min_height, constraints.max_height),
                    ),
                    vec![Placement { size: child_s, position: crate::unit::Offset::new(0.0, 0.0) }],
                )
            }
            fn place(
                &self,
                nodes: &mut Vec<crate::layout::node::LayoutNode>,
                children: &[usize],
                placements: &[Placement],
            ) {
                for (&c, p) in children.iter().zip(placements.iter()) {
                    nodes[c].position = p.position;
                }
            }
        }

        #[derive(Debug)]
        struct ReadingLeaf {
            calls: Arc<AtomicUsize>,
            baseline_state: State<f32>,
        }
        impl MeasurePolicy for ReadingLeaf {
            fn measure(
                &self,
                _nodes: &mut Vec<crate::layout::node::LayoutNode>,
                _policies: &[Box<dyn MeasurePolicy>],
                _children: &[usize],
                constraints: Constraints,
            ) -> (Size, Vec<Placement>) {
                self.calls.fetch_add(1, Ordering::Relaxed);
                let _ = self.baseline_state.get();
                (Size::new(constraints.max_width, constraints.max_height), Vec::new())
            }
            fn place(
                &self,
                _nodes: &mut Vec<crate::layout::node::LayoutNode>,
                _children: &[usize],
                _placements: &[Placement],
            ) {}
            fn alignment_lines(
                &self,
                _nodes: &[crate::layout::node::LayoutNode],
                _children: &[usize],
            ) -> Option<Vec<(AlignmentLine, f32)>> {
                Some(vec![(AlignmentLine::FIRST_BASELINE, self.baseline_state.peek())])
            }
        }

        // Case 1: tight-constrained boundary absorbs layout-only invalidation when its size and
        // inherited alignment lines stay unchanged; falls back to root when baseline changes.
        let root_calls = Arc::new(AtomicUsize::new(0));
        let boundary_calls = Arc::new(AtomicUsize::new(0));
        let leaf_calls = Arc::new(AtomicUsize::new(0));
        let sibling_calls = Arc::new(AtomicUsize::new(0));
        let baseline = State::new(10.0f32);
        let sibling_state = State::new(5.0f32);
        let mut composer = Composer::new();
        let rc = root_calls.clone();
        let bc = boundary_calls.clone();
        let lc = leaf_calls.clone();
        let sc = sibling_calls.clone();
        let b_state = baseline.clone();
        let s_state = sibling_state.clone();
        composer.compose(move |ctx| {
            let k_root = ctx.next_key();
            ctx.start_container(k_root, Modifier::new(), RootRow { calls: rc.clone(), tight_first: true });
            let k_b = ctx.next_key();
            ctx.start_container(k_b, Modifier::new(), FixedBoundary { calls: bc.clone(), loosen_child: true });
            let k_l = ctx.next_key();
            ctx.start_container(k_l, Modifier::new(), ReadingLeaf { calls: lc.clone(), baseline_state: b_state.clone() });
            ctx.end_node();
            ctx.end_node();
            let k_s = ctx.next_key();
            ctx.start_container(k_s, Modifier::new(), ReadingLeaf { calls: sc.clone(), baseline_state: s_state.clone() });
            ctx.end_node();
            ctx.end_node();
        });
        let root_c = Constraints::fixed(200.0, 60.0);
        composer.layout(root_c);
        assert_eq!((root_calls.load(Ordering::Relaxed), boundary_calls.load(Ordering::Relaxed), leaf_calls.load(Ordering::Relaxed), sibling_calls.load(Ordering::Relaxed)), (1, 1, 1, 1));

        // Same value does not trigger invalidation; mark leaf key directly to simulate a
        // layout-only state write whose boundary size and baseline stay identical.
        let root_idx = composer.arena.root.expect("root exists");
        let b_idx = composer.arena.nodes[root_idx].children[0];
        let leaf_idx = composer.arena.nodes[b_idx].children[0];
        let leaf_key = composer.arena.nodes[leaf_idx].slot_key;
        composer.layout_dirty_keys.insert(leaf_key);
        composer.layout(root_c);
        assert_eq!(root_calls.load(Ordering::Relaxed), 1, "tight boundary must shield root from relayout");
        assert_eq!(sibling_calls.load(Ordering::Relaxed), 1, "untouched sibling must not re-measure");
        assert_eq!(boundary_calls.load(Ordering::Relaxed), 2);
        assert_eq!(leaf_calls.load(Ordering::Relaxed), 2);

        // Changing the baseline emitted by the leaf invalidates the boundary's inherited
        // alignment lines, so Composer::layout must fall back to measuring root_idx.
        baseline.set(24.0);
        composer.layout(root_c);
        assert_eq!(root_calls.load(Ordering::Relaxed), 2, "baseline change must fall back to root");
        assert_eq!(composer.arena.nodes[root_idx].alignment_line(AlignmentLine::FIRST_BASELINE), Some(5.0));

        // Case 2: loose constraints prevent a node from acting as a relayout boundary.
        let loose_root_calls = Arc::new(AtomicUsize::new(0));
        let loose_boundary_calls = Arc::new(AtomicUsize::new(0));
        let loose_leaf_calls = Arc::new(AtomicUsize::new(0));
        let loose_sib_calls = Arc::new(AtomicUsize::new(0));
        let loose_state = State::new(10.0f32);
        let mut loose_composer = Composer::new();
        let lrc = loose_root_calls.clone();
        let lbc = loose_boundary_calls.clone();
        let llc = loose_leaf_calls.clone();
        let lsc = loose_sib_calls.clone();
        let ls = loose_state.clone();
        let ls2 = State::new(5.0f32);
        loose_composer.compose(move |ctx| {
            let k_root = ctx.next_key();
            ctx.start_container(k_root, Modifier::new(), RootRow { calls: lrc.clone(), tight_first: false });
            let k_b = ctx.next_key();
            ctx.start_container(k_b, Modifier::new(), FixedBoundary { calls: lbc.clone(), loosen_child: true });
            let k_l = ctx.next_key();
            ctx.start_container(k_l, Modifier::new(), ReadingLeaf { calls: llc.clone(), baseline_state: ls.clone() });
            ctx.end_node();
            ctx.end_node();
            let k_s = ctx.next_key();
            ctx.start_container(k_s, Modifier::new(), ReadingLeaf { calls: lsc.clone(), baseline_state: ls2.clone() });
            ctx.end_node();
            ctx.end_node();
        });
        loose_composer.layout(root_c);
        let l_root = loose_composer.arena.root.expect("loose root exists");
        let l_b = loose_composer.arena.nodes[l_root].children[0];
        let l_leaf = loose_composer.arena.nodes[l_b].children[0];
        let l_leaf_key = loose_composer.arena.nodes[l_leaf].slot_key;
        loose_composer.layout_dirty_keys.insert(l_leaf_key);
        loose_composer.layout(root_c);
        assert_eq!(loose_root_calls.load(Ordering::Relaxed), 2, "loose child must bubble to root");

        // Case 3: a tight leaf itself is the nearest boundary, shielding FixedBoundary too.
        let t_root_calls = Arc::new(AtomicUsize::new(0));
        let t_boundary_calls = Arc::new(AtomicUsize::new(0));
        let t_leaf_calls = Arc::new(AtomicUsize::new(0));
        let t_sib_calls = Arc::new(AtomicUsize::new(0));
        let mut tight_composer = Composer::new();
        let trc = t_root_calls.clone();
        let tbc = t_boundary_calls.clone();
        let tlc = t_leaf_calls.clone();
        let tsc = t_sib_calls.clone();
        let ts1 = State::new(10.0f32);
        let ts2 = State::new(5.0f32);
        tight_composer.compose(move |ctx| {
            let k_root = ctx.next_key();
            ctx.start_container(k_root, Modifier::new(), RootRow { calls: trc.clone(), tight_first: true });
            let k_b = ctx.next_key();
            ctx.start_container(k_b, Modifier::new(), FixedBoundary { calls: tbc.clone(), loosen_child: false });
            let k_l = ctx.next_key();
            ctx.start_container(k_l, Modifier::new(), ReadingLeaf { calls: tlc.clone(), baseline_state: ts1.clone() });
            ctx.end_node();
            ctx.end_node();
            let k_s = ctx.next_key();
            ctx.start_container(k_s, Modifier::new(), ReadingLeaf { calls: tsc.clone(), baseline_state: ts2.clone() });
            ctx.end_node();
            ctx.end_node();
        });
        tight_composer.layout(root_c);
        let t_root = tight_composer.arena.root.expect("tight root exists");
        let t_b = tight_composer.arena.nodes[t_root].children[0];
        let t_leaf = tight_composer.arena.nodes[t_b].children[0];
        tight_composer.layout_dirty_keys.insert(tight_composer.arena.nodes[t_leaf].slot_key);
        tight_composer.layout(root_c);
        assert_eq!(t_root_calls.load(Ordering::Relaxed), 1, "tight leaf shields root");
        assert_eq!(t_boundary_calls.load(Ordering::Relaxed), 1, "tight leaf shields FixedBoundary");
        assert_eq!(t_leaf_calls.load(Ordering::Relaxed), 2);
        assert_eq!(t_sib_calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn nested_ctx_key_scopes_isolate_overlapping_inner_ids_and_preserve_reorder_state() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let flip_outer = State::new(false);
        let flip_inner = State::new(false);
        let created = Arc::new(AtomicUsize::new(0));
        let fo = flip_outer.clone();
        let fi = flip_inner.clone();
        let cr = created.clone();

        let mut composer = Composer::new();
        let build = move |ctx: &mut ComposeCtx| {
            let outer_order: [u64; 2] = if fo.get() { [1, 0] } else { [0, 1] };
            let inner_order: [u64; 2] = if fi.get() { [1, 0] } else { [0, 1] };
            ctx.key("root", |ctx| {
                let rk = ctx.next_key();
                ctx.start_container(rk, Modifier::new(), crate::layout::BoxLayout::new());
                for outer_id in outer_order {
                    ctx.key(outer_id, |ctx| {
                        let ok = ctx.next_key();
                        ctx.start_container(ok, Modifier::new(), crate::layout::BoxLayout::new());
                        for inner_id in inner_order {
                            // Reuse the exact same integer ids (0, 1) across both outer scopes.
                            ctx.key(inner_id, |ctx| {
                                let ik = ctx.next_key();
                                if ctx.start_restartable_group(
                                    ik,
                                    Modifier::new(),
                                    crate::layout::BoxLayout::new(),
                                ) == GroupStatus::Enter
                                {
                                    let cr_inner = cr.clone();
                                    let _ = ctx.remember(|| {
                                        cr_inner.fetch_add(1, Ordering::Relaxed);
                                        (outer_id, inner_id)
                                    });
                                }
                                ctx.end_restartable_group();
                            });
                        }
                        ctx.end_node();
                    });
                }
                ctx.end_node();
            });
        };

        let c = Constraints::fixed(200.0, 200.0);
        composer.compose(&build);
        composer.layout(c);
        assert_eq!(created.load(Ordering::Relaxed), 4, "all 4 nested (outer, inner) slots must be distinct");

        // Reordering outer scopes preserves all 4 remembered slots.
        flip_outer.set(true);
        composer.compose(&build);
        composer.layout(c);
        assert_eq!(created.load(Ordering::Relaxed), 4, "outer reorder must keep nested slots alive");

        // Reordering inner scopes inside both outer scopes preserves all 4 remembered slots.
        flip_inner.set(true);
        composer.compose(&build);
        composer.layout(c);
        assert_eq!(created.load(Ordering::Relaxed), 4, "inner reorder must keep nested slots alive");
    }

    #[test]
    fn remembered_store_handles_empty_small_promotion_overwrite_and_sweep() {
        use super::super::slot_table::RememberedStore;

        assert!(
            std::mem::size_of::<RememberedStore>() <= 32,
            "RememberedStore must stay compact inline (no 48B HashMap)"
        );
        let mut store = RememberedStore::Empty;
        assert!(!store.has_unused(1));
        assert!(store.remove(1).is_none());

        // Insert 8 entries (stays in Small) and overwrite an existing key.
        for k in 0..8u64 {
            assert!(store.insert(k, (1, Box::new(k))).is_none());
        }
        assert!(matches!(store, RememberedStore::Small(_)));
        let prev = store.insert(3, (2, Box::new(30u64))).expect("overwrite returns previous");
        assert_eq!(prev.0, 1);
        assert_eq!(*prev.1.downcast_ref::<u64>().unwrap(), 3);
        assert!(matches!(store, RememberedStore::Small(_)));

        // 9th distinct key promotes seamlessly to boxed HashMap.
        assert!(store.insert(8, (2, Box::new(8u64))).is_none());
        assert!(matches!(store, RememberedStore::Map(_)));
        let (p, v) = store.get_mut(3).expect("key 3 survives promotion");
        assert_eq!(*p, 2);
        assert_eq!(*v.downcast_ref::<u64>().unwrap(), 30);

        // Unused entries from pass 1 are collected and removed; pass 2 entries stay.
        assert!(store.has_unused(2));
        let removed = store.take_unused(2);
        assert_eq!(removed.len(), 7);
        assert!(!store.has_unused(2));
        assert!(store.get_mut(3).is_some());
        assert!(store.get_mut(8).is_some());

        // Retaining a newer pass empties the store back to Empty.
        store.retain_pass(3);
        assert!(matches!(store, RememberedStore::Empty));
    }
}
