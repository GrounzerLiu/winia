use super::*;

/// The thumb's slide and size both run on M3's `FastSpatial` spring (0.9/1400), not on winia's
/// softer no-bouncy default.
#[test]
fn the_thumb_runs_on_m3s_fast_spatial_spring() {
    let spec = switch_thumb_spec();
    assert_eq!(spec, crate::animation::SpringSpec::spatial_fast());
    assert_eq!(spec.damping_ratio, 0.9);
    assert_eq!(spec.stiffness, 1400.0);
}

#[test]
fn color_state_resolution() {
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let colors = SwitchDefaults::switch_colors(&theme);
    // checked: OnPrimary thumb / Primary track / transparent border
    assert_eq!(colors.thumb_color(true, true), theme.on_primary);
    assert_eq!(colors.track_color(true, true), theme.primary);
    assert_eq!(colors.border_color(true, true).a, 0);
    assert_eq!(colors.icon_color(true, true), theme.on_primary_container);
    // unchecked: Outline thumb / SurfaceContainerHighest track / Outline border
    assert_eq!(colors.thumb_color(true, false), theme.outline);
    assert_eq!(
        colors.track_color(true, false),
        theme.surface_container_highest
    );
    assert_eq!(colors.border_color(true, false), theme.outline);
    assert_eq!(
        colors.icon_color(true, false),
        theme.surface_container_highest
    );
    // disabled takes precedence: token alpha compositeOver(surface)
    let over = |c: Color, a: f32| theme.surface.overlay(c, a);
    assert_eq!(
        colors.track_color(false, true),
        over(theme.on_surface, 0.12)
    );
    assert_eq!(colors.thumb_color(false, true), theme.surface);
    assert_eq!(colors.icon_color(false, true), over(theme.on_surface, 0.38));
    assert_eq!(
        colors.thumb_color(false, false),
        over(theme.on_surface, 0.38)
    );
    assert_eq!(
        colors.track_color(false, false),
        over(theme.surface_container_highest, 0.12)
    );
    assert_eq!(
        colors.border_color(false, false),
        over(theme.on_surface, 0.12)
    );
}

#[test]
fn callback_receives_inverted_checked() {
    use crate::modifier::ModifierElement;
    use std::sync::atomic::{AtomicBool, Ordering};
    for (checked, expect) in [(false, true), (true, false)] {
        let received = Arc::new(AtomicBool::new(false));
        let cb = received.clone();
        let mut composer = crate::runtime::composer::Composer::new();
        composer.compose(|ctx| {
            Switch::new(checked)
                .on_checked_change(move |v| cb.store(v, Ordering::Relaxed))
                .build(ctx, |_| {});
        });
        composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
        let mut clicked = false;
        for node in composer.arena_nodes() {
            for el in node.modifier.elements() {
                if let ModifierElement::Clickable { on_click, .. } = el {
                    on_click();
                    clicked = true;
                }
            }
        }
        assert!(clicked, "存在 Clickable");
        assert_eq!(
            received.load(Ordering::Relaxed),
            expect,
            "回调收到 !checked"
        );
    }
}

#[test]
fn disabled_switch_has_no_interaction_elements() {
    use crate::modifier::ModifierElement;
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        Switch::new(false)
            .enabled(false)
            .on_checked_change(|_| {})
            .build(ctx, |_| {});
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    for node in composer.arena_nodes() {
        for el in node.modifier.elements() {
            assert!(
                !matches!(el, ModifierElement::Ripple { .. })
                    && !matches!(el, ModifierElement::Focusable { .. })
                    && !matches!(el, ModifierElement::Clickable { .. }),
                "禁用 Switch 不应有交互元素: {el:?}"
            );
        }
    }
}

#[test]
fn ripple_on_handle_container_unbounded() {
    // ripple sits on the Handle container (28×28), unbounded; a different node from clickable (the track)
    use crate::modifier::ModifierElement;
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        Switch::new(false)
            .on_checked_change(|_| {})
            .build(ctx, |_| {});
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let mut clickable_idx = None;
    let mut ripple_idx = None;
    for (i, node) in composer.arena_nodes().iter().enumerate() {
        for el in node.modifier.elements() {
            if let ModifierElement::Ripple { bounded, .. } = el {
                assert!(!bounded, "Switch 波纹 unbounded");
                ripple_idx = Some(i);
            }
            if matches!(el, ModifierElement::Clickable { .. }) {
                clickable_idx = Some(i);
            }
        }
    }
    assert!(ripple_idx.is_some(), "Handle 容器应带波纹");
    assert!(clickable_idx.is_some(), "轨道应可点击");
    assert_ne!(
        ripple_idx, clickable_idx,
        "波纹应在 Handle 容器（与 clickable 不同节点）"
    );
    assert_eq!(SWITCH_THUMB_CONTAINER_SIZE, 28.0, "容器固定 28");
    assert_eq!(SWITCH_THUMB_UNCHECKED_SIZE, 16.0);
    assert_eq!(SWITCH_THUMB_CHECKED_SIZE, 24.0, "开启圆 24");
}

#[test]
fn drag_gesture_attached_when_interactable() {
    use crate::modifier::ModifierElement;
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        Switch::new(false)
            .on_checked_change(|_| {})
            .build(ctx, |_| {});
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let mut start = false;
    let mut mv = false;
    let mut end = false;
    let mut cancel = false;
    for node in composer.arena_nodes() {
        for el in node.modifier.elements() {
            match el {
                ModifierElement::DragOnStart { .. } => start = true,
                ModifierElement::DragOnMove { .. } => mv = true,
                ModifierElement::DragOnEnd { .. } => end = true,
                ModifierElement::DragOnCancel { .. } => cancel = true,
                _ => {}
            }
        }
    }
    assert!(start && mv && end && cancel, "可交互 Switch 应挂拖拽手势");
    assert_eq!(SWITCH_DRAG_MIN_OFFSET, 2.0);
    assert_eq!(SWITCH_DRAG_MAX_OFFSET, 22.0);
    assert_eq!(SWITCH_DRAG_THRESHOLD, 12.0);
}

#[test]
fn drag_keeps_circle_at_pressed_size() {
    // press while unchecked → circle 28; during drag the drag_active override applies → still 28
    use crate::modifier::ModifierElement;
    use std::sync::Arc;
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        Switch::new(false)
            .on_checked_change(|_| {})
            .build(ctx, |_| {});
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let circle_size = |c: &crate::runtime::composer::Composer| -> f32 {
        c.arena_nodes()
                .iter()
                .find_map(|n| {
                    let circle_bg = n.modifier.elements().iter().any(|el| {
                        matches!(el, ModifierElement::Background { shape, .. } if matches!(shape.eval(), Shape::Circle))
                    });
                    circle_bg.then_some(n.measured_size.width)
                })
                .unwrap_or(-1.0)
    };
    assert_eq!(circle_size(&composer), 16.0, "初始关闭圆 16");
    let mut start: Option<Arc<dyn Fn((f32, f32)) + Send + Sync>> = None;
    let mut mv: Option<Arc<dyn Fn((f32, f32), (f32, f32)) + Send + Sync>> = None;
    for node in composer.arena_nodes() {
        for el in node.modifier.elements() {
            match el {
                ModifierElement::DragOnStart { cb } => start = Some(cb.clone()),
                ModifierElement::DragOnMove { cb } => mv = Some(cb.clone()),
                _ => {}
            }
        }
    }
    let start = start.expect("drag start 回调");
    let mv = mv.expect("drag move 回调");
    start((30.0, 16.0));
    mv((45.0, 16.0), (15.0, 0.0));
    // simulate one frame: compose consumes pending (marks layout dirty) → layout re-measures
    composer.compose(|ctx| {
        Switch::new(false)
            .on_checked_change(|_| {})
            .build(ctx, |_| {});
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    assert_eq!(
        circle_size(&composer),
        28.0,
        "拖动期间中心圆应保持 28（drag_active 覆盖）"
    );
}

#[test]
fn rapid_toggle_text_matches_final_state() {
    // rapid consecutive updates (several sets before a compose): text content must equal the final state
    use crate::modifier::ModifierElement;
    let mut composer = crate::runtime::composer::Composer::new();
    let checked = crate::runtime::state::State::new(true);
    let scene = |ctx: &mut ComposeCtx| {
        let c2 = checked.clone();
        Switch::new(checked.get())
            .on_checked_change(move |v| c2.update(|s| *s = v))
            .build(ctx, |_| {});
        crate::components::Text::new(if checked.get() {
            "已开启"
        } else {
            "已关闭"
        })
        .build(ctx);
    };
    composer.compose(scene);
    // three rapid toggles (no compose in between): true → false → true → false
    checked.update(|s| *s = false);
    checked.update(|s| *s = true);
    checked.update(|s| *s = false);
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    // find TextContent: should only be “已关闭”
    let mut texts = Vec::new();
    for node in composer.arena_nodes() {
        for el in node.modifier.elements() {
            if let ModifierElement::TextContent { content, .. } = el {
                texts.push(content.clone());
            }
        }
    }
    assert!(!texts.is_empty());
    assert!(
        texts.iter().all(|t| t == "已关闭"),
        "快速切换后文字应为最终状态（已关闭），实际 {texts:?}"
    );
}

#[test]
fn skip_text_content_change_force_remeasure() {
    // regression: when the dependency is registered on the parent container, the Text slot is Clean/Skip but the content changed —
    // must force re-measure (otherwise stale cached_paragraph content → renders the old text,
    // i.e. the demo “当前 已开启/已关闭” out-of-sync issue)
    use crate::modifier::ModifierElement;
    let mut composer = crate::runtime::composer::Composer::new();
    // created via ctx.remember (with owner queue) — a set on the external State does not notify
    // the composer (notify pushed=false), so the real recompose path cannot be tested
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<bool>>);
    let scene = |ctx: &mut ComposeCtx| {
        let c = ctx.remember(|| true);
        holder.replace(Some(c.clone()));
        crate::layout::Column::new().build(ctx, |ctx| {
            crate::components::Text::new(if c.get() { "aaaaaaaaaa" } else { "bb" }).build(ctx);
        });
    };
    let text_width = |composer: &crate::runtime::composer::Composer| -> f32 {
        composer
            .arena_nodes()
            .iter()
            .find_map(|n| {
                let has_text = n
                    .modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }));
                has_text.then_some(n.measured_size.width)
            })
            .unwrap_or(-1.0)
    };
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let w1 = text_width(&composer);
    let c = holder.borrow().clone().expect("remember 状态");
    c.update(|s| *s = false);
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let w2 = text_width(&composer);
    assert!(w1 > 20.0, "长文本宽度应较大，实际 {w1}");
    assert!(
        (w2 - w1).abs() > 5.0,
        "内容从 10 个 a 变为 bb 后必须重测（w1={w1} w2={w2}）——Skip 折叠测量 bug"
    );
}

#[test]
fn rendered_text_pixels_change_with_state() {
    // replicate the demo in-process (“shared State + Switch/Text inside a Column”):
    // renders “已关闭” and “已开启” twice; the text area pixels must differ significantly.
    // if this test fails = cached_paragraph was not rebuilt (rendering still draws the old text).
    use crate::modifier::ModifierElement;
    use skia_safe::{Color, surfaces};
    use std::time::Duration;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = crate::runtime::composer::Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<bool>>);
    let build_scene = |ctx: &mut ComposeCtx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            let c = ctx.remember(|| false);
            holder.replace(Some(c.clone()));
            crate::layout::Column::new().build(ctx, |ctx| {
                let c2 = c.clone();
                Switch::new(c.get())
                    .on_checked_change(move |v| c2.update(|s| *s = v))
                    .build(ctx, |_| {});
                crate::components::Text::new(if c.get() { "已开启" } else { "已关闭" }).build(ctx);
            });
        });
    };
    let mut render_text_region =
        |composer: &mut crate::runtime::composer::Composer| -> (Vec<u8>, f32, f32, f32, f32) {
            composer.compose(build_scene);
            // simulate the real recompose_layout_render loop: animation registration produces pending state,
            // and the same frame composes once more (the second materialization may overwrite the dirty set by the first)
            composer.compose(build_scene);
            composer.layout(crate::layout::Constraints::new(0.0, 300.0, 0.0, 100.0));
            let mut surface = surfaces::raster_n32_premul((300, 100)).unwrap();
            let canvas = surface.canvas();
            canvas.clear(Color::WHITE);
            let root = composer.layout_root_idx().expect("root");
            let nodes = composer.arena_nodes();
            crate::render::render(nodes, root, canvas);
            let pm = surface.peek_pixels().expect("pixmap");
            let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
            let mut text_pos = None;
            let mut text_size = (0.0f32, 0.0f32);
            for node in nodes {
                if node
                    .modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
                {
                    text_pos = Some((node.position.x, node.position.y));
                    text_size = (node.measured_size.width, node.measured_size.height);
                    break;
                }
            }
            let (tx, ty) = text_pos.expect("text node");
            let mut region = Vec::new();
            let x0 = tx.max(0.0) as usize;
            let y0 = ty.max(0.0) as usize;
            let x1 = ((tx + text_size.0) as usize).min(300);
            let y1 = ((ty + text_size.1) as usize).min(100);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = px[y * 300 + x];
                    region.extend_from_slice(&[p[0], p[1], p[2]]);
                }
            }
            (region, tx, ty, text_size.0, text_size.1)
        };
    composer.compose(build_scene);
    composer.layout(crate::layout::Constraints::new(0.0, 300.0, 0.0, 100.0));
    let c = holder.borrow().clone().expect("state");
    let (region_false, tx, ty, tw, th) = render_text_region(&mut composer);
    let dark_false = region_false.iter().filter(|&&v| v < 200).count();
    c.update(|s| *s = true);
    let (region_true, tx2, ty2, tw2, th2) = render_text_region(&mut composer);
    let dark_true = region_true.iter().filter(|&&v| v < 200).count();
    // animation fully advanced (ensures no later state overwrites the text)
    for _ in 0..400 {
        if !crate::animation::update_animations() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let (region_settled, _, _, _, _) = render_text_region(&mut composer);
    let dark_true_settled = region_settled.iter().filter(|&&v| v < 200).count();
    let diff_count = region_false
        .iter()
        .zip(region_true.iter())
        .filter(|(a, b)| (**a as i32 - **b as i32).abs() > 30)
        .count();
    let diff_settled = region_false
        .iter()
        .zip(region_settled.iter())
        .filter(|(a, b)| (**a as i32 - **b as i32).abs() > 30)
        .count();
    let _ = (tx, ty, tw, th, tx2, ty2, tw2, th2);
    assert!(
        dark_false > 5 && dark_true > 5,
        "两种状态都应有文字暗像素（false={dark_false} true={dark_true}）"
    );
    assert!(
        diff_count > 20 || diff_settled > 20,
        "文字区域像素应随状态变化（false={dark_false} true={dark_true} settled={dark_true_settled} diff={diff_count}/{diff_settled}）"
    );
}

#[test]
fn rapid_toggle_settles_at_final_state() {
    // end-to-end (real frame loop): rapid clicks → each frame compose + animation step + layout
    // → after the animation settles, container position / circle size must equal the final state
    use crate::modifier::ModifierElement;
    use std::time::Duration;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut composer = crate::runtime::composer::Composer::new();
    let c = crate::runtime::state::State::new(true);
    let scene = |ctx: &mut ComposeCtx| {
        let c2 = c.clone();
        Switch::new(c.get())
            .on_checked_change(move |v| c2.update(|s| *s = v))
            .build(ctx, |_| {});
    };
    let frame = |composer: &mut crate::runtime::composer::Composer| {
        composer.compose(scene);
        composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
        for _ in 0..20 {
            crate::animation::update_animations();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    frame(&mut composer);
    // 3 rapid clicks (real on_click callback → c flips; animation advanced each frame)
    for i in 0..3 {
        let mut clicked = false;
        for node in composer.arena_nodes() {
            for el in node.modifier.elements() {
                if let ModifierElement::Clickable { on_click, .. } = el {
                    on_click();
                    clicked = true;
                }
            }
        }
        assert!(clicked, "点击回调存在");
        frame(&mut composer);
    }
    // advance the animation until it settles (at most 300 frames)
    for _ in 0..300 {
        if !crate::animation::update_animations() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    // final state false: container x=2, circle 16
    assert!(!c.get(), "3 次点击后状态应为 false");
    let mut container_x = f32::NAN;
    let mut circle_size = f32::NAN;
    for node in composer.arena_nodes() {
        let has_ripple = node
            .modifier
            .elements()
            .iter()
            .any(|el| matches!(el, ModifierElement::Ripple { .. }));
        if has_ripple {
            container_x = node.position.x;
        }
        let has_circle_bg = node
                .modifier
                .elements()
                .iter()
                .any(|el| matches!(el, ModifierElement::Background { shape, .. } if matches!(shape.eval(), Shape::Circle)));
        if has_circle_bg {
            circle_size = node.measured_size.width;
        }
    }
    assert!(
        (container_x - 2.0).abs() < 0.5,
        "动画静止后容器应在关闭位置 x=2，实际 {container_x}"
    );
    assert!(
        (circle_size - 16.0).abs() < 0.5,
        "动画静止后圆应为 16，实际 {circle_size}"
    );
}

#[test]
fn rapid_triple_click_text_and_visual_sync() {
    // rapid triple click (real notify + 1-2 frames per click + one middle click with jitter to trigger drag):
    // after the animation settles, text / container position / circle size must all equal the final state
    use crate::modifier::ModifierElement;
    use std::sync::Arc;
    use std::time::Duration;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut composer = crate::runtime::composer::Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<bool>>);
    let scene = |ctx: &mut ComposeCtx| {
        let c = ctx.remember(|| false);
        holder.replace(Some(c.clone()));
        crate::layout::Column::new().build(ctx, |ctx| {
            let c2 = c.clone();
            Switch::new(c.get())
                .on_checked_change(move |v| c2.update(|s| *s = v))
                .build(ctx, |_| {});
            crate::components::Text::new(if c.get() { "已开启" } else { "已关闭" }).build(ctx);
        });
    };
    let frame = |composer: &mut crate::runtime::composer::Composer, steps: usize| {
        composer.compose(scene);
        composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
        for _ in 0..steps {
            crate::animation::update_animations();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let click = |composer: &mut crate::runtime::composer::Composer| {
        // consistent with the runtime's up order: detect_click (on_click) first, then gesture_up (drag_end)
        let mut on_click: Option<Arc<dyn Fn() + Send + Sync>> = None;
        let mut drag_start: Option<Arc<dyn Fn((f32, f32)) + Send + Sync>> = None;
        let mut drag_move: Option<Arc<dyn Fn((f32, f32), (f32, f32)) + Send + Sync>> = None;
        let mut drag_end: Option<Arc<dyn Fn() + Send + Sync>> = None;
        for node in composer.arena_nodes() {
            for el in node.modifier.elements() {
                match el {
                    ModifierElement::Clickable { on_click: cb, .. } => on_click = Some(cb.clone()),
                    ModifierElement::DragOnStart { cb } => drag_start = Some(cb.clone()),
                    ModifierElement::DragOnMove { cb } => drag_move = Some(cb.clone()),
                    ModifierElement::DragOnEnd { cb } => drag_end = Some(cb.clone()),
                    _ => {}
                }
            }
        }
        let on_click = on_click.expect("click");
        let drag_start = drag_start.expect("drag start");
        let drag_move = drag_move.expect("drag move");
        let drag_end = drag_end.expect("drag end");
        // simulate press with 10px jitter then release (triggers drag but stays within CLICK_SLOP)
        drag_start((30.0, 16.0));
        drag_move((40.0, 16.0), (10.0, 0.0));
        on_click();
        drag_end();
    };
    frame(&mut composer, 2);
    // triple click, only 1 frame runs between clicks
    for _ in 0..3 {
        click(&mut composer);
        frame(&mut composer, 1);
    }
    // animation fully advanced
    for _ in 0..400 {
        if !crate::animation::update_animations() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let c = holder.borrow().clone().unwrap();
    let expect_checked = c.get();
    // text
    let mut text = String::new();
    // container/circle
    let mut container_x = f32::NAN;
    let mut circle_size = f32::NAN;
    for node in composer.arena_nodes() {
        for el in node.modifier.elements() {
            match el {
                ModifierElement::TextContent { content, .. } => text = content.clone(),
                ModifierElement::Ripple { .. } => container_x = node.position.x,
                ModifierElement::Background { shape, .. }
                    if matches!(shape.eval(), Shape::Circle) =>
                {
                    circle_size = node.measured_size.width;
                }
                _ => {}
            }
        }
    }
    let expect_text = if expect_checked {
        "已开启"
    } else {
        "已关闭"
    };
    let expect_x = if expect_checked { 22.0 } else { 2.0 };
    let expect_circle = if expect_checked { 24.0 } else { 16.0 };
    assert_eq!(text, expect_text, "文字应等于最终状态");
    assert!(
        (container_x - expect_x).abs() < 0.5,
        "容器应停在 {expect_x}，实际 {container_x}"
    );
    assert!(
        (circle_size - expect_circle).abs() < 0.5,
        "圆应为 {expect_circle}，实际 {circle_size}"
    );
}

#[test]
fn rapid_triple_click_rendered_pixels_match_state() {
    // render-level check: after rapid triple click + animation settle, the track color / circle color / text on the bitmap
    // must match the final state (covers visual residue from animation retarget conflicts)
    use crate::modifier::ModifierElement;
    use std::sync::Arc;
    use std::time::Duration;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = crate::runtime::composer::Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<bool>>);
    let src_holder =
        std::cell::RefCell::new(None::<crate::input::interaction::MutableInteractionSource>);
    let scene = |ctx: &mut ComposeCtx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            let c = ctx.remember(|| false);
            holder.replace(Some(c.clone()));
            crate::layout::Column::new().build(ctx, |ctx| {
                let c2 = c.clone();
                let src = ctx.remember(|| MutableInteractionSource::new()).get();
                src_holder.replace(Some(src.clone()));
                Switch::new(c.get())
                    .interaction_source(src)
                    .on_checked_change(move |v| c2.update(|s| *s = v))
                    .build(ctx, |_| {});
                crate::components::Text::new(if c.get() { "已开启" } else { "已关闭" }).build(ctx);
            });
        });
    };
    let frame = |composer: &mut crate::runtime::composer::Composer| {
        // same as the real frame loop: advance the animation first, then compose, then layout
        crate::animation::update_animations();
        composer.compose(scene);
        composer.layout(crate::layout::Constraints::new(0.0, 300.0, 0.0, 200.0));
    };
    let click = |composer: &mut crate::runtime::composer::Composer| {
        let src = src_holder.borrow().clone().unwrap();
        src.emit_press();
        let mut on_click: Option<Arc<dyn Fn() + Send + Sync>> = None;
        let mut drag_start: Option<Arc<dyn Fn((f32, f32)) + Send + Sync>> = None;
        let mut drag_move: Option<Arc<dyn Fn((f32, f32), (f32, f32)) + Send + Sync>> = None;
        let mut drag_end: Option<Arc<dyn Fn() + Send + Sync>> = None;
        for node in composer.arena_nodes() {
            for el in node.modifier.elements() {
                match el {
                    ModifierElement::Clickable { on_click: cb, .. } => on_click = Some(cb.clone()),
                    ModifierElement::DragOnStart { cb } => drag_start = Some(cb.clone()),
                    ModifierElement::DragOnMove { cb } => drag_move = Some(cb.clone()),
                    ModifierElement::DragOnEnd { cb } => drag_end = Some(cb.clone()),
                    _ => {}
                }
            }
        }
        drag_start.expect("drag start")((30.0, 16.0));
        drag_move.expect("drag move")((40.0, 16.0), (10.0, 0.0));
        on_click.expect("click")();
        drag_end.expect("drag end")();
        src.emit_release();
    };
    frame(&mut composer);
    for _ in 0..3 {
        click(&mut composer);
        frame(&mut composer);
        std::thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..400 {
        if !crate::animation::update_animations() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 300.0, 0.0, 200.0));
    let c = holder.borrow().clone().unwrap();
    let checked = c.get();
    // render
    use skia_safe::{Color, surfaces};
    let mut surface = surfaces::raster_n32_premul((300, 200)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(Color::WHITE);
    let root = composer.layout_root_idx().expect("root");
    let nodes = composer.arena_nodes();
    crate::render::render(nodes, root, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let at = |x: usize, y: usize| -> [u8; 4] { px[y * 300 + x] };
    // node absolute position (accumulated along the parent chain)
    let abs_pos = |target_id: u64| -> (f32, f32) {
        fn walk(
            nodes: &[crate::layout::node::LayoutNode],
            idx: usize,
            target: u64,
            ax: f32,
            ay: f32,
        ) -> Option<(f32, f32)> {
            let nx = ax + nodes[idx].position.x;
            let ny = ay + nodes[idx].position.y;
            if nodes[idx].id == target {
                return Some((nx, ny));
            }
            for &ch in &nodes[idx].children {
                if let Some(r) = walk(nodes, ch, target, nx, ny) {
                    return Some(r);
                }
            }
            None
        }
        walk(nodes, root, target_id, 0.0, 0.0).unwrap()
    };
    let mut circle_id = 0u64;
    let mut track_id = 0u64;
    let mut text_has = false;
    for node in nodes {
        for el in node.modifier.elements() {
            if matches!(el, ModifierElement::Background { shape, .. } if matches!(shape.eval(), Shape::Circle))
            {
                circle_id = node.id;
            }
            if matches!(el, ModifierElement::Border { color, .. } if color.is_dynamic()) {
                track_id = node.id;
            }
            if matches!(el, ModifierElement::TextContent { .. }) {
                text_has = true;
            }
        }
    }
    assert!(text_has, "存在文本节点");
    let (cx, cy) = abs_pos(circle_id);
    let circle = nodes.iter().find(|n| n.id == circle_id).unwrap();
    let (ccx, ccy) = (
        cx + circle.measured_size.width / 2.0,
        cy + circle.measured_size.height / 2.0,
    );
    let (tx, ty) = abs_pos(track_id);
    // track sample point: left side x=5 (avoids the circle in both states)
    let track_px = at((tx + 5.0) as usize, (ty + 16.0) as usize);
    let circle_px = at(ccx as usize, ccy as usize);
    let expect_track = if checked {
        theme.primary
    } else {
        theme.surface_container_highest
    };
    let expect_circle = if checked {
        theme.on_primary
    } else {
        theme.outline
    };
    let near = |a: &[u8; 4], c: &crate::graphics::Color| -> bool {
        // raster_n32_premul = BGRA byte order
        (a[2] as i32 - c.r as i32).abs() <= 6
            && (a[1] as i32 - c.g as i32).abs() <= 6
            && (a[0] as i32 - c.b as i32).abs() <= 6
    };
    assert!(
        near(&track_px, &expect_track),
        "轨道色应={:?} 实际={:?}（checked={checked}）",
        (expect_track.r, expect_track.g, expect_track.b),
        (&track_px[0], &track_px[1], &track_px[2]),
    );
    assert!(
        near(&circle_px, &expect_circle),
        "圆色应={:?} 实际={:?}（checked={checked}）",
        (expect_circle.r, expect_circle.g, expect_circle.b),
        (&circle_px[0], &circle_px[1], &circle_px[2]),
    );
    // text area (below the switch) should have non-background pixels
    let mut text_dark = 0;
    for y in 40..70usize {
        for x in 0..120usize {
            let p = at(x, y);
            if p[0] < 220 || p[1] < 220 || p[2] < 220 {
                text_dark += 1;
            }
        }
    }
    assert!(text_dark > 10, "文字应渲染（暗像素 {text_dark}）");
}

#[test]
fn full_demo_rapid_triple_click_all_sync() {
    // replicate switch_demo: 4 interactive switches sharing state (default / icon / custom colors / hoist)
    // + state text; after rapid triple-clicking each switch, render and verify all switches and text match
    use crate::modifier::ModifierElement;
    use std::sync::Arc;
    use std::time::Duration;
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = crate::runtime::composer::Composer::new();
    let holder = std::cell::RefCell::new(None::<crate::runtime::state::State<bool>>);
    let src_holder =
        std::cell::RefCell::new(None::<crate::input::interaction::MutableInteractionSource>);
    let mut custom_colors = SwitchColors::from_theme(&theme);
    custom_colors.checked_track = crate::graphics::Color::from_argb(255, 46, 125, 50);
    custom_colors.checked_thumb = crate::graphics::Color::WHITE;
    custom_colors.unchecked_track = crate::graphics::Color::from_argb(255, 224, 224, 224);
    custom_colors.unchecked_thumb = crate::graphics::Color::from_argb(255, 100, 100, 100);
    custom_colors.unchecked_border = custom_colors.unchecked_thumb;
    let scene_custom = custom_colors.clone();
    let scene = crate::compose!(|ctx: &mut ComposeCtx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            let c = ctx.remember(|| false);
            holder.replace(Some(c.clone()));
            crate::layout::Column::new().build(ctx, |ctx| {
                // 1) default switch (click to toggle)
                let c1 = c.clone();
                Switch::new(c.get())
                    .on_checked_change(move |v| c1.update(|s| *s = v))
                    .build(ctx, |_| {});
                crate::components::Text::new(if c.get() { "已开启" } else { "已关闭" }).build(ctx);
                // 2) with icon
                let c2 = c.clone();
                Switch::new(c.get())
                    .on_checked_change(move |v| c2.update(|s| *s = v))
                    .build(ctx, |ctx| {
                        crate::components::icon::Icon::svg_path("M12 2L22 12 12 22 2 12Z")
                            .size(SWITCH_ICON_SIZE)
                            .build(ctx);
                    });
                // 3) custom colors
                let c3 = c.clone();
                Switch::new(c.get())
                    .colors(scene_custom.clone())
                    .on_checked_change(move |v| c3.update(|s| *s = v))
                    .build(ctx, |_| {});
                // 4) hoist
                let src = ctx.remember(|| MutableInteractionSource::new()).get();
                src_holder.replace(Some(src.clone()));
                let c4 = c.clone();
                Switch::new(c.get())
                    .interaction_source(src)
                    .on_checked_change(move |v| c4.update(|s| *s = v))
                    .build(ctx, |_| {});
                crate::components::Text::new(if c.get() { "已开启" } else { "已关闭" }).build(ctx);
            });
        });
    });
    let frame = |composer: &mut crate::runtime::composer::Composer| {
        crate::animation::update_animations();
        composer.compose(scene);
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 300.0));
    };
    let click = |composer: &mut crate::runtime::composer::Composer, switch_no: usize| {
        let src = src_holder.borrow().clone().unwrap();
        src.emit_press();
        let mut on_click: Option<Arc<dyn Fn() + Send + Sync>> = None;
        let mut drag_start: Option<Arc<dyn Fn((f32, f32)) + Send + Sync>> = None;
        let mut drag_move: Option<Arc<dyn Fn((f32, f32), (f32, f32)) + Send + Sync>> = None;
        let mut drag_end: Option<Arc<dyn Fn() + Send + Sync>> = None;
        let mut seen = 0;
        for node in composer.arena_nodes() {
            for el in node.modifier.elements() {
                if matches!(el, ModifierElement::Clickable { .. }) {
                    seen += 1;
                    if seen != switch_no {
                        continue;
                    }
                }
                match el {
                    ModifierElement::Clickable { on_click: cb, .. } if seen == switch_no => {
                        on_click = Some(cb.clone());
                    }
                    ModifierElement::DragOnStart { cb } => drag_start = Some(cb.clone()),
                    ModifierElement::DragOnMove { cb } => drag_move = Some(cb.clone()),
                    ModifierElement::DragOnEnd { cb } => drag_end = Some(cb.clone()),
                    _ => {}
                }
            }
        }
        drag_start.expect("drag start")((30.0, 16.0));
        drag_move.expect("drag move")((40.0, 16.0), (10.0, 0.0));
        on_click.expect("click")();
        drag_end.expect("drag end")();
        src.emit_release();
    };
    frame(&mut composer);
    // triple-click every interactive switch (1..=4)
    for sw in 1..=4 {
        for _ in 0..3 {
            click(&mut composer, sw);
            frame(&mut composer);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    for _ in 0..500 {
        if !crate::animation::update_animations() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    composer.compose(scene);
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 300.0));
    let c = holder.borrow().clone().unwrap();
    let checked = c.get();
    // render and verify: the 4 interactive switches (each with its own track/circle nodes) have consistent colors
    use skia_safe::{Color, surfaces};
    let mut surface = surfaces::raster_n32_premul((400, 300)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(Color::WHITE);
    let root = composer.layout_root_idx().expect("root");
    let nodes = composer.arena_nodes();
    crate::render::render(nodes, root, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let at = |x: usize, y: usize| -> [u8; 4] { px[y * 400 + x] };
    let abs_pos = |target_id: u64| -> (f32, f32) {
        fn walk(
            nodes: &[crate::layout::node::LayoutNode],
            idx: usize,
            target: u64,
            ax: f32,
            ay: f32,
        ) -> Option<(f32, f32)> {
            let nx = ax + nodes[idx].position.x;
            let ny = ay + nodes[idx].position.y;
            if nodes[idx].id == target {
                return Some((nx, ny));
            }
            for &ch in &nodes[idx].children {
                if let Some(r) = walk(nodes, ch, target, nx, ny) {
                    return Some(r);
                }
            }
            None
        }
        walk(nodes, root, target_id, 0.0, 0.0).unwrap()
    };
    let mut circles = Vec::new();
    let mut tracks = Vec::new();
    for node in nodes {
        let mut has_circle_bg = false;
        let mut has_border = false;
        for el in node.modifier.elements() {
            if matches!(el, ModifierElement::Background { shape, .. } if matches!(shape.eval(), Shape::Circle))
            {
                has_circle_bg = true;
            }
            if matches!(el, ModifierElement::Border { color, .. } if color.is_dynamic()) {
                has_border = true;
            }
        }
        if has_circle_bg {
            circles.push(node.id);
        }
        if has_border {
            tracks.push(node.id);
        }
    }
    assert_eq!(circles.len(), 4, "应校验 4 个交互开关的圆");
    assert_eq!(tracks.len(), 4, "应校验 4 个交互开关的轨道");
    for (idx, (circle_id, track_id)) in circles.iter().zip(tracks.iter()).enumerate() {
        let circle_node = nodes.iter().find(|n| n.id == *circle_id).unwrap();
        {
            let (nx, ny) = abs_pos(*circle_id);
            // the circle center may be covered by the thumbContent icon (when unchecked the icon tint is close to the track color),
            // sample point moved 30% outward along the diagonal from the center: still inside the circle but avoids the 16dp icon diamond.
            let cx = (nx + circle_node.measured_size.width * 0.8) as usize;
            let cy = (ny + circle_node.measured_size.height * 0.8) as usize;
            let p = at(cx, cy);
            let expect = if idx == 2 {
                if checked {
                    custom_colors.checked_thumb
                } else {
                    custom_colors.unchecked_thumb
                }
            } else if checked {
                theme.on_primary
            } else {
                theme.outline
            };
            let near = (p[2] as i32 - expect.r as i32).abs() <= 8
                && (p[1] as i32 - expect.g as i32).abs() <= 8
                && (p[0] as i32 - expect.b as i32).abs() <= 8;
            assert!(
                near,
                "圆 {}（第 {} 个）颜色应={:?} 实际=({},{},{})（checked={checked}）",
                circle_id,
                idx + 1,
                (expect.r, expect.g, expect.b),
                p[2],
                p[1],
                p[0]
            );
        }
        {
            // sample at track left side x=5
            let (nx, ny) = abs_pos(*track_id);
            let p = at((nx + 5.0) as usize, (ny + 16.0) as usize);
            let expect = if idx == 2 {
                if checked {
                    custom_colors.checked_track
                } else {
                    custom_colors.unchecked_track
                }
            } else if checked {
                theme.primary
            } else {
                theme.surface_container_highest
            };
            let near = (p[2] as i32 - expect.r as i32).abs() <= 8
                && (p[1] as i32 - expect.g as i32).abs() <= 8
                && (p[0] as i32 - expect.b as i32).abs() <= 8;
            assert!(
                near,
                "轨道 {}（第 {} 个）颜色应={:?} 实际=({},{},{})（checked={checked}）",
                track_id,
                idx + 1,
                (expect.r, expect.g, expect.b),
                p[2],
                p[1],
                p[0]
            );
        }
    }
}

#[test]
fn thumb_content_icon_tint_resolves() {
    // integration: Icon inside thumbContent (tint Auto) resolves to icon_color
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            Switch::new(true)
                .on_checked_change(|_| {})
                .build(ctx, |ctx| {
                    crate::components::icon::Icon::svg_path("M12 2L22 12 12 22 2 12Z")
                        .size(SWITCH_ICON_SIZE)
                        .build(ctx);
                });
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 200.0));
    let mut tint = None;
    for node in composer.arena_nodes() {
        for el in node.modifier.elements() {
            if let crate::modifier::ModifierElement::DrawIcon { spec } = el {
                tint = spec.tint.as_ref().map(|t| t.eval());
            }
        }
    }
    assert_eq!(tint, Some(theme.on_primary_container), "checked 图标色下传");
}
