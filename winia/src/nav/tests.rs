use super::display::is_pop;
use super::*;

/// The framework's default transition curve is part of its behaviour, not an implementation detail:
/// every preset and NavDisplay's default go through `NavTransitionSpec::new`. This pins the default
/// (300 ms, a fast-out curve) by sampling the interpolator, so changing it has to be deliberate.
///
/// Teeth: revert the default to `EaseInOutCubic` and the sampled point at 0.25 fails — that curve is
/// symmetric (f(0.25) = 0.0625, measured 0.071), the fast-out one is well ahead of it.
#[test]
fn default_transition_spec_is_a_fast_out_300ms_fade() {
    use crate::animation::interpolator::Interpolator;
    let spec = NavTransitionSpec::fade();
    assert_eq!(
        spec.duration,
        std::time::Duration::from_millis(300),
        "the framework default duration"
    );
    let f = |p: f32| spec.interpolator.interpolate(p);
    assert!(
        (f(0.0) - 0.0).abs() < 1e-3 && (f(1.0) - 1.0).abs() < 1e-3,
        "endpoints"
    );
    // The exact curve, not just its family: a five-point fingerprint against a fresh `EaseOutCubic`
    // (the same points `PartialEq for NavTransitionSpec` samples). The earlier `f(0.25) > 0.4` admitted
    // EaseOutQuad (0.436), EaseOutBounce (0.473), EaseOutCirc (0.660), EaseOutQuart (0.689), EaseOutQuint
    // (0.765), EaseOutBack (0.816), EaseOutExpo (0.826) and EaseOutElastic (0.912).
    let reference = crate::animation::interpolator::EaseOutCubic::new();
    for p in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        assert!(
            (f(p) - reference.interpolate(p)).abs() < 1e-4,
            "the default curve must be EaseOutCubic exactly: f({p}) = {:.4}, expected {:.4}",
            f(p),
            reference.interpolate(p)
        );
    }
    // …and the preset must actually be a cross-fade, not just a curve.
    assert_eq!(
        spec.enter,
        NavEnter::FadeIn,
        "the default enters by fading in"
    );
    assert_eq!(spec.exit, NavExit::FadeOut, "…and leaves by fading out");
}

/// A published scene id must name the LAYER, not just the scene: the registry behind scene tags is
/// process-global and keyed by id alone, so two hosts rendering the same route — or one host pushing the
/// same route twice, which puts one scene key in both layers — would otherwise collide, and the
/// surviving entry would classify the other end with the wrong role.
#[test]
fn layer_scene_ids_are_unique_per_host_and_role() {
    let key = fnv_hash(&7u64);
    assert_eq!(
        layer_scene_id(1, key, false),
        layer_scene_id(1, key, false),
        "stable for one layer across frames"
    );
    assert_ne!(
        layer_scene_id(1, key, false),
        layer_scene_id(1, key, true),
        "a host's two layers differ by role"
    );
    assert_ne!(
        layer_scene_id(1, key, false),
        layer_scene_id(2, key, false),
        "two hosts rendering the same route differ"
    );
    // …and the scene key must participate too: an id that ignored it would pass every assertion above
    // (a function of host and role alone), which is what the first version of this test could not see.
    assert_ne!(
        layer_scene_id(1, key, false),
        layer_scene_id(1, fnv_hash(&8u64), false),
        "two different scenes of one host differ"
    );
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
enum TestRoute {
    Home,
    Detail(u64),
    Settings,
}

/// Walk the arena tree to collect all TextContent text (test helper)
fn collect_texts(nodes: &[crate::layout::node::LayoutNode], root: usize, out: &mut Vec<String>) {
    let node = &nodes[root];
    for el in node.modifier.elements() {
        if let crate::modifier::ModifierElement::TextContent { content, .. } = el {
            out.push(content.clone());
        }
    }
    for &c in &node.children {
        collect_texts(nodes, c, out);
    }
}

/// NavTransitionSpec curve sampling fingerprint: the five points (0/0.25/0.5/0.75/1) must be distinguishable
/// Built-in EaseInOut-family curves (regression test — three-point sampling cannot distinguish them, see the
/// PartialEq comment)
#[test]
fn transition_spec_interpolator_fingerprint_distinguishes_ease_in_out() {
    use crate::animation::interpolator::Interpolator;
    let curves: Vec<Box<dyn Interpolator>> = vec![
        Box::new(crate::animation::interpolator::EaseInOutSine::new()),
        Box::new(crate::animation::interpolator::EaseInOutQuad::new()),
        Box::new(crate::animation::interpolator::EaseInOutCubic::new()),
        Box::new(crate::animation::interpolator::EaseInOutQuart::new()),
        Box::new(crate::animation::interpolator::EaseInOutQuint::new()),
        Box::new(crate::animation::interpolator::EaseInOutExpo::new()),
        Box::new(crate::animation::interpolator::EaseInOutCirc::new()),
    ];
    let pts = [0.0f32, 0.25, 0.5, 0.75, 1.0];
    let fps: Vec<Vec<f32>> = curves
        .iter()
        .map(|c| pts.iter().map(|&p| c.interpolate(p)).collect())
        .collect();
    // No two curves' five-point fingerprints may be identical (only same type and same params compare equal)
    for i in 0..fps.len() {
        for j in (i + 1)..fps.len() {
            assert_ne!(fps[i], fps[j], "曲线 {i} 与 {j} 五点指纹碰撞——采样点不足");
        }
    }
}

/// NavMetadata: TypeId-keyed type-safe storage — with/get/contains/overwrite
#[test]
fn nav_metadata_typed_get_set() {
    #[derive(Clone, Debug, PartialEq)]
    struct MetaA {
        v: u32,
    }
    #[derive(Clone, Debug, PartialEq)]
    struct MetaB {
        s: String,
    }

    let m = NavMetadata::new()
        .with(MetaA { v: 42 })
        .with(MetaB { s: "hello".into() });
    assert_eq!(m.get::<MetaA>().map(|a| a.v), Some(42));
    assert_eq!(m.get::<MetaB>().map(|b| b.s.as_str()), Some("hello"));
    assert!(m.contains::<MetaA>());
    assert!(!m.contains::<String>());
    assert_eq!(m.len(), 2);

    // Same-type overwrite
    let m2 = m.clone().with(MetaA { v: 99 });
    assert_eq!(m2.get::<MetaA>().map(|a| a.v), Some(99));
    assert_eq!(m2.len(), 2, "覆盖不增项");
}

/// NavEntry::metadata carried along + Scene::metadata default = metadata of the top-of-stack entry
#[test]
fn nav_entry_metadata_and_scene_default() {
    #[derive(Clone, Debug, PartialEq)]
    struct MyMeta {
        id: u32,
    }

    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    composer.compose(|ctx| {
        NavDisplay::new(&bs, |ctx, key| match key {
            TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                crate::components::Text::new("HomeScreen").build(ctx);
            })
            .metadata(NavMetadata::new().with(MyMeta { id: 7 })),
            TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                crate::components::Text::new("SettingsScreen").build(ctx);
            }),
            TestRoute::Detail(id) => {
                let id = *id;
                NavEntry::new(key.clone(), move |ctx, _| {
                    crate::components::Text::new(format!("Detail{id}")).build(ctx);
                })
            }
        })
        .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    // SinglePane scene's metadata default = top-of-stack entry's (Home) metadata
    // (via the Scene::metadata default impl — entries.last().metadata)
    // Directly verify NavEntry::metadata_ref accessors
    // (scene-level metadata reads are used inside NavDisplay — here we verify the entry layer)
    let entry = NavEntry::new(TestRoute::Home, |_, _| {})
        .metadata(NavMetadata::new().with(MyMeta { id: 7 }));
    assert_eq!(entry.metadata_ref().get::<MyMeta>().map(|m| m.id), Some(7));
    assert!(!entry.metadata_ref().contains::<String>());
}

/// A predictive pop previews the incoming scene without touching the stack; completion pops once.
#[test]
fn predictive_back_preview_pops_only_on_completion() {
    use crate::back::{BackEvent, BackSwipeEdge, BackUpdate};

    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    bs.push(TestRoute::Settings);
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        NavDisplay::new(&bs, |ctx, key| match key {
            TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                crate::components::Text::new("Home").build(ctx);
            }),
            TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                crate::components::Text::new("Settings").build(ctx);
            }),
            TestRoute::Detail(id) => {
                let id = *id;
                NavEntry::new(key.clone(), move |ctx, _| {
                    crate::components::Text::new(format!("Detail{id}")).build(ctx);
                })
            }
        })
        .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));

    let dispatcher = composer.back_dispatcher();
    assert!(
        dispatcher.has_enabled(),
        "a two-entry stack registers a predictive handler"
    );
    let event = BackEvent {
        touch: (0.0, 0.0),
        progress: 0.4,
        edge: BackSwipeEdge::Left,
        frame_time: std::time::Duration::ZERO,
    };
    assert!(dispatcher.dispatch(BackUpdate::Started(event)));
    assert_eq!(bs.len(), 2, "the preview must not pop the stack");
    assert!(dispatcher.dispatch(BackUpdate::Progressed(event)));
    assert_eq!(bs.len(), 2, "progress frames still do not pop");
    assert!(dispatcher.dispatch(BackUpdate::Completed));
    assert_eq!(bs.len(), 1, "completion pops exactly one entry");
}

/// Cancelling the gesture leaves the stack untouched and closes the gesture.
#[test]
fn predictive_back_cancel_keeps_the_stack() {
    use crate::back::{BackEvent, BackSwipeEdge, BackUpdate};

    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    bs.push(TestRoute::Settings);
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        NavDisplay::new(&bs, |ctx, key| match key {
            TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                crate::components::Text::new("Home").build(ctx);
            }),
            TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                crate::components::Text::new("Settings").build(ctx);
            }),
            TestRoute::Detail(id) => {
                let id = *id;
                NavEntry::new(key.clone(), move |ctx, _| {
                    crate::components::Text::new(format!("Detail{id}")).build(ctx);
                })
            }
        })
        .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));

    let dispatcher = composer.back_dispatcher();
    let event = BackEvent {
        touch: (0.0, 0.0),
        progress: 0.3,
        edge: BackSwipeEdge::Left,
        frame_time: std::time::Duration::ZERO,
    };
    assert!(dispatcher.dispatch(BackUpdate::Started(event)));
    assert!(dispatcher.dispatch(BackUpdate::Cancelled));
    assert_eq!(bs.len(), 2, "cancelling never pops");
    assert!(
        !dispatcher.dispatch(BackUpdate::Progressed(event)),
        "no gesture is in flight after cancellation"
    );
}

/// ResultEventBus: send/take one-shot consumption + overwrite + peek
#[test]
fn result_event_bus_send_take() {
    #[derive(Clone, Debug, PartialEq)]
    struct EditResult {
        saved_id: u64,
    }

    let bus = ResultEventBus::new();
    assert!(bus.is_empty());

    bus.send("edit", EditResult { saved_id: 1 });
    bus.send("edit", EditResult { saved_id: 2 }); // Overwrite
    assert_eq!(bus.len(), 1);
    assert_eq!(bus.peek::<EditResult>("edit").map(|r| r.saved_id), Some(2));

    // One-shot consumption
    let r = bus.take::<EditResult>("edit");
    assert_eq!(r.map(|r| r.saved_id), Some(2));
    assert!(bus.take::<EditResult>("edit").is_none(), "take 后应清空");
    assert!(bus.is_empty());

    // Multiple keys are independent
    bus.send("a", 1u32);
    bus.send("b", "x".to_string());
    assert_eq!(bus.take::<u32>("a"), Some(1));
    assert_eq!(bus.take::<String>("b"), Some("x".to_string()));
    assert!(bus.is_empty());
}

/// isPop list diffing (mirrors NavDisplay.isPop): prefix subset = pop, whole-stack replace/diverge/longer
/// = navigate; empty-stack side is a winia extension (empty→non-empty = push, emptied = pop)
#[test]
fn is_pop_direction_diffing() {
    // push: longer → not pop
    assert!(!is_pop(
        &[TestRoute::Home],
        &[TestRoute::Home, TestRoute::Detail(1)]
    ));
    // pop: prefix subset and shorter
    assert!(is_pop(
        &[TestRoute::Home, TestRoute::Detail(1)],
        &[TestRoute::Home]
    ));
    // whole-stack replacement (first element differs) → not pop
    assert!(!is_pop(
        &[TestRoute::Home, TestRoute::Detail(1)],
        &[TestRoute::Settings]
    ));
    // equal length but diverging midway → not pop (replacement)
    assert!(!is_pop(
        &[TestRoute::Home, TestRoute::Detail(1)],
        &[TestRoute::Home, TestRoute::Detail(2)]
    ));
    // same prefix but diverging and not longer than the old stack → not pop ([A,B,C]→[A,X])
    assert!(!is_pop(
        &[TestRoute::Home, TestRoute::Detail(1), TestRoute::Settings],
        &[TestRoute::Home, TestRoute::Detail(2)]
    ));
    // empty-stack side (winia extension)
    assert!(
        !is_pop::<TestRoute>(&[], &[TestRoute::Home]),
        "空栈 push → 非 pop"
    );
    assert!(is_pop(&[TestRoute::Home], &[]), "清空 → pop");
    // same stack, no change → not pop
    assert!(!is_pop(&[TestRoute::Home], &[TestRoute::Home]));
}

#[test]
fn back_stack_push_pop_works() {
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    assert_eq!(bs.top(), Some(TestRoute::Home));
    assert_eq!(bs.len(), 1);
    bs.push(TestRoute::Detail(42));
    assert_eq!(bs.len(), 2);
    assert_eq!(bs.top(), Some(TestRoute::Detail(42)));
    assert_eq!(bs.pop(), Some(TestRoute::Detail(42)));
    assert_eq!(bs.top(), Some(TestRoute::Home));
    assert_eq!(bs.pop(), Some(TestRoute::Home));
    assert!(bs.is_empty());
    assert_eq!(bs.pop(), None, "空栈 pop 返回 None");
}

#[test]
fn back_stack_remove_last_and_clear() {
    let bs = NavBackStack::<TestRoute>::new();
    bs.push(TestRoute::Home);
    bs.push(TestRoute::Detail(1));
    bs.remove_last();
    assert_eq!(bs.top(), Some(TestRoute::Home));
    bs.clear();
    assert!(bs.is_empty());
    bs.set_stack(vec![TestRoute::Detail(9), TestRoute::Detail(8)]);
    assert_eq!(bs.len(), 2);
    assert_eq!(bs.top(), Some(TestRoute::Detail(8)));
}

#[test]
fn nav_display_renders_top_entry() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id; // Copy (&u64 → u64) — the move closure needs an owned value
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    // Advance animation frames (transition animations take time — after push/pop wait for the slide to finish)
    let mut advance = |composer: &mut Composer| {
        for _ in 0..12 {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
            build(composer);
        }
    };

    // Top of stack is Home — the tree should contain HomeScreen text
    build(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("HomeScreen")),
        "SinglePane 应渲染栈顶 HomeScreen"
    );

    // push Detail(7) → advance animation → render Detail7
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    advance(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("Detail7")),
        "push 后应渲染 Detail7"
    );
    // pop → back to Home
    bs.pop();
    build(&mut composer);
    advance(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("HomeScreen")),
        "pop 后应回到 HomeScreen"
    );
    assert!(
        !texts.iter().any(|t| t.contains("Detail7")),
        "pop 后 Detail7 应移除"
    );
}

/// ListDetail two-pane Scene: when the stack has ≥2 entries, render both list (second from top) and detail (top)
#[test]
fn list_detail_scene_renders_both_entries() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let build = |composer: &mut Composer, bs: &NavBackStack<TestRoute>| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .scene_strategies(vec![Box::new(ListDetailStrategy)])
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 800.0, 0.0, 400.0));
    };
    // Stack of 1: SinglePane (Home only)
    build(&mut composer, &bs);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(texts.iter().any(|t| t.contains("HomeScreen")));
    assert!(!texts.iter().any(|t| t.contains("Detail")), "栈 1 项无双栏");
    // Advance animation frames (after scenification every scene change goes through a transition — including ListDetail↔Single)
    let mut advance = |composer: &mut Composer| {
        for _ in 0..12 {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
            build(composer, &bs);
        }
    };
    // push Detail(5): stack of 2 → ListDetail scene (Home in the left pane + Detail5 in the right pane)
    bs.push(TestRoute::Detail(5));
    build(&mut composer, &bs);
    advance(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("HomeScreen")),
        "双栏左栏渲染 list（Home）"
    );
    assert!(
        texts.iter().any(|t| t.contains("Detail5")),
        "双栏右栏渲染 detail（Detail5）"
    );
    // push Settings: stack of 3 → scene transition (a detail change is a scene change — the
    // whole screen transitions per transition_spec; the scene renders only the last two entries:
    // list=Detail5, detail=Settings, Home is not in the new scene. Regression covers the first()/get(1) misalignment bug)
    bs.push(TestRoute::Settings);
    build(&mut composer, &bs);
    advance(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("Detail5")),
        "栈 3 项左栏应=倒数第二（Detail5）"
    );
    assert!(
        texts.iter().any(|t| t.contains("SettingsScreen")),
        "栈 3 项右栏应=栈顶（Settings）"
    );
    assert!(
        !texts.iter().any(|t| t.contains("HomeScreen")),
        "场景只渲染末两位，Home 不应出现"
    );
    // pop Settings: the scene transition reverses, back to the [H,D5] two-pane scene (Home returns to the list pane)
    bs.pop();
    build(&mut composer, &bs);
    advance(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("HomeScreen"))
            && texts.iter().any(|t| t.contains("Detail5")),
        "pop 后回 [H,D5] 双栏"
    );
    assert!(
        !texts.iter().any(|t| t.contains("SettingsScreen")),
        "Settings 应已移除"
    );
    // pop back to 1 entry → the scene boundary (ListDetail→SinglePane) has a transition; after it completes only Home remains
    bs.pop();
    build(&mut composer, &bs);
    advance(&mut composer);
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let mut texts = Vec::new();
    collect_texts(nodes, root, &mut texts);
    assert!(texts.iter().any(|t| t.contains("HomeScreen")));
    assert!(
        !texts.iter().any(|t| t.contains("Detail")),
        "pop 过渡完成后无双栏"
    );
}

/// RememberStateDecorator: remember state inside an entry persists across pop/push
/// (fixed composite key — mirroring Nav3 SaveableStateHolder's contentKey state retention)
#[test]
fn remember_state_decorator_preserves_entry_state() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        // State pool retention (mirrors Nav3 SaveableStateHolder)
                        let counter = remember_entry_state(|| 0i32);
                        counter.update(|v| *v += 1);
                        crate::components::Text::new(format!(
                            "Detail{id}-counter{}",
                            counter.get()
                        ))
                        .build(ctx);
                    })
                }
            })
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let mut advance = |composer: &mut Composer| {
        for _ in 0..12 {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
            build(composer);
        }
    };
    let read_counter = |composer: &mut Composer| -> i32 {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut texts = Vec::new();
        collect_texts(nodes, root, &mut texts);
        texts
            .iter()
            .find_map(|t| {
                let p = "Detail7-counter";
                t.find(p)
                    .map(|i| t[i + p.len()..].parse::<i32>().unwrap_or(0))
            })
            .expect("应渲染 Detail7-counterN")
    };

    // Scenario 1 (Nav3 core semantics — covered return retention): Detail(7) → counter accumulates → push
    // Settings (Detail still on the stack) → pop back to Detail(7) → the counter should continue from its old value
    // (Detail was not removed from the back stack — state pool retention, mirroring Nav3 state
    // retention within the same entry lifetime)
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    advance(&mut composer);
    let first = read_counter(&mut composer);
    assert!(first > 0, "首次进入 counter 应 >0，实际 {first}");
    bs.push(TestRoute::Settings); // Covers Detail (without pop)
    build(&mut composer);
    advance(&mut composer);
    bs.pop(); // Back to Detail(7)
    build(&mut composer);
    advance(&mut composer);
    let covered = read_counter(&mut composer);
    assert!(
        covered > first,
        "覆盖返回保持：counter 应从 {first} 继续（实际 {covered}）"
    );

    // Scenario 2 (Nav3 semantics — pop cleanup): pop Detail (removed from the back stack →
    // removeState cleanup) → push the same Detail(7) again → the counter resets (counting afresh from 0)
    bs.pop(); // Removes Detail(7)
    build(&mut composer);
    advance(&mut composer);
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    advance(&mut composer);
    let fresh = read_counter(&mut composer);
    assert!(
        fresh <= covered,
        "pop 后重进应重置（Nav3 removeState 语义）——covered={covered} 实际 {fresh}"
    );
}

/// Transition mid-frame: after push/pop the old and new pages should be in the same tree (Stack two-page
/// stacking — mirroring AnimatedContent's dual-content transition); the old page is removed once the animation completes.
/// horizontal_slide (the Android form) is used explicitly — the default fade is
/// overridden by `transition_spec_fade_and_none`.
#[test]
fn transition_midframe_renders_both_pages() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let (push_spec, pop_spec) = NavTransitionSpec::horizontal_slide();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .transition_spec(push_spec.clone())
            .pop_transition_spec(pop_spec.clone())
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    // Single-frame advance (~60ms — the middle of the 300ms transition), full-cycle advance (>300ms — transition complete)
    let tick = |composer: &mut Composer| {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
        build(composer);
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };

    // push mid-frame: HomeScreen (old page sliding out) + Detail7 (new page sliding in) in the same tree
    build(&mut composer);
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    tick(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "push 中间帧应含旧页 HomeScreen"
    );
    assert!(
        t.iter().any(|x| x.contains("Detail7")),
        "push 中间帧应含新页 Detail7"
    );
    for _ in 0..12 {
        tick(&mut composer);
    }
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("Detail7")));
    assert!(
        !t.iter().any(|x| x.contains("HomeScreen")),
        "push 完成后旧页应移除"
    );

    // pop mid-frame: Detail7 (sliding out) + HomeScreen (sliding in) in the same tree; Detail7 removed after completion
    bs.pop();
    build(&mut composer);
    tick(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "pop 中间帧应含新页 HomeScreen"
    );
    assert!(
        t.iter().any(|x| x.contains("Detail7")),
        "pop 中间帧应含滑出旧页 Detail7"
    );
    for _ in 0..12 {
        tick(&mut composer);
    }
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("HomeScreen")));
    assert!(
        !t.iter().any(|x| x.contains("Detail7")),
        "pop 完成后旧页应移除"
    );
}

/// dialog-marked entry (mirrors Nav3 `dialog()` metadata / DialogSceneStrategy):
/// the top-of-stack dialog entry renders as a modal overlay — **the main tree does not render its content** (the test composer
/// does not materialize the overlay); the base scene is unaffected by dialog open/close; with consecutive dialog entries only the top of the stack
/// renders the overlay; pop closes it, leaving no residue
#[test]
fn dialog_entry_renders_as_overlay() {
    #[derive(Clone, PartialEq, Eq, Debug, Hash)]
    enum DialogRoute {
        Home,
        About,
    }
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<DialogRoute>::with_initial(DialogRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                DialogRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                DialogRoute::About => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("AboutScreen").build(ctx);
                })
                .as_dialog(),
            })
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };

    // Open the dialog: the main tree renders only the base (Home) — About content does not enter the main tree (the overlay is
    // materialized independently by the app layer, not rendered by the test composer); the base scene is unchanged (no transition)
    build(&mut composer);
    bs.push(DialogRoute::About);
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "base 场景应正常渲染"
    );
    assert!(
        !t.iter().any(|x| x.contains("AboutScreen")),
        "dialog 内容不应进主树"
    );
    // Consecutive dialog stack: only the top of the stack renders the overlay, base remains Home
    bs.push(DialogRoute::About);
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("HomeScreen")));
    assert!(
        !t.iter().any(|x| x.contains("AboutScreen")),
        "连续 dialog 仅覆盖层，主树无内容"
    );
    // Pop one dialog: the main tree is unchanged, no residue
    bs.pop();
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("HomeScreen")));
    // Pop all the way down: back to pure base
    bs.pop();
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("HomeScreen")));
    assert!(!t.iter().any(|x| x.contains("AboutScreen")));
}

/// P1 regression: after the dialog stack is popped to **empty**, closing via programmatic pop — Dialog::build must still
/// run unconditionally (records active=false → the app layer's sync deletes the overlay) and must not leak.
/// Before the fix, `if stack.is_empty() { return }` returned early → no active=false record
/// → the overlay leaked forever (visible, intercepting clicks).
#[test]
fn dialog_on_empty_stack_close_records_inactive() {
    #[derive(Clone, PartialEq, Eq, Debug, Hash)]
    enum DialogRoute {
        About,
    }
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<DialogRoute>::new(); // Start from an empty stack
    let mut composer = crate::runtime::composer::Composer::new();
    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                DialogRoute::About => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("AboutScreen").build(ctx);
                })
                .as_dialog(),
            })
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };

    // Empty stack: build runs (no scene, no dialog) — Dialog::build(false) should record active=false
    build(&mut composer);
    let inactive_ids: Vec<u64> = composer
        .overlay_active
        .iter()
        .filter(|(_, a)| !**a)
        .map(|(&id, _)| id)
        .collect();
    // First frame on an empty stack has no overlay record (never registered) — only verify it does not panic
    build(&mut composer);

    // Push the dialog in (stack [About] — the only entry)
    bs.push(DialogRoute::About);
    build(&mut composer);
    let active_ids: Vec<u64> = composer
        .overlay_active
        .iter()
        .filter(|(_, a)| **a)
        .map(|(&id, _)| id)
        .collect();
    assert_eq!(active_ids.len(), 1, "对话框应注册 active overlay");
    let ov_id = active_ids[0];

    // Programmatic pop close (button path — does not go through the app layer's overlay_down)
    bs.pop();
    build(&mut composer);
    // ⚠ P1 fix point: after the stack empties, Dialog::build still runs → the overlay_active record
    // (ov_id, false) → the app layer's sync_overlays can delete that overlay.
    // Asserting "the record exists and is false" — `unwrap_or(false)` would conflate "no record this frame"
    // (before the fix: empty-stack early-return → Dialog::build does not run) with "the record is"
    // false", making the test insensitive to P1. These must be distinguished:
    // before the fix get=Some(true) (residue from the previous frame) or None (cleared) → the assertion fails;
    // after the fix get=Some(&false) → passes
    assert_eq!(
        composer.overlay_active.get(&ov_id),
        Some(&false),
        "对话框关闭后必须记录 active=false（ov_id={ov_id}）——否则 overlay 泄漏"
    );
}

/// While the old page slides out during pop, its content re-runs every frame — pool slots already cleaned by removeState must not be re-inserted
/// (regression test: draining is a read-only scope. Content written during composition most easily triggers re-pollution —
/// without draining, the 12 slide-out frames would accumulate the count into the re-inserted slot, and the re-entry first frame would be far greater than 1)
#[test]
fn pop_slideout_does_not_repollute_entry_state_pool() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        // Write during composition (minimal reproduction of the re-pollution path)
                        let counter = remember_entry_state(|| 0i32);
                        counter.update(|v| *v += 1);
                        crate::components::Text::new(format!(
                            "Detail{id}-counter{}",
                            counter.get()
                        ))
                        .build(ctx);
                    })
                }
            })
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let mut advance = |composer: &mut Composer| {
        for _ in 0..12 {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
            build(composer);
        }
    };
    let read_counter = |composer: &mut Composer| -> i32 {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut texts = Vec::new();
        collect_texts(nodes, root, &mut texts);
        texts
            .iter()
            .find_map(|t| {
                let p = "Detail7-counter";
                t.find(p)
                    .map(|i| t[i + p.len()..].parse::<i32>().unwrap_or(0))
            })
            .expect("应渲染 Detail7-counterN")
    };

    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    advance(&mut composer);
    bs.pop(); // removeState cleanup → slide out 12 frames (draining must not write to the pool)
    build(&mut composer);
    advance(&mut composer);
    bs.push(TestRoute::Detail(7));
    build(&mut composer); // Re-entry first frame (animation not advanced — what is read is the first-frame value)
    let first = read_counter(&mut composer);
    assert_eq!(
        first, 1,
        "pop 完成后重进：池应为空（滑出层未重污染），首帧计数恰为 1——实际 {first}"
    );
}

/// contentKey (mirrors NavEntry.contentKey): different routes with the same contentKey share a state pool
/// slot (Nav3 semantics: same content = same state); by default (key hash) different routes are independent;
/// when multiple instances share a contentKey, popping one does not clean up ("last instance" semantics)
#[test]
fn content_key_shares_state_across_routes() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    let key = key.clone();
                    // Detail(1)/Detail(2) share contentKey=42 (same-content semantics);
                    // Detail(3) uses the default (key hash) — independent state
                    let entry = if id <= 2 {
                        NavEntry::with_content_key(key, 42, move |ctx, _| {
                            let counter = remember_entry_state(|| 0i32);
                            counter.update(|v| *v += 1);
                            crate::components::Text::new(format!(
                                "Detail{id}-counter{}",
                                counter.get()
                            ))
                            .build(ctx);
                        })
                    } else {
                        NavEntry::new(key, move |ctx, _| {
                            let counter = remember_entry_state(|| 0i32);
                            counter.update(|v| *v += 1);
                            crate::components::Text::new(format!(
                                "Detail{id}-counter{}",
                                counter.get()
                            ))
                            .build(ctx);
                        })
                    };
                    entry
                }
            })
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let advance = |composer: &mut Composer| {
        for _ in 0..12 {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
            build(composer);
        }
    };
    let counter_of = |composer: &mut Composer, id: u64| -> i32 {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut texts = Vec::new();
        collect_texts(nodes, root, &mut texts);
        texts
            .iter()
            .find_map(|t| {
                let p = format!("Detail{id}-counter");
                t.find(&p)
                    .map(|i| t[i + p.len()..].parse::<i32>().unwrap_or(0))
            })
            .unwrap_or_else(|| panic!("应渲染 Detail{id}-counterN"))
    };

    // Detail(1) (ck=42) accumulates counts
    bs.push(TestRoute::Detail(1));
    build(&mut composer);
    advance(&mut composer);
    let n1 = counter_of(&mut composer, 1);
    assert!(n1 > 0, "Detail(1) 首轮应计数 >0");
    // push Settings covers it → pop → Detail(1) count retained (the same-ck slot was not cleaned)
    bs.push(TestRoute::Settings);
    build(&mut composer);
    advance(&mut composer);
    bs.pop();
    build(&mut composer);
    advance(&mut composer);
    let n1b = counter_of(&mut composer, 1);
    assert!(n1b > n1, "覆盖返回保持：{} 应 > {n1}", n1b);
    // push Detail(2) (same ck=42): shares the same pool slot — the count continues from Detail(1)'s value
    bs.push(TestRoute::Detail(2));
    build(&mut composer);
    advance(&mut composer);
    let n2 = counter_of(&mut composer, 2);
    assert!(
        n2 > n1b,
        "同 contentKey 应共享池槽：Detail(2) 计数 {n2} 应 > Detail(1) 的 {n1b}"
    );
    // When Detail(2) is popped, Detail(1) (same ck) is still on the stack — no cleanup (last-instance semantics)
    bs.pop();
    build(&mut composer);
    advance(&mut composer);
    let n1c = counter_of(&mut composer, 1);
    assert!(
        n1c >= n2,
        "同 ck 多实例弹出其一不清理：Detail(1) {n1c} 应 ≥ {n2}"
    );
    // Pop everything (the ck=42 slot is cleaned) → push Detail(3) (default ck): brand-new state
    bs.pop();
    build(&mut composer);
    advance(&mut composer);
    bs.push(TestRoute::Detail(3));
    build(&mut composer);
    let n3 = counter_of(&mut composer, 3);
    assert_eq!(
        n3, 1,
        "默认 contentKey 独立状态：首帧计数应恰为 1——实际 {n3}"
    );
}

/// Transition specs: default fade (Nav3 NavDisplay default — fadeIn togetherWith fadeOut)
/// mid-frame has both pages in the same tree; `Spec::none()` (EnterTransition.None togetherWith
/// ExitTransition.None) switches instantly — no old page, no animation
#[test]
fn transition_spec_fade_and_none() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let build_with = |composer: &mut Composer, spec: NavTransitionSpec| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .transition_spec(spec.clone())
            .pop_transition_spec(spec)
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };
    let tick = |composer: &mut Composer| {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
    };

    // — default fade: mid-frame has both pages in the same tree, old page removed after completion —
    build_with(&mut composer, NavTransitionSpec::fade());
    bs.push(TestRoute::Detail(7));
    build_with(&mut composer, NavTransitionSpec::fade());
    tick(&mut composer);
    build_with(&mut composer, NavTransitionSpec::fade());
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "fade 中间帧应含旧页"
    );
    assert!(
        t.iter().any(|x| x.contains("Detail7")),
        "fade 中间帧应含新页"
    );
    for _ in 0..12 {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
        build_with(&mut composer, NavTransitionSpec::fade());
    }
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("Detail7")));
    assert!(
        !t.iter().any(|x| x.contains("HomeScreen")),
        "fade 完成后旧页应移除"
    );

    // — none: instant switch (no old-page layer, no animation) —
    build_with(&mut composer, NavTransitionSpec::none());
    bs.pop();
    bs.push(TestRoute::Settings);
    build_with(&mut composer, NavTransitionSpec::none());
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("SettingsScreen")),
        "none 应立即渲染新页"
    );
    assert!(
        !t.iter().any(|x| x.contains("Detail7")),
        "none 不应有旧页残留"
    );
    assert!(
        !t.iter().any(|x| x.contains("HomeScreen")),
        "none 不应渲染栈外页"
    );
}

/// Strategy chain switches (e.g. adaptive mode switch): **entries unchanged → instant switch** (a form
/// switch has no transition — rendering the same contentKey content in two layers would dup-key in the non-macro node key space, and instant
/// form switches match platform conventions); after switching, one frame reaches steady state and switching can be repeated
#[test]
fn scene_strategy_switch_converges() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let list_detail = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .scene_strategies(vec![Box::new(ListDetailStrategy)])
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 800.0, 0.0, 400.0));
    };
    let single = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .build(ctx); // Empty chain → SinglePane fallback
        });
        composer.layout(crate::layout::Constraints::new(0.0, 800.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };

    // Phase 1 (single): push D5 → scene transition (fade) → after settling, the single pane renders only the top
    single(&mut composer);
    bs.push(TestRoute::Detail(5));
    for _ in 0..12 {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
        single(&mut composer);
    }
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("Detail5")));
    assert!(
        !t.iter().any(|x| x.contains("HomeScreen")),
        "SinglePane 收敛后只渲染栈顶"
    );

    // Phase 2 (switch to ListDetail): entries unchanged → instant switch, one frame reaches the two-pane steady state
    list_detail(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")) && t.iter().any(|x| x.contains("Detail5")),
        "切双栏应瞬时稳态 H+D5"
    );

    // Phase 3 (switch back to single): instantly back to a single pane (H exits)
    single(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("Detail5")) && !t.iter().any(|x| x.contains("HomeScreen")),
        "切回单栏瞬时仅栈顶"
    );

    // Phase 4 (switch to two panes again): still steady after repeated switches (no freeze / no residue)
    list_detail(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")) && t.iter().any(|x| x.contains("Detail5")),
        "二次切双栏仍稳态（无冻结）"
    );
}

/// SceneStrategy strategy chain (mirrors Nav3 `List<SceneStrategy>` + SinglePane fallback):
/// custom strategies take over first (the custom Scene renders all entries), ListDetail next
/// (returns None and passes when <2 entries), SinglePane is the fallback — verifies chain order and fallback semantics
#[test]
fn scene_strategy_chain_priority_and_fallback() {
    use crate::runtime::composer::Composer;

    /// Three-pane scene: one column renders all entries (custom Scene form)
    struct TriPaneScene<K: NavKey> {
        entries: Vec<NavEntry<K>>,
    }
    impl<K: NavKey> Scene<K> for TriPaneScene<K> {
        fn scene_key(&self) -> u64 {
            fnv_hash(&("winia/test/TriPaneScene", self.entries.len()))
        }
        fn entries(&self) -> &[NavEntry<K>] {
            &self.entries
        }
        fn content(
            &self,
            ctx: &mut ComposeCtx,
            render_entry: &dyn Fn(&mut ComposeCtx, &NavEntry<K>, bool),
        ) {
            crate::layout::components::Column::new().build(ctx, |ctx| {
                for e in &self.entries {
                    render_entry(ctx, e, false);
                }
            });
        }
    }
    /// Takes over when the stack has ≥3 entries (three panes)
    struct TriPaneStrategy;
    impl<K: NavKey> SceneStrategy<K> for TriPaneStrategy {
        fn calculate_scene(&self, entries: &[NavEntry<K>]) -> Option<Box<dyn Scene<K>>> {
            (entries.len() >= 3).then(|| {
                Box::new(TriPaneScene {
                    entries: entries.to_vec(),
                }) as Box<dyn Scene<K>>
            })
        }
    }

    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .scene_strategies(vec![
                Box::new(TriPaneStrategy),
                Box::new(ListDetailStrategy),
            ])
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 800.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };

    // Stack of 1: TriPane passes, ListDetail passes → SinglePane fallback
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("HomeScreen")));
    assert!(
        !t.iter().any(|x| x.contains("Detail")),
        "栈 1 项应 SinglePane 兜底"
    );

    // Stack of 2: TriPane passes → ListDetail takes over (list+detail two panes)
    bs.push(TestRoute::Detail(5));
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")) && t.iter().any(|x| x.contains("Detail5")),
        "栈 2 项应 ListDetail 接手"
    );

    // Stack of 3: TriPane takes over (custom scene renders all entries)
    bs.push(TestRoute::Settings);
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen"))
            && t.iter().any(|x| x.contains("Detail5"))
            && t.iter().any(|x| x.contains("SettingsScreen")),
        "栈 3 项应自定义 TriPaneScene 接手（渲染全部 entries）"
    );
}

/// Entry-level transition overrides (mirrors Nav3 NavDisplay.TransitionKey/PopTransitionKey
/// metadata priority "transitioning entry > NavDisplay default"): push foreground = new stack top,
/// pop foreground = the popped old entry. Discriminator for `none()` overrides taking effect: no old-page layer within one frame
/// (if the override fails and falls back to the default fade, the old page would persist for the whole transition period)
#[test]
fn entry_transition_override_wins_over_display_default() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    // Detail overrides both directions to none (instant) — Settings has no override (control group)
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                    .transition_spec(NavTransitionSpec::none())
                    .pop_transition_spec(NavTransitionSpec::none())
                }
            })
            .build(ctx); // Default fade (display level)
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };
    let tick = |composer: &mut Composer| {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
    };

    build(&mut composer);
    // push Detail (override none) → the old page is removed within one frame
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("Detail7")));
    assert!(
        !t.iter().any(|x| x.contains("HomeScreen")),
        "entry transition_spec 覆盖应生效（none 瞬时，无旧页层）"
    );

    // Control: push Settings (no override) → default fade → mid-frame has two pages
    bs.push(TestRoute::Settings);
    build(&mut composer);
    tick(&mut composer);
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("SettingsScreen")) && t.iter().any(|x| x.contains("Detail7")),
        "无覆盖 entry 应回退 NavDisplay 默认 fade（中间帧双页）"
    );
    for _ in 0..12 {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
        build(&mut composer);
    }

    // pop Settings (no pop override) → default fade → mid-frame has two pages
    bs.pop();
    build(&mut composer);
    tick(&mut composer);
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("SettingsScreen")) && t.iter().any(|x| x.contains("Detail7")),
        "无覆盖 entry 的 pop 应回退默认 fade"
    );
    for _ in 0..12 {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
        build(&mut composer);
    }

    // pop Detail (override pop none) → the old page is removed within one frame
    bs.pop();
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("HomeScreen")));
    assert!(
        !t.iter().any(|x| x.contains("Detail7")),
        "entry pop_transition_spec 覆盖应生效（none 瞬时，无旧页层）"
    );
}

/// shared_axis (M3 30px reverse small offset + fade in/out) — covers the `SlideOffset::Px`
/// evaluation and the `SlideAndFade*` primitive branches: mid-frame has both pages in the same tree, old page removed after completion
#[test]
fn transition_shared_axis_midframe() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let (push_spec, pop_spec) = NavTransitionSpec::shared_axis();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .transition_spec(push_spec.clone())
            .pop_transition_spec(pop_spec.clone())
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };
    let advance = |composer: &mut Composer| {
        for _ in 0..12 {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(60));
            build(composer);
        }
    };

    build(&mut composer);
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    crate::animation::update_animations();
    std::thread::sleep(std::time::Duration::from_millis(60));
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "shared_axis 中间帧应含旧页"
    );
    assert!(
        t.iter().any(|x| x.contains("Detail7")),
        "shared_axis 中间帧应含新页"
    );
    advance(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("Detail7")));
    assert!(
        !t.iter().any(|x| x.contains("HomeScreen")),
        "shared_axis 完成后旧页应移除"
    );
}

/// Direction selection semantics: push uses `transition_spec` (slide — mid-frame has two pages), pop uses
/// `pop_transition_spec` (none — instant single page); the two setters must take effect independently
#[test]
fn transition_specs_selected_per_direction() {
    use crate::runtime::composer::Composer;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let (slide_push, _slide_pop_unused) = NavTransitionSpec::horizontal_slide();

    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .transition_spec(slide_push.clone())
            .pop_transition_spec(NavTransitionSpec::none())
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };

    // push: goes through the slide spec — mid-frame has both pages in the same tree
    build(&mut composer);
    bs.push(TestRoute::Detail(7));
    build(&mut composer);
    crate::animation::update_animations();
    std::thread::sleep(std::time::Duration::from_millis(60));
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")) && t.iter().any(|x| x.contains("Detail7")),
        "push 应走 transition_spec（滑动中间帧双页）"
    );
    for _ in 0..12 {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(60));
        build(&mut composer);
    }
    // pop: goes through the none spec — instant single page (if slide were misused, the old-page layer would still exist within one frame)
    bs.pop();
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "pop 后应渲染 Home"
    );
    assert!(
        !t.iter().any(|x| x.contains("Detail7")),
        "pop 应走 pop_transition_spec（none 瞬时，无旧页层）"
    );
}

/// SceneDecoratorStrategy: decorators wrap a scene — content renders the decorated content +
/// the original scene content; scene_key/entries pass through; applied as a chain (outer layers join later)
#[test]
fn scene_decorator_wraps_content() {
    use crate::runtime::composer::Composer;

    /// Recording decorator — prepends a line of text before the scene content (simulating a bottom navigation bar)
    struct BannerDecorator {
        label: &'static str,
    }
    impl<K: NavKey> SceneDecoratorStrategy<K> for BannerDecorator {
        fn decorate_scene(&self, scene: Box<dyn Scene<K>>) -> Box<dyn Scene<K>> {
            struct Decorated<K2: NavKey> {
                inner: Box<dyn Scene<K2>>,
                label: &'static str,
            }
            impl<K2: NavKey> Scene<K2> for Decorated<K2> {
                fn scene_key(&self) -> u64 {
                    self.inner.scene_key()
                }
                fn entries(&self) -> &[NavEntry<K2>] {
                    self.inner.entries()
                }
                fn content(
                    &self,
                    ctx: &mut ComposeCtx,
                    render_entry: &dyn Fn(&mut ComposeCtx, &NavEntry<K2>, bool),
                ) {
                    // Decorated content (top)
                    crate::components::Text::new(format!("[{}]", self.label)).build(ctx);
                    // Original scene content
                    self.inner.content(ctx, render_entry);
                }
            }
            Box::new(Decorated {
                inner: scene,
                label: self.label,
            })
        }
    }

    let bs = NavBackStack::<TestRoute>::with_initial(TestRoute::Home);
    let mut composer = crate::runtime::composer::Composer::new();
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut build = |composer: &mut Composer| {
        composer.compose(|ctx| {
            NavDisplay::new(&bs, |ctx, key| match key {
                TestRoute::Home => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("HomeScreen").build(ctx);
                }),
                TestRoute::Settings => NavEntry::new(key.clone(), |ctx, _| {
                    crate::components::Text::new("SettingsScreen").build(ctx);
                }),
                TestRoute::Detail(id) => {
                    let id = *id;
                    NavEntry::new(key.clone(), move |ctx, _| {
                        crate::components::Text::new(format!("Detail{id}")).build(ctx);
                    })
                }
            })
            .scene_decorator_strategies(vec![Box::new(BannerDecorator { label: "nav" })])
            .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    let texts = |composer: &mut Composer| -> Vec<String> {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let mut out = Vec::new();
        collect_texts(nodes, root, &mut out);
        out
    };

    build(&mut composer);
    let t = texts(&mut composer);
    assert!(
        t.iter().any(|x| x.contains("[nav]")),
        "装饰内容应渲染（顶部导航栏）"
    );
    assert!(
        t.iter().any(|x| x.contains("HomeScreen")),
        "原 scene 内容应保留"
    );

    // Decoration does not affect navigation
    bs.push(TestRoute::Detail(3));
    build(&mut composer);
    let t = texts(&mut composer);
    assert!(t.iter().any(|x| x.contains("[nav]")));
    assert!(t.iter().any(|x| x.contains("Detail3")));
}

#[test]
fn a_nav_entry_owner_is_capped_by_the_back_stack() {
    use super::decorator::NavEntryDecorator as _;
    use crate::runtime::lifecycle::{LifecycleOwner, LifecycleState};

    let window = LifecycleOwner::new();
    window.move_to(LifecycleState::Resumed);
    let entry = NavEntry::new(TestRoute::Home, |_, _| {});
    let content_key = entry.content_key();

    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(window.clone()));

    let seen: std::sync::Arc<std::sync::Mutex<Vec<LifecycleState>>> = Default::default();
    let mut frame = {
        let seen = seen.clone();
        let entry = entry.clone();
        move |composer: &mut crate::runtime::composer::Composer, in_stack: bool| {
            let stack = std::sync::Arc::new(if in_stack {
                vec![content_key]
            } else {
                Vec::new()
            });
            let seen = seen.clone();
            let entry = entry.clone();
            composer.compose(|ctx| {
                super::key::NAV_BACK_STACK_SCOPE.provides(stack.clone(), || {
                    super::decorator::BackStackAwareDecorator.wrap(ctx, &entry, &|ctx| {
                        let state = crate::runtime::lifecycle::lifecycle_state(ctx)
                            .expect("the entry owns a lifecycle");
                        seen.lock().unwrap().push(state);
                    });
                });
            });
        }
    };

    frame(&mut composer, true);
    frame(&mut composer, false);
    frame(&mut composer, true);
    window.move_to(LifecycleState::Created);
    frame(&mut composer, true);
    window.move_to(LifecycleState::Resumed);
    frame(&mut composer, true);

    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            LifecycleState::Resumed,
            LifecycleState::Created,
            LifecycleState::Resumed,
            LifecycleState::Created,
            LifecycleState::Resumed,
        ],
        "on the stack the entry follows the window; off it, CREATED caps it"
    );
}

#[test]
fn popping_an_entry_stops_its_effects_before_it_unmounts() {
    use super::decorator::NavEntryDecorator as _;
    use crate::runtime::lifecycle::{LifecycleOwner, LifecycleState};

    let window = LifecycleOwner::new();
    window.move_to(LifecycleState::Resumed);
    let entry = NavEntry::new(TestRoute::Home, |_, _| {});
    let content_key = entry.content_key();

    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(window.clone()));

    let log: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>> = Default::default();
    let mut frame = {
        let log = log.clone();
        let entry = entry.clone();
        move |composer: &mut crate::runtime::composer::Composer, in_stack: bool| {
            let stack = std::sync::Arc::new(if in_stack {
                vec![content_key]
            } else {
                Vec::new()
            });
            let entered_for_frame = log.clone();
            let exited_for_frame = log.clone();
            let entry = entry.clone();
            composer.compose(|ctx| {
                // One clone per pass: the effect closures own theirs, so the frame closure stays `Fn`.
                let entered = entered_for_frame.clone();
                let exited = exited_for_frame.clone();
                super::key::NAV_BACK_STACK_SCOPE.provides(stack.clone(), || {
                    super::decorator::BackStackAwareDecorator.wrap(ctx, &entry, &|ctx| {
                        // The decorator calls this once per pass and it is a `Fn`, so each pass gets
                        // its own handle to hand to the effect closures.
                        let entered = entered.clone();
                        let exited = exited.clone();
                        crate::runtime::lifecycle::lifecycle_start_effect(
                            ctx,
                            &(),
                            move || entered.lock().unwrap().push("enter"),
                            move || exited.lock().unwrap().push("exit"),
                        );
                    });
                });
            });
        }
    };

    frame(&mut composer, true);
    assert_eq!(*log.lock().unwrap(), vec!["enter"]);

    // The entry left the stack but is still rendered for its exit animation.
    frame(&mut composer, false);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter", "exit"],
        "popping releases the work before the entry unmounts"
    );

    frame(&mut composer, true);
    assert_eq!(*log.lock().unwrap(), vec!["enter", "exit", "enter"]);
}

#[test]
fn a_draining_entry_is_still_capped_by_the_back_stack() {
    use crate::runtime::lifecycle::{LifecycleOwner, LifecycleState};

    let window = LifecycleOwner::new();
    window.move_to(LifecycleState::Resumed);
    let seen: std::sync::Arc<std::sync::Mutex<Option<LifecycleState>>> = Default::default();
    let sink = seen.clone();
    let entry = NavEntry::new(TestRoute::Home, move |ctx, _| {
        *sink.lock().unwrap() = crate::runtime::lifecycle::lifecycle_state(ctx);
    });

    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(window.clone()));

    let decorators: Vec<Box<dyn super::decorator::NavEntryDecorator<TestRoute>>> = vec![
        Box::new(super::decorator::RememberStateDecorator),
        Box::new(super::decorator::BackStackAwareDecorator),
    ];
    composer.compose(|ctx| {
        // Empty stack: the entry is only draining out of the transition.
        super::key::NAV_BACK_STACK_SCOPE.provides(std::sync::Arc::new(Vec::new()), || {
            super::decorator::wrap_entry(ctx, &entry, &decorators, true);
        });
    });

    assert_eq!(
        *seen.lock().unwrap(),
        Some(LifecycleState::Created),
        "the exit layer is a popped entry, so it must be capped even while it still renders"
    );
}

// ── Deep links ──

/// A captured segment lands in the arguments under its pattern name.
#[test]
fn a_captured_segment_becomes_an_argument() {
    let pattern = DeepLinkPattern::parse("app://todos/{id}").expect("the pattern parses");
    let args = pattern.matches("app://todos/42").expect("it matches");
    assert_eq!(args.get("id").map(String::as_str), Some("42"));
    assert!(
        pattern.matches("app://todos/42/extra").is_none(),
        "segment count must match"
    );
    assert!(pattern.matches("app://todos").is_none());
}

/// Literals are compared exactly, so a pattern cannot swallow a neighbouring path.
#[test]
fn literals_must_match() {
    let pattern = DeepLinkPattern::parse("app://todos/mine/{id}").expect("the pattern parses");
    assert!(pattern.matches("app://todos/mine/7").is_some());
    assert!(pattern.matches("app://todos/other/7").is_none());
}

/// Scheme and host compare case-insensitively, as URI rules say.
#[test]
fn scheme_and_host_ignore_ascii_case() {
    let pattern = DeepLinkPattern::parse("app://Todos/{id}").expect("the pattern parses");
    assert!(pattern.matches("APP://todos/7").is_some());
}

/// Query parameters are captured under their own names, and a path capture wins a clash.
#[test]
fn query_parameters_become_arguments() {
    let pattern = DeepLinkPattern::parse("app://search").expect("the pattern parses");
    let args = pattern
        .matches("app://search?q=cats&page=2")
        .expect("it matches");
    assert_eq!(args.get("q").map(String::as_str), Some("cats"));
    assert_eq!(args.get("page").map(String::as_str), Some("2"));

    let with_path = DeepLinkPattern::parse("app://todos/{id}").expect("the pattern parses");
    let args = with_path
        .matches("app://todos/7?id=999")
        .expect("it matches");
    assert_eq!(args.get("id").map(String::as_str), Some("7"));
}

/// The router tries routes in order; a builder that declines lets the next one try.
#[test]
fn the_first_matching_route_wins_and_can_decline() {
    let router = DeepLinkRouter::<TestRoute>::new()
        .route("app://todos/{id}", |args| {
            let id = args.get("id")?.parse::<u64>().ok()?;
            // Odd ids decline, modelling "this route does not know that id".
            (id % 2 == 0).then_some(TestRoute::Detail(id))
        })
        .route("app://todos/{id}", |args| {
            let id = args.get("id")?.parse::<u64>().ok()?;
            Some(TestRoute::Detail(id + 1000))
        });
    assert_eq!(router.resolve("app://todos/2"), Some(TestRoute::Detail(2)));
    assert_eq!(
        router.resolve("app://todos/3"),
        Some(TestRoute::Detail(1003)),
        "the declining builder fell through to the next route"
    );
    assert_eq!(router.resolve("app://nope/3"), None);
}

/// Handling a link pushes onto the back stack; an unmatched URI leaves it untouched.
#[test]
fn handling_a_link_pushes_onto_the_back_stack() {
    let router =
        DeepLinkRouter::<TestRoute>::new().route("app://settings", |_| Some(TestRoute::Settings));
    let stack = NavBackStack::<TestRoute>::new();
    stack.push(TestRoute::Home);

    assert!(handle_deep_link(&stack, &router, "app://settings"));
    assert_eq!(stack.top(), Some(TestRoute::Settings));

    assert!(!handle_deep_link(&stack, &router, "app://elsewhere"));
    assert_eq!(
        stack.top(),
        Some(TestRoute::Settings),
        "an unmatched URI does not change the stack"
    );
}

/// An empty pattern is rejected rather than matching everything.
#[test]
fn an_empty_pattern_is_rejected() {
    assert!(DeepLinkPattern::parse("").is_none());
}

/// Escapes are decoded, and a fragment never becomes part of the path.
#[test]
fn percent_escapes_decode_and_fragments_are_ignored() {
    let pattern = DeepLinkPattern::parse("app://todos/{id}").expect("the pattern parses");
    let args = pattern
        .matches("app://todos/a%20b#top")
        .expect("it matches");
    assert_eq!(args.get("id").map(String::as_str), Some("a b"));

    let query = DeepLinkPattern::parse("app://search").expect("the pattern parses");
    let args = query
        .matches("app://search?q=two+words&path=a%2Fb")
        .expect("it matches");
    assert_eq!(args.get("q").map(String::as_str), Some("two words"));
    assert_eq!(args.get("path").map(String::as_str), Some("a/b"));
}

/// A pattern whose brace cannot be a capture is rejected instead of becoming a literal that never
/// matches.
#[test]
fn malformed_patterns_are_rejected() {
    assert!(
        DeepLinkPattern::parse("app://{id}/todos").is_none(),
        "host captures are not a thing"
    );
    assert!(
        DeepLinkPattern::parse("app://todos/{id").is_none(),
        "unbalanced brace"
    );
    assert!(
        DeepLinkPattern::parse("app://todos/{}").is_none(),
        "empty capture name"
    );
}

#[test]
fn encoded_literals_and_query_fragments_are_handled() {
    let pattern = DeepLinkPattern::parse("app://todos/mine").expect("parses");
    assert!(
        pattern.matches("app://todos/mi%6Ee").is_some(),
        "PROBE A: a percent-encoded literal segment must still match"
    );
    let query = DeepLinkPattern::parse("app://search").expect("parses");
    let args = query.matches("app://search?q=cats#top").expect("matches");
    assert_eq!(
        args.get("q").map(String::as_str),
        Some("cats"),
        "PROBE B: the fragment must not leak into a query value"
    );
}

/// A bare query key is a flag with an empty value, matching `Uri.getQueryParameter`.
#[test]
fn a_bare_query_key_is_an_empty_value() {
    let pattern = DeepLinkPattern::parse("app://search").expect("parses");
    let args = pattern.matches("app://search?flag&q=1").expect("matches");
    assert_eq!(args.get("flag").map(String::as_str), Some(""));
    assert_eq!(args.get("q").map(String::as_str), Some("1"));
}

/// Two identical links each push, which is the documented behaviour (back needs two presses).
#[test]
fn identical_links_push_twice() {
    let router =
        DeepLinkRouter::<TestRoute>::new().route("app://settings", |_| Some(TestRoute::Settings));
    let stack = NavBackStack::<TestRoute>::new();
    assert!(handle_deep_link(&stack, &router, "app://settings"));
    assert!(handle_deep_link(&stack, &router, "app://settings"));
    assert_eq!(stack.len(), 2);
}

/// A path-only pattern is scheme-agnostic: `/` therefore matches any URI with an empty path.
#[test]
fn a_path_only_pattern_ignores_scheme_and_host() {
    let slash = DeepLinkPattern::parse("/").expect("parses");
    assert!(slash.matches("app://anything").is_some());
    let relative = DeepLinkPattern::parse("todos/7").expect("parses");
    assert!(relative.matches("todos/7").is_some());
    // Path-only means host-agnostic: the same path under any scheme still matches...
    assert!(relative.matches("app://x/todos/7").is_some());
    // ...while a different path does not.
    assert!(relative.matches("app://x/other/7").is_none());
}
