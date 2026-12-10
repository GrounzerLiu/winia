use super::*;
use crate::modifier::ModifierElement;
use crate::runtime::composer::Composer;
use crate::text::FontWeight;
use crate::text::field::text_field_show_cursor;

/// M3's `FastEffects` spring and nothing else; a silent return to the old 100 ms tween fails here.
#[test]
fn the_focus_colour_spec_is_m3s_fast_effects_spring() {
    let spec = text_field_colour_spec();
    assert_eq!(spec, crate::animation::SpringSpec::effects_fast());
    assert_eq!(spec.damping_ratio, 1.0);
    assert_eq!(spec.stiffness, 3800.0);
}

fn find_text_content(modifier: &Modifier) -> Option<String> {
    modifier.elements().iter().find_map(|el| {
        if let ModifierElement::TextContent { content, .. } = el {
            Some(content.clone())
        } else {
            None
        }
    })
}

fn text_content_style(modifier: &Modifier) -> Option<(f32, FontWeight, f32, Option<f32>)> {
    modifier.elements().iter().find_map(|el| {
        if let ModifierElement::TextContent {
            font_size,
            font_weight,
            letter_spacing,
            line_height,
            ..
        } = el
        {
            Some((*font_size, *font_weight, *letter_spacing, *line_height))
        } else {
            None
        }
    })
}
fn has_focusable(modifier: &Modifier) -> bool {
    modifier
        .elements()
        .iter()
        .any(|el| matches!(el, ModifierElement::Focusable { .. }))
}

/// The animation registry is process-wide: a component that pushes animations during `build` has
/// to serialise those pushes with every other test that drives it
/// (docs/component-authoring.md section 10). Compose is where the push happens, so the guard is
/// held for the compose itself in every shared helper below.
///
/// The mutex is NOT reentrant: a test that already holds it (an animation-driving case) has to
/// compose inline rather than call these helpers.
fn compose_guard() -> std::sync::MutexGuard<'static, ()> {
    crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Build a TextField and take the root node's modifier (text-field-v2 containerization: root = the container)
fn build_field(field: TextField) -> Modifier {
    let _serial = compose_guard();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        field.build(ctx);
    });
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    nodes[root].modifier.clone()
}

/// Walk the tree for the node modifier carrying the given role marker
fn find_slot_modifier(field: TextField, role: TextFieldSlotRole) -> Option<Modifier> {
    let _serial = compose_guard();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        field.build(ctx);
    });
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    fn walk(
        nodes: &[crate::layout::node::LayoutNode],
        idx: usize,
        role: TextFieldSlotRole,
    ) -> Option<Modifier> {
        let has = nodes[idx]
            .modifier
            .elements()
            .iter()
            .any(|el| matches!(el, ModifierElement::TextFieldSlot { role: r } if *r == role));
        if has {
            return Some(nodes[idx].modifier.clone());
        }
        for &c in &nodes[idx].children {
            if let Some(m) = walk(nodes, c, role) {
                return Some(m);
            }
        }
        None
    }
    walk(nodes, root, role)
}

/// The container node's modifier (the root of TextField's build — start_restartable_group is
/// the container itself, with no role marker; children carry the TextFieldSlot marker)
fn container_modifier(field: TextField) -> Option<Modifier> {
    let _serial = compose_guard();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        field.build(ctx);
    });
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    Some(nodes[root].modifier.clone())
}

#[test]
fn typography_tokens_reach_input_affix_and_supporting_text() {
    let custom = crate::theme::Typography {
        body_large: TextStyle::new()
            .font_size(18.0)
            .line_height(26.0)
            .letter_spacing(0.9)
            .font_weight(FontWeight::BOLD),
        body_small: TextStyle::new()
            .font_size(13.0)
            .line_height(19.0)
            .letter_spacing(0.6)
            .font_weight(FontWeight::MEDIUM),
        ..crate::theme::Typography::default()
    };
    let input =
        find_slot_modifier_with_typography(custom.clone(), TextFieldSlotRole::Input).unwrap();
    assert_eq!(
        text_content_style(&input).unwrap(),
        (18.0, FontWeight::BOLD, 0.9, Some(26.0))
    );

    let affix =
        find_slot_modifier_with_typography(custom.clone(), TextFieldSlotRole::Prefix).unwrap();
    assert_eq!(
        text_content_style(&affix).unwrap(),
        (18.0, FontWeight::BOLD, 0.9, Some(26.0))
    );

    let supporting = container_modifier_with_typography(custom, TextFieldSlotRole::Input).unwrap();
    let supporting = supporting
        .elements()
        .iter()
        .find_map(|element| {
            if let ModifierElement::TextFieldVisual { supporting, .. } = element {
                supporting.as_ref()
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(supporting.font_size, 13.0);
    assert_eq!(supporting.font_weight, FontWeight::MEDIUM);
    assert_eq!(supporting.letter_spacing, 0.6);
    assert_eq!(supporting.line_height, Some(19.0));
}

/// Composable supportingText: content is built as the Supporting slot, measured, and its
/// strip (4 dp + content height) is reserved below the container, aligned with the input
/// text start. When both forms are set the content wins and no string visual is carried.
#[test]
fn composable_supporting_text_reserves_its_strip_below_the_container() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();

    // (container height, supporting slot (x, y, height), input (x, y), string visual carried?)
    fn measure(
        content: bool,
        string: bool,
        bare: bool,
    ) -> (f32, Option<(f32, f32, f32)>, (f32, f32), bool) {
        let value = State::new(TextFieldValue::new("ab"));
        let mut composer = Composer::new();
        composer.compose(move |ctx| {
            let mut field = TextField::new(value.clone()).filled();
            if bare {
                field = field.no_container();
            }
            if string {
                field = field.supporting_text("string hint");
            }
            if content {
                field = field.supporting_text_content(|ctx| {
                    crate::components::Text::new("content hint").build(ctx);
                });
            }
            field.build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
        let nodes = composer.arena_nodes();
        let mut total_h = 0.0f32;
        let mut has_visual = false;
        let mut supporting = None;
        let mut input_pos = (0.0, 0.0);
        for n in nodes {
            total_h = total_h.max(n.position.y + n.measured_size.height);
            for el in n.modifier.elements() {
                match el {
                    ModifierElement::TextFieldVisual { supporting: s, .. } => {
                        has_visual = s.is_some();
                    }
                    ModifierElement::TextFieldSlot { role }
                        if *role == TextFieldSlotRole::Supporting =>
                    {
                        supporting = Some((n.position.x, n.position.y, n.measured_size.height));
                    }
                    ModifierElement::TextFieldSlot { role }
                        if *role == TextFieldSlotRole::Input =>
                    {
                        input_pos = (n.position.x, n.position.y);
                    }
                    _ => {}
                }
            }
        }
        (total_h, supporting, input_pos, has_visual)
    }

    let (h_plain, sup_plain, ..) = measure(false, false, false);
    let (h_content, sup_content, input_pos, has_visual) = measure(true, false, false);
    let (_, sup_both, _, has_visual_both) = measure(true, true, false);

    assert!(sup_plain.is_none(), "no slot without supporting content");
    let (sup_x, sup_y, sup_h) = sup_content.expect("the supporting slot");
    assert!(sup_h > 0.0, "the supporting content was measured");
    assert_eq!(
        sup_x, input_pos.0,
        "supporting aligns with the input text start"
    );
    // Below the container bottom: filled/no-label content height is 32 (56 - 16 - 8), so the
    // strip starts 32 + 8 (bottom pad) + 4 (gap) below the input's y. A placement missing the
    // pad term would sit at 36 instead of 44 (the demo caught that overlap, 2026-12-10).
    assert!(
        sup_y - input_pos.1 > 40.0,
        "supporting starts below the container bottom (dy {})",
        sup_y - input_pos.1
    );
    assert!(
        !has_visual && !has_visual_both,
        "composable content carries no string visual"
    );
    assert!(
        sup_both.is_some(),
        "composable content wins over the string form"
    );
    assert!(
        (h_content - h_plain - (4.0 + sup_h)).abs() < 2.0,
        "the strip adds 4 + content height ({} vs {})",
        h_content,
        h_plain
    );

    // Bare field: Compose's BasicTextField has no supportingText parameter, so the string
    // form neither draws nor reserves strip height; composable content still measures and
    // parks below the input (the decorationBox analogue).
    let (h_bare_plain, _, ..) = measure(false, false, true);
    let (h_bare_string, sup_bare_string, ..) = measure(false, true, true);
    let (h_bare_content, sup_bare_content, bare_input_pos, _) = measure(true, false, true);
    assert!(
        sup_bare_string.is_none(),
        "no supporting slot for the string form on a bare field"
    );
    assert!(
        (h_bare_string - h_bare_plain).abs() < 1.0,
        "bare string supporting reserves no strip ({} vs {})",
        h_bare_string,
        h_bare_plain
    );
    let (_, bare_sup_y, bare_sup_h) = sup_bare_content.expect("bare composable supporting slot");
    assert!(
        (h_bare_content - h_bare_plain - (4.0 + bare_sup_h)).abs() < 2.0,
        "bare composable supporting reserves its measured strip ({} vs {})",
        h_bare_content,
        h_bare_plain
    );
    assert!(
        bare_sup_y > bare_input_pos.1,
        "bare composable supporting sits below the input"
    );
}

fn container_modifier_with_typography(
    typography: crate::theme::Typography,
    _role: TextFieldSlotRole,
) -> Option<Modifier> {
    let value = State::new(TextFieldValue::new("value"));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        WiniaTheme::with_typography(typography, ctx, |ctx| {
            TextField::new(value.clone())
                .filled()
                .supporting_text("Supporting")
                .build(ctx);
        });
    });
    let root = composer.layout_root_idx().unwrap();
    Some(composer.arena_nodes()[root].modifier.clone())
}
fn find_slot_modifier_with_typography(
    typography: crate::theme::Typography,
    role: TextFieldSlotRole,
) -> Option<Modifier> {
    let value = State::new(TextFieldValue::new("value"));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        WiniaTheme::with_typography(typography, ctx, |ctx| {
            TextField::new(value.clone())
                .filled()
                .prefix(|ctx| crate::components::Text::new("$").build(ctx))
                .build(ctx);
        });
    });
    let root = composer.layout_root_idx().unwrap();
    fn walk(
        nodes: &[crate::layout::node::LayoutNode],
        idx: usize,
        role: TextFieldSlotRole,
    ) -> Option<Modifier> {
        if nodes[idx]
            .modifier
            .elements()
            .iter()
            .any(|el| matches!(el, ModifierElement::TextFieldSlot { role: r } if *r == role))
        {
            for &child in &nodes[idx].children {
                if nodes[child]
                    .modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
                {
                    return Some(nodes[child].modifier.clone());
                }
            }
            return Some(nodes[idx].modifier.clone());
        }
        for &child in &nodes[idx].children {
            if let Some(found) = walk(nodes, child, role) {
                return Some(found);
            }
        }
        None
    }
    walk(composer.arena_nodes(), root, role)
}

#[test]
fn disabled_field_has_no_focusable() {
    let value = State::new(TextFieldValue::new("hi"));
    let m = container_modifier(TextField::new(value.clone()).enabled(false)).unwrap();
    assert!(!has_focusable(&m), "禁用字段不应可聚焦");
    let input = find_slot_modifier(
        TextField::new(value.clone()).enabled(false),
        TextFieldSlotRole::Input,
    )
    .unwrap();
    assert!(find_text_content(&input).is_some(), "禁用字段仍显示内容");
}

#[test]
fn enabled_field_has_focusable() {
    // text-field-v2 containerization: focus/keyboard live on the container (clicking anywhere on it focuses)
    let value = State::new(TextFieldValue::new("hi"));
    let m = container_modifier(TextField::new(value.clone())).unwrap();
    assert!(has_focusable(&m), "启用字段容器应可聚焦");
    let input =
        find_slot_modifier(TextField::new(value.clone()), TextFieldSlotRole::Input).unwrap();
    assert!(!has_focusable(&input), "输入子节点不再可聚焦（焦点在容器）");
}

fn find_placeholder(modifier: &Modifier) -> Option<String> {
    // text-field-v2: the placeholder is a closure child node (marked TextFieldSlot::Placeholder
    // ) — the test only verifies the closure exists (its content is not inspectable)
    modifier.elements().iter().find_map(|el| {
        if let ModifierElement::TextFieldSlot { role } = el {
            if *role == crate::text::field::TextFieldSlotRole::Placeholder {
                return Some("placeholder".to_string());
            }
        }
        None
    })
}

#[test]
fn placeholder_shown_when_empty() {
    let value = State::new(TextFieldValue::new(""));
    let m = find_slot_modifier(
        TextField::new(value.clone()).filled().placeholder(|_ctx| {
            crate::components::Text::new("请输入").build(_ctx);
        }),
        TextFieldSlotRole::Placeholder,
    );
    assert!(m.is_some(), "空值构建 placeholder 子节点");
}

#[test]
fn placeholder_alpha_zero_when_content_present() {
    // text-field-v2: the placeholder is a closure child node (built when show_placeholder) —
    // it is not built when non-empty (no Placeholder slot marker)
    let value = State::new(TextFieldValue::new("已有内容"));
    let m = build_field(TextField::new(value.clone()).filled().placeholder(|_ctx| {
        crate::components::Text::new("请输入").build(_ctx);
    }));
    assert!(find_placeholder(&m).is_none(), "非空时 placeholder 不构建");
}

#[test]
fn placeholder_builds_without_visual() {
    // Placeholder builds regardless of container variant — bare no_container
    // fields (e.g. SearchBar input) need it. Previously gated on has_visual
    // (v2 containerization oversight, fixed with SearchBar).
    let value = State::new(TextFieldValue::new(""));
    let m = find_slot_modifier(
        TextField::new(value.clone())
            .no_container()
            .placeholder(|_ctx| {
                crate::components::Text::new("请输入").build(_ctx);
            }),
        TextFieldSlotRole::Placeholder,
    );
    assert!(m.is_some(), "no_container placeholder must build its slot");
}

/// Drive the container KbEvent handler with a synthetic Enter (no app loop).
/// Returns true if some handler consumed it.
fn fire_backspace(modifier: &Modifier) -> bool {
    use winit::keyboard::{Key, NamedKey};
    let ev = crate::input::KbEvent {
        key: Key::Named(NamedKey::Backspace),
        event_type: crate::input::KbEventType::KeyDown,
        is_alt_pressed: false,
        is_ctrl_pressed: false,
        is_shift_pressed: false,
        is_meta_pressed: false,
        repeat: false,
    };
    for el in modifier.elements() {
        if let ModifierElement::KbEvent {
            on_key: Some(h), ..
        } = el
            && h(&ev)
        {
            return true;
        }
    }
    false
}

fn fire_enter(modifier: &Modifier) -> bool {
    use winit::keyboard::{Key, NamedKey};
    let ev = crate::input::KbEvent {
        key: Key::Named(NamedKey::Enter),
        event_type: crate::input::KbEventType::KeyDown,
        is_alt_pressed: false,
        is_ctrl_pressed: false,
        is_shift_pressed: false,
        is_meta_pressed: false,
        repeat: false,
    };
    for el in modifier.elements() {
        if let ModifierElement::KbEvent {
            on_key: Some(h), ..
        } = el
        {
            if h(&ev) {
                return true;
            }
        }
    }
    false
}

/// A controlled parent can hand back a selection past the end or in the middle of a multi-byte
/// character. Every edit path used to call `String::replace_range` with it and panic; they now
/// clamp and align, so the edit degrades instead of crashing.
#[test]
fn an_out_of_range_selection_does_not_panic() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    // "é" is two bytes: 3 is inside it and 99 is past the end.
    let value = State::new(TextFieldValue {
        text: "aé".to_owned(),
        selection: 3..99,
        composing_range: None,
    });
    let field = TextField::new(value.clone()).single_line(true);
    let m = build_field(field);
    assert!(fire_backspace(&m), "Backspace is consumed");
    assert_eq!(
        value.get().text,
        "a",
        "the clamp deleted what it could reach"
    );

    // A composition range the parent invalidated is clamped before it is removed.
    let mut val = TextFieldValue {
        text: "aé".to_owned(),
        selection: 0..0,
        composing_range: Some(1..200),
    };
    crate::components::text_field::end_composition(&mut val);
    assert_eq!(
        val.text, "a",
        "a stale composing range is clamped, not fatal"
    );

    // And an insert target inside a character lands on its boundary.
    let mut val = TextFieldValue {
        text: "aé".to_owned(),
        selection: 2..2,
        composing_range: None,
    };
    crate::components::text_field::TextChange::Inserted {
        index: 3,
        text: "b".into(),
    }
    .apply_to(&mut val);
    assert_eq!(
        val.text, "abé",
        "insert at a mid-character index lands on the character's start"
    );
}

// ── IME actions (Compose KeyboardOptions.imeAction / KeyboardActions) ──

fn fire_enter_on(m: &Modifier) -> bool {
    fire_enter(m)
}

/// With a non-default action, Enter runs that action and leaves the text alone — even in a
/// multi-line field, where the same key otherwise inserts a newline.
#[test]
fn an_ime_action_runs_instead_of_inserting_a_newline() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("ab"));
    let fired = std::sync::Arc::new(std::sync::Mutex::new(0));
    let fired_in = fired.clone();
    let m = build_field(
        TextField::new(value.clone())
            .ime_action(ImeAction::Done)
            .keyboard_actions(KeyboardActions::new().on_done(move || {
                *fired_in.lock().unwrap() += 1;
            })),
    );
    assert!(fire_enter_on(&m), "the action key is consumed");
    assert_eq!(*fired.lock().unwrap(), 1, "on_done fired");
    assert_eq!(value.get().text, "ab", "and nothing was inserted");
}

/// Only the handler for the field's own action runs; the others stay untouched.
#[test]
fn only_the_matching_action_fires() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("ab"));
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));
    let done = log.clone();
    let send = log.clone();
    let m = build_field(
        TextField::new(value)
            .ime_action(ImeAction::Send)
            .keyboard_actions(
                KeyboardActions::new()
                    .on_done(move || done.lock().unwrap().push("done"))
                    .on_send(move || send.lock().unwrap().push("send")),
            ),
    );
    assert!(fire_enter_on(&m));
    assert_eq!(*log.lock().unwrap(), vec!["send"]);
}

/// `Default` keeps the editing behaviour: a multi-line field inserts a newline and fires nothing.
#[test]
fn a_default_action_still_inserts_a_newline() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("ab"));
    let fired = std::sync::Arc::new(std::sync::Mutex::new(0));
    let fired_in = fired.clone();
    let m =
        build_field(TextField::new(value.clone()).keyboard_actions(
            KeyboardActions::new().on_done(move || *fired_in.lock().unwrap() += 1),
        ));
    assert!(fire_enter_on(&m));
    assert_eq!(*fired.lock().unwrap(), 0, "Default never fires an action");
    assert_eq!(value.get().text, "ab\n", "and the newline is inserted");
}

// ── textStyle (Compose's TextField textStyle) ──

/// A `text_style` reaches the input leaf: its size, weight, colour and spacing replace the
/// typography token's, and everything it leaves unset keeps the token.
/// M3's `textStyle.color.takeOrElse { colors.textColor(enabled, isError, focused) }`: a colour
/// on the style wins in every state — over an explicit colours set, in the error state, and
/// when disabled. Verified against androidx-main `TextField.kt` (2026-12-10).
#[test]
fn a_text_style_colour_wins_in_error_and_disabled_states() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let red = crate::graphics::Color::from_argb(255, 200, 0, 0);

    fn leaf_colour(field: TextField) -> crate::graphics::Color {
        let value = State::new(TextFieldValue::new("ab"));
        let mut composer = Composer::new();
        composer.compose(move |ctx| {
            let _ = value;
            field.build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
        composer
            .arena_nodes()
            .iter()
            .find_map(|n| {
                n.modifier.elements().iter().find_map(|el| match el {
                    ModifierElement::TextContent { color, .. } => Some(*color),
                    _ => None,
                })
            })
            .expect("the input leaf")
    }

    let theme = crate::theme::ThemeColors::light_from_seed(0x6750A4);
    let mut colours = crate::components::TextFieldDefaults::filled_colors(&theme);
    colours.error_text = crate::graphics::Color::from_argb(255, 0, 128, 0);
    let styled = || crate::text::TextStyle::new().color(red);

    let error_field = TextField::new(State::new(TextFieldValue::new("ab")))
        .colors(colours.clone())
        .text_style(styled())
        .is_error(true);
    assert_eq!(
        leaf_colour(error_field),
        red,
        "the style colour wins over the error text colour"
    );

    let disabled_field = TextField::new(State::new(TextFieldValue::new("ab")))
        .text_style(styled())
        .enabled(false);
    assert_eq!(
        leaf_colour(disabled_field),
        red,
        "the style colour wins over the disabled text colour"
    );
}

#[test]
fn a_text_style_reaches_the_input_leaf() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("ab"));
    let red = crate::graphics::Color::from_argb(255, 200, 0, 0);
    let mut composer = Composer::new();
    {
        let v = value.clone();
        composer.compose(move |ctx| {
            TextField::new(v)
                .text_style(
                    crate::text::TextStyle::new()
                        .font_size(24.0)
                        .font_weight(crate::text::FontWeight::BOLD)
                        .color(red),
                )
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let nodes = composer.arena_nodes();
    let (size, weight, color) = nodes
        .iter()
        .find_map(|n| {
            n.modifier.elements().iter().find_map(|el| match el {
                ModifierElement::TextContent {
                    font_size,
                    font_weight,
                    color,
                    ..
                } => Some((*font_size, *font_weight, *color)),
                _ => None,
            })
        })
        .expect("the input leaf");
    assert_eq!(size, 24.0, "the style's size replaces the token's 16");
    assert_eq!(weight, crate::text::FontWeight::BOLD);
    assert_eq!(color, red, "the style's colour wins over the theme's");
}

/// A style that leaves the colour unset takes it from the colours set, and `font_size` beats
/// the style's size. (A style colour that IS set wins over the colours — see
/// `a_text_style_colour_wins_in_error_and_disabled_states`.)
#[test]
fn a_text_style_yields_to_explicit_colours_and_to_font_size() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("ab"));
    let theme = crate::theme::ThemeColors::light_from_seed(0x6750A4);
    let styled = crate::text::TextStyle::new().font_size(24.0);
    let mut composer = Composer::new();
    {
        let v = value.clone();
        let colors = crate::components::TextFieldDefaults::filled_colors(&theme);
        let expected = colors.text;
        composer.compose(move |ctx| {
            TextField::new(v)
                .text_style(styled.clone())
                .font_size(30.0)
                .colors(colors.clone())
                .build(ctx);
        });
        let nodes = composer.arena_nodes();
        let _ = nodes;
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let nodes = composer.arena_nodes();
    let (size, color) = nodes
        .iter()
        .find_map(|n| {
            n.modifier.elements().iter().find_map(|el| match el {
                ModifierElement::TextContent {
                    font_size, color, ..
                } => Some((*font_size, *color)),
                _ => None,
            })
        })
        .expect("the input leaf");
    assert_eq!(size, 30.0, "font_size is more specific than the style's size");
    assert_eq!(
        color,
        crate::components::TextFieldDefaults::filled_colors(&theme).text,
        "an explicit colours set keeps its text colour"
    );
}

#[test]
fn on_search_fires_on_single_line_enter() {
    // Search action: single-line Enter fires on_search with current value.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("query"));
    let fired = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let fired2 = fired.clone();
    let field = TextField::new(value)
        .single_line(true)
        .on_search(move |v| fired2.lock().unwrap().push(v.text.clone()));
    let m = build_field(field);
    assert!(fire_enter(&m), "Enter must be consumed in single-line mode");
    assert_eq!(*fired.lock().unwrap(), vec!["query".to_string()]);
}

/// A container group compares the parameters declared through `ctx.changed`. The key handler is
/// built from `on_search`, whose identity cannot be a parameter, so adding the callback to an
/// otherwise unchanged field kept the old swallow-only handler: the parent re-entered (its own
/// parameter changed) while the field's container slot was Clean and had nothing to differ on.
#[test]
fn adding_on_search_re_enters_the_group() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("query"));
    let fired = std::sync::Arc::new(std::sync::Mutex::new(0));
    let mut composer = Composer::new();
    {
        let v = value.clone();
        composer.compose(move |ctx| {
            // A wrapper whose OWN parameter changes, so it re-enters and re-runs the field's
            // build while the field's container group stays Clean.
            crate::layout::Column::new()
                .modifier(Modifier::new().width(200.0))
                .build(ctx, move |ctx| {
                    TextField::new(v.clone()).single_line(true).build(ctx);
                });
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 300.0));
    {
        let v = value.clone();
        let fired_in = fired.clone();
        composer.recompose(move |ctx| {
            crate::layout::Column::new()
                .modifier(Modifier::new().width(201.0))
                .build(ctx, move |ctx| {
                    TextField::new(v.clone())
                        .single_line(true)
                        .on_search(move |_| *fired_in.lock().unwrap() += 1)
                        .build(ctx);
                });
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 300.0));
    let nodes = composer.arena_nodes();
    let field = nodes
        .iter()
        .find(|n| {
            n.modifier
                .elements()
                .iter()
                .any(|el| matches!(el, ModifierElement::TextFieldVisual { .. }))
        })
        .expect("the field container");
    let m = field.modifier.clone();
    assert!(fire_enter(&m), "Enter is consumed");
    assert_eq!(
        *fired.lock().unwrap(),
        1,
        "the field re-entered and the new on_search fires"
    );
}

#[test]
fn on_search_absent_keeps_swallow() {
    // Without on_search, single-line Enter is still swallowed (status quo).
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue::new("query"));
    let field = TextField::new(value).single_line(true);
    let m = build_field(field);
    assert!(fire_enter(&m), "Enter still consumed without on_search");
}

/// A single-line field must not soft-wrap: with wrapping enabled, `max_lines = 1` drops every line
/// after the first, and a caret past the visible line has no position at all (it was not drawn).
/// With nowrap the whole text is one laid-out line, so every offset has a caret position.
#[test]
fn single_line_keeps_a_caret_position_for_long_text() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let text = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
    let value = State::new(TextFieldValue::new(text.clone()));
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        TextField::new(value.clone())
            .single_line(true)
            .modifier(Modifier::new().width(100.0))
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let input = composer
        .arena_nodes()
        .iter()
        .find(|n| {
            n.modifier
                .elements()
                .iter()
                .any(|el| matches!(el, ModifierElement::TextContent { .. }))
        })
        .expect("the input leaf");
    let paragraph = input.cached_paragraph.borrow();
    let paragraph = paragraph.as_ref().expect("the input paragraph");
    let layout = crate::text::TextLayout::new(paragraph);
    assert_eq!(
        layout.get_line_for_offset(text.len()),
        0,
        "single-line text must be one visual line"
    );
    assert!(
        layout.get_cursor_position(text.len()).is_some(),
        "the caret at the end must have a position, otherwise it is never drawn"
    );
}

#[test]
fn placeholder_hidden_when_has_content() {
    let value = State::new(TextFieldValue::new("已有内容"));
    let m = find_slot_modifier(
        TextField::new(value.clone()).filled().placeholder(|_ctx| {
            crate::components::Text::new("请输入").build(_ctx);
        }),
        TextFieldSlotRole::Placeholder,
    );
    assert!(m.is_none(), "非空时 placeholder 不构建");
    let mi = find_slot_modifier(
        TextField::new(value.clone()).filled(),
        TextFieldSlotRole::Input,
    )
    .unwrap();
    let content = find_text_content(&mi).unwrap_or_default();
    assert_eq!(content, "已有内容", "有值时输入节点显示真实内容");
}

#[test]
fn min_lines_height_grows_with_content() {
    // Regression: with content, the min_lines dynamic height must not return 0 (disappearing-node bug)
    let value = State::new(TextFieldValue::new(""));
    let mut composer = Composer::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    composer.compose(|ctx| {
        TextField::new(value.clone())
            .min_lines(3)
            .modifier(Modifier::new().width(300.0))
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let root = composer.layout_root_idx().unwrap();
    let h0 = composer.arena_nodes()[root].measured_size.height;
    // min_h 58.8 is reduced by padding(8) inside build → content area 42.8 (about 3 lines)
    assert!(h0 > 30.0, "空内容高度 = min_lines 占位（实际 {h0}）");

    // Type 2 lines (explicit newline) → height ≥ the min_lines placeholder (min_height always reserves space —
    // M3 minLines semantics: it reserves space even when content is short; not 0 — before the fix the field vanished after typing)
    value.set(TextFieldValue::new("a\nb"));
    composer.compose(|ctx| {
        TextField::new(value.clone())
            .min_lines(3)
            .modifier(Modifier::new().width(300.0))
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let h1 = composer.arena_nodes()[root].measured_size.height;
    assert!(h1 > 0.0, "输入后高度必须 > 0（修复前为 0——TextField 消失）");
    assert!(
        (h1 - h0).abs() < 0.5,
        "2 行内容高度 = 3 行占位（minLines 恒占位：{h1} ≈ {h0}）"
    );
}

#[test]
fn wrapped_text_grows_height() {
    // Wrapped height: long text (no explicit \n) wraps automatically → the height follows the paragraph's actual
    // line count (before the fix the height closure counted \n → the height stayed and the text was clipped)
    let value = State::new(TextFieldValue::new(""));
    let mut composer = Composer::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    composer.compose(|ctx| {
        TextField::new(value.clone())
            .filled()
            .modifier(Modifier::new().width(100.0))
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let root = composer.layout_root_idx().unwrap();
    let h0 = composer.arena_nodes()[root].measured_size.height;

    // Type 60 '1's (wraps into multiple lines at 100px width)
    value.set(TextFieldValue::new("1".repeat(60)));
    composer.compose(|ctx| {
        TextField::new(value.clone())
            .filled()
            .modifier(Modifier::new().width(100.0))
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let h1 = composer.arena_nodes()[root].measured_size.height;
    assert!(h1 > h0 + 15.0, "折行文本高度必须增长（{h1} > {h0} + 15）");
}

#[test]
fn content_padding_insets_the_content_area() {
    let value = State::new(TextFieldValue::new("abc"));
    let mut composer = Composer::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();

    let mut measure = |padding: Option<(f32, f32, f32, f32)>| -> (f32, f32) {
        composer.compose(|ctx| {
            let mut field = TextField::new(value.clone())
                .filled()
                .modifier(Modifier::new().width(300.0));
            if let Some(padding) = padding {
                field = field.content_padding(padding);
            }
            field.build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 800.0));
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let input = nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(
                        el,
                        ModifierElement::TextFieldSlot {
                            role: TextFieldSlotRole::Input
                        }
                    )
                })
            })
            .expect("the input slot is a direct child");
        (nodes[root].measured_size.height, nodes[input].position.x)
    };

    let (h0, x0) = measure(None);
    assert!(
        (h0 - 56.0).abs() < 0.5,
        "a filled field keeps the M3 56 minimum by default, got {h0}"
    );
    assert!(
        (x0 - 18.0).abs() < 0.5,
        "the default input starts after 16 + the 2dp affix gap, got {x0}"
    );

    let (h1, x1) = measure(Some((100.0, 40.0, 100.0, 40.0)));
    assert!(
        (x1 - 102.0).abs() < 0.5,
        "a custom start padding moves the input, got {x1}"
    );
    assert!(
        h1 >= 90.0,
        "40 + 40 vertical padding plus the line grows the field, got {h1}"
    );

    let (h2, x2) = measure(Some((0.0, 0.0, 0.0, 0.0)));
    assert!(x2 < 3.0, "zero padding leaves only the affix gap, got {x2}");
    assert!(
        (h2 - 56.0).abs() < 0.5,
        "zero padding still keeps the 56 minimum, got {h2}"
    );
}

#[test]
fn on_text_layout_reports_the_input_layout() {
    let value = State::new(TextFieldValue::new("1".repeat(60)));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let sink = seen.clone();
    let callback: std::sync::Arc<dyn Fn(&crate::text::TextLayoutResult) + Send + Sync> =
        std::sync::Arc::new(move |result| {
            *sink.lock().unwrap() = Some(*result);
        });
    let mut composer = Composer::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    composer.compose(move |ctx| {
        TextField::new(value)
            .modifier(Modifier::new().width(100.0))
            .on_text_layout_shared(callback)
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let result = seen
        .lock()
        .unwrap()
        .expect("onTextLayout must fire during measure");
    assert!(
        result.line_count > 1,
        "60 digits at a narrow content width wrap, got {} lines",
        result.line_count
    );
    assert!(result.size.height > 0.0, "the input box has a height");
    assert!(!result.did_exceed_max_lines);
}

#[test]
fn on_text_layout_with_layout_exposes_line_queries() {
    let value = State::new(TextFieldValue::new("1".repeat(60)));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let sink = seen.clone();
    let mut composer = Composer::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    composer.compose(move |ctx| {
        TextField::new(value)
            .modifier(Modifier::new().width(100.0))
            .on_text_layout_with_layout(move |result, layout| {
                *sink.lock().unwrap() = Some((
                    result.line_count,
                    layout.line_count(),
                    layout.get_line_range(0),
                    layout.get_cursor_rect(0).is_some(),
                ));
            })
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let captured = seen.lock().unwrap();
    let (snapshot_lines, layout_lines, first_range, has_cursor) = captured
        .as_ref()
        .expect("onTextLayout(with_layout) must fire during measure")
        .clone();
    assert_eq!(
        snapshot_lines, layout_lines,
        "the snapshot and the borrowed layout agree on the line count"
    );
    assert_eq!(
        first_range.map(|range| range.start),
        Some(0),
        "the first line starts at content offset 0"
    );
    assert!(has_cursor, "a cursor rect exists at offset 0");
}

#[test]
fn on_text_layout_reports_the_max_lines_cut() {
    let value = State::new(TextFieldValue::new("1".repeat(60)));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let sink = seen.clone();
    let callback: std::sync::Arc<dyn Fn(&crate::text::TextLayoutResult) + Send + Sync> =
        std::sync::Arc::new(move |result| {
            *sink.lock().unwrap() = Some(*result);
        });
    let mut composer = Composer::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    composer.compose(move |ctx| {
        TextField::new(value)
            .max_lines(1)
            .modifier(Modifier::new().width(100.0))
            .on_text_layout_shared(callback)
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let result = seen
        .lock()
        .unwrap()
        .expect("onTextLayout must fire during measure");
    assert_eq!(result.line_count, 1, "max_lines(1) keeps one line");
    assert!(
        result.did_exceed_max_lines,
        "the cut past max_lines is reported"
    );
}

#[test]
fn insert_replaces_selection() {
    // Typing with a selection: replaces the selection (legacy v1: Commit did Deleted then Inserted)
    // rather than keeping the selected text
    let mut val = TextFieldValue::new("hello world");
    val.selection = 6..11; // selects "world"
    TextChange::Inserted {
        index: 6,
        text: "rust".into(),
    }
    .apply_to(&mut val);
    assert_eq!(val.text, "hello rust", "选区被替换");
    assert_eq!(val.selection, 10..10, "光标在插入后");
    // A reversed selection (start > end) is replaced the same way
    let mut val2 = TextFieldValue::new("hello world");
    val2.selection = 11..6;
    TextChange::Inserted {
        index: 11,
        text: "!".into(),
    }
    .apply_to(&mut val2);
    assert_eq!(val2.text, "hello !", "反向选区替换");
    // No selection: normal insert
    let mut val3 = TextFieldValue::new("ab");
    val3.selection = 1..1;
    TextChange::Inserted {
        index: 1,
        text: "X".into(),
    }
    .apply_to(&mut val3);
    assert_eq!(val3.text, "aXb");
}

// §5.4: defensive clamp for the Deleted range — stale/out-of-bounds/mid-character ranges do not panic
#[test]
fn deleted_clamps_stale_and_half_char_ranges() {
    // Normal delete
    let mut val = TextFieldValue::new("hello");
    TextChange::Deleted { range: 1..3 }.apply_to(&mut val);
    assert_eq!(val.text, "hlo", "正常删除");
    assert_eq!(val.selection, 1..1, "光标在删除起点");
    // A stale range out of bounds (start > len): clamped to the end, no panic
    let mut val2 = TextFieldValue::new("abc");
    TextChange::Deleted { range: 5..9 }.apply_to(&mut val2);
    assert_eq!(val2.text, "abc", "越界 range 无操作（s==e==len）");
    assert_eq!(val2.selection, 3..3);
    // mid-character range (CJK "你好" = 6 bytes, the range lands inside a character): aligned, then whole characters are deleted
    let mut val3 = TextFieldValue::new("你好");
    TextChange::Deleted { range: 1..4 }.apply_to(&mut val3);
    assert_eq!(val3.text, "好", "1..4 对齐到 0..3 删 '你'");
    assert_eq!(val3.selection, 0..0);
    // end out of bounds: clamped to len
    let mut val4 = TextFieldValue::new("abcd");
    TextChange::Deleted { range: 2..99 }.apply_to(&mut val4);
    assert_eq!(val4.text, "ab", "end 越界 clamp 到 len");
    // Empty text: no-op
    let mut val5 = TextFieldValue::new("");
    TextChange::Deleted { range: 0..3 }.apply_to(&mut val5);
    assert_eq!(val5.text, "");
}

#[test]
fn caret_up_down_line_targets() {
    let text = "ab\ncd\nef";
    // First line → 0; middle of line 2 → 3, the previous line's start; middle of line 3 → 6, the previous line's start
    assert_eq!(caret_prev_line(text, 1), 0);
    assert_eq!(caret_prev_line(text, 4), 3);
    assert_eq!(caret_prev_line(text, 7), 6);
    // Exactly at a line start → unchanged (the previous line's start is itself)
    assert_eq!(caret_prev_line(text, 3), 3);
    // First line → the next line's start; last line → the end; no overflow past the end
    assert_eq!(caret_next_line(text, 1), 3);
    assert_eq!(caret_next_line(text, 4), 6);
    assert_eq!(caret_next_line(text, 6), 6, "末行 Down 保持原位");
    assert_eq!(
        caret_next_line(text, text.len() + 10),
        text.len(),
        "越界钳制到末尾"
    );
    // A pos off a character boundary does not panic (\n is searched by byte)
    let cjk = "a\n中b";
    assert_eq!(
        caret_prev_line(cjk, 3),
        2,
        "‘中’字内部 pos 回退到上一行行首"
    );
    assert_eq!(caret_next_line(cjk, 3), 3, "‘中’字内部 pos 无下一行则保持");
}

// ── Word boundaries (Ctrl+←/→, Ctrl+Backspace/Delete) ──

#[test]
fn word_boundaries_prev_next() {
    // Mid-word → word start; word start → the previous word's start; text start → 0
    assert_eq!(word_prev("hello world", 7), 6, "world 中间 → world 词首");
    assert_eq!(word_prev("hello world", 6), 0, "world 词首 → hello 词首");
    assert_eq!(word_prev("hello world", 0), 0, "文首保持");
    // The next word's start; at the end → len
    assert_eq!(word_next("hello world", 3), 6, "hello 中间 → world 词首");
    assert_eq!(word_next("hello world", 6), 11, "world 词首 → 文末");
    assert_eq!(word_next("hello world", 11), 11, "文末保持");
    // Mid-whitespace → the nearest word boundary
    assert_eq!(word_prev("hello world", 5), 0, "空白中间 → 前一词首");
    // Punctuation splits words (Compose wordChar semantics — punctuation is not a word char, it is a boundary)
    assert_eq!(word_next("a.b", 1), 2, "点后 'b' 是下一个词");
    assert_eq!(word_prev("a.b", 2), 0, "b 前 → a 词首");
    // A run of consecutive Chinese characters = one word segment (letterOrDigit semantics — same as Compose)
    assert_eq!(
        word_next("你好世界", 0),
        12,
        "4 汉字 × 3 字节 = 12（整体一词）"
    );
    assert_eq!(word_prev("你好世界", 8), 0);
    // pos lands inside a multibyte character — counted from that character (no panic)
    let cjk = "ab中cd";
    assert_eq!(word_next(cjk, 4), 7, "‘中’字内部 → 跳过中字后（cd 之后）");
    assert_eq!(word_prev(cjk, 4), 0, "‘中’字内部 → 前一词 'ab' 的词首 0");
    // Punctuation-only text
    assert_eq!(word_next("!!!", 0), 3, "纯标点 → 文末");
    assert_eq!(word_prev("!!!", 3), 0);
}

#[test]
fn line_start_end_targets() {
    // Line start: after the last \n before pos
    assert_eq!(line_start("ab\ncd", 3), 3);
    assert_eq!(line_start("ab\ncd", 4), 3, "第二行中部 → 行首 3");
    assert_eq!(line_start("ab\ncd", 0), 0);
    // Line end: excluding the newline (aligned with Compose LINE_END — the caret stops before the \n)
    assert_eq!(line_end("ab\ncd", 0), 2);
    assert_eq!(line_end("ab\ncd", 2), 2, "恰在行尾 → 保持");
    assert_eq!(line_end("ab\ncd", 3), 5, "第二行中部 → 文尾 5（末行无 \n）");
    assert_eq!(line_end("ab", 0), 2, "无换行 → 文尾");
    // A pos off a character boundary does not panic (\n is searched by byte)
    let cjk = "a\n中b";
    assert_eq!(line_end(cjk, 3), 6, "‘中’字内部 → 第二行行尾 6");
    assert_eq!(line_start(cjk, 4), 2, "‘中’字内部 → 第二行行首 2");
}

// ── Key commands added after the 2026-12 audit (Compose parity) ──

#[test]
fn ctrl_h_deletes_the_previous_character() {
    let value = State::new(TextFieldValue::new("abc"));
    let m = build_field(TextField::new(value.clone()));
    assert!(
        fire_key(
            &m,
            winit::keyboard::Key::Character("h".into()),
            true,
            false,
            false
        ),
        "Ctrl+H is consumed"
    );
    assert_eq!(value.get().text, "ab");
    assert_eq!(value.get().selection, 2..2);
}

#[test]
fn alt_delete_deletes_to_the_end_of_the_line() {
    let value = State::new(TextFieldValue {
        text: "abc\ndef".to_owned(),
        selection: 1..1,
        composing_range: None,
    });
    let m = build_field(TextField::new(value.clone()));
    assert!(
        fire_key(
            &m,
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::Delete),
            false,
            true,
            false,
        ),
        "Alt+Delete is consumed"
    );
    assert_eq!(
        value.get().text,
        "a\ndef",
        "only the caret's line is cleared"
    );
    assert_eq!(value.get().selection, 1..1);
}

#[test]
fn ctrl_arrows_move_between_paragraphs() {
    let value = State::new(TextFieldValue {
        text: "ab\ncd\nef".to_owned(),
        selection: 4..4,
        composing_range: None,
    });
    let m = build_field(TextField::new(value.clone()));
    let up = winit::keyboard::NamedKey::ArrowUp;
    let down = winit::keyboard::NamedKey::ArrowDown;
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(up),
        true,
        false,
        false
    ));
    assert_eq!(value.get().selection, 3..3, "the second paragraph's start");
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(up),
        true,
        false,
        false
    ));
    assert_eq!(
        value.get().selection,
        0..0,
        "already at a paragraph start: the previous one"
    );
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(down),
        true,
        false,
        false
    ));
    assert_eq!(value.get().selection, 2..2, "the first paragraph's end");
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(down),
        true,
        false,
        false
    ));
    assert_eq!(value.get().selection, 5..5, "the second paragraph's end");
}

#[test]
fn ctrl_shift_up_extends_the_selection_to_the_paragraph_edge() {
    let value = State::new(TextFieldValue {
        text: "ab\ncd".to_owned(),
        selection: 4..4,
        composing_range: None,
    });
    let m = build_field(TextField::new(value.clone()));
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowUp),
        true,
        false,
        true
    ));
    // Stored ordered (anchor..active): extending up from a caret at 4 moves the active
    // end to 3, so the range reads 4..3 (reversed) instead of being normalized to 3..4.
    assert_eq!(
        value.get().selection,
        4..3,
        "keeps the anchor, moves the active edge"
    );
}

/// `extend_toward` moves the ACTIVE end and keeps the anchor, in both stored orders.
#[test]
fn extend_toward_keeps_the_anchor_in_both_directions() {
    use crate::components::text_field::value::extend_toward;
    assert_eq!(extend_toward(&(2..8), 5), 2..5, "forward shrink keeps the anchor");
    assert_eq!(extend_toward(&(8..2), 5), 8..5, "backward shrink keeps the anchor");
    assert_eq!(extend_toward(&(8..2), 9), 8..9, "crossing the anchor flips forward");
    assert_eq!(extend_toward(&(4..4), 1), 4..1, "a caret starts an extension either way");
}

// ── InputTransformation (Compose `inputTransformation`) ──

#[test]
fn an_input_transformation_can_reject_an_edit() {
    let value = State::new(TextFieldValue::new(""));
    let m = build_field(TextField::new(value.clone()).input_transformation(max_length_reject(3)));
    for ch in ["a", "b", "c", "d"] {
        assert!(fire_key(
            &m,
            winit::keyboard::Key::Character(ch.into()),
            false,
            false,
            false
        ));
    }
    assert_eq!(value.get().text, "abc", "the fourth edit is rejected");
}

#[test]
fn an_input_transformation_rewrites_the_edit() {
    let value = State::new(TextFieldValue::new(""));
    let m = build_field(TextField::new(value.clone()).input_transformation(all_caps()));
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Character("a".into()),
        false,
        false,
        false
    ));
    assert_eq!(value.get().text, "A");
    assert_eq!(
        value.get().selection,
        1..1,
        "the caret follows the rewritten text"
    );
}

#[test]
fn an_input_transformation_trims_an_over_long_edit() {
    let value = State::new(TextFieldValue::new(""));
    let m = build_field(TextField::new(value.clone()).input_transformation(max_length_trim(3)));
    for ch in ["a", "b", "c", "d"] {
        assert!(fire_key(
            &m,
            winit::keyboard::Key::Character(ch.into()),
            false,
            false,
            false
        ));
    }
    assert_eq!(value.get().text, "abc", "the over-long edit is truncated");
}

#[test]
fn a_caret_move_skips_the_input_transformation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let value = State::new(TextFieldValue {
        text: "ab".to_owned(),
        selection: 2..2,
        composing_range: None,
    });
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let transform = InputTransformation::new(move |_buffer| {
        seen.fetch_add(1, Ordering::Relaxed);
    });
    let m = build_field(TextField::new(value.clone()).input_transformation(transform));
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowLeft),
        false,
        false,
        false
    ));
    assert_eq!(value.get().selection, 1..1, "the caret moved");
    assert_eq!(calls.load(Ordering::Relaxed), 0, "a move is not an edit");
}

// ── Deletion by code point / emoji sequence (Compose `findCodePointOrEmojiStartBefore`) ──

fn backspace_clears(text: &str, selection: std::ops::Range<usize>) -> TextFieldValue {
    let value = State::new(TextFieldValue {
        text: text.to_owned(),
        selection,
        composing_range: None,
    });
    let m = build_field(TextField::new(value.clone()));
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Backspace),
        false,
        false,
        false
    ));
    value.get()
}

#[test]
fn backspace_deletes_one_code_point_of_a_combining_sequence() {
    let text = "a\u{0301}";
    let result = backspace_clears(text, text.len()..text.len());
    assert_eq!(
        result.text, "a",
        "the combining mark is a code point of its own"
    );
    assert_eq!(result.selection, 1..1);
}

#[test]
fn backspace_deletes_a_zwj_emoji_sequence() {
    let text = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let result = backspace_clears(text, text.len()..text.len());
    assert_eq!(result.text, "", "the ZWJ chain is one sequence");
}

#[test]
fn backspace_deletes_a_skin_tone_emoji_sequence() {
    let text = "\u{1F44D}\u{1F3FD}";
    let result = backspace_clears(text, text.len()..text.len());
    assert_eq!(result.text, "", "the skin tone belongs to the emoji");
}

#[test]
fn backspace_deletes_a_regional_indicator_pair() {
    let text = "\u{1F1E8}\u{1F1F3}";
    let result = backspace_clears(text, text.len()..text.len());
    assert_eq!(result.text, "", "two regional indicators make one flag");
}

#[test]
fn backspace_deletes_a_keycap_sequence() {
    let text = "1\u{FE0F}\u{20E3}";
    let result = backspace_clears(text, text.len()..text.len());
    assert_eq!(result.text, "", "the keycap sequence is one emoji");
}

#[test]
fn ctrl_h_deletes_one_code_point_of_a_combining_sequence() {
    let text = "a\u{0301}";
    let value = State::new(TextFieldValue {
        text: text.to_owned(),
        selection: text.len()..text.len(),
        composing_range: None,
    });
    let m = build_field(TextField::new(value.clone()));
    assert!(fire_key(
        &m,
        winit::keyboard::Key::Character("h".into()),
        true,
        false,
        false
    ));
    assert_eq!(value.get().text, "a", "Ctrl+H shares the code point step");
}

// ── UndoManager（Ctrl+Z / Ctrl+Shift+Z）──

// Typing runs: Compose merges consecutive edits of one kind into the run's first snapshot
// (`TextUndoOperation::merge`). The clock is injected so the 5 s boundary is testable.

#[test]
fn undo_merges_a_typing_run() {
    use std::time::{Duration, Instant};
    let mut um = UndoManager::new();
    let t0 = Instant::now();
    um.push_typing_at("", &(0..0), None, UndoRunKind::Insert, t0);
    um.push_typing_at(
        "a",
        &(1..1),
        None,
        UndoRunKind::Insert,
        t0 + Duration::from_millis(100),
    );
    um.push_typing_at(
        "ab",
        &(2..2),
        None,
        UndoRunKind::Insert,
        t0 + Duration::from_millis(200),
    );
    assert_eq!(um.undo_stack.len(), 1, "one typing run is one entry");
    let (text, selection, _) = um.undo(("abc".into(), 3..3, None)).expect("undo");
    assert_eq!(
        (text.as_str(), selection),
        ("", 0..0),
        "undo restores the run's start"
    );
}

#[test]
fn undo_merges_a_backspace_run() {
    use std::time::{Duration, Instant};
    let mut um = UndoManager::new();
    let t0 = Instant::now();
    um.push_typing_at("abc", &(3..3), None, UndoRunKind::DeleteBackward, t0);
    um.push_typing_at(
        "ab",
        &(2..2),
        None,
        UndoRunKind::DeleteBackward,
        t0 + Duration::from_millis(100),
    );
    um.push_typing_at(
        "a",
        &(1..1),
        None,
        UndoRunKind::DeleteBackward,
        t0 + Duration::from_millis(200),
    );
    assert_eq!(um.undo_stack.len(), 1, "one deletion run is one entry");
    let (text, selection, _) = um.undo(("".into(), 0..0, None)).expect("undo");
    assert_eq!((text.as_str(), selection), ("abc", 3..3));
}

#[test]
fn undo_breaks_the_run_on_a_newline_or_a_kind_change() {
    use std::time::{Duration, Instant};
    let mut um = UndoManager::new();
    let t0 = Instant::now();
    um.push_typing_at("", &(0..0), None, UndoRunKind::Insert, t0);
    um.push_typing_at(
        "a",
        &(1..1),
        None,
        UndoRunKind::Insert,
        t0 + Duration::from_millis(100),
    );
    // Enter is a standalone snapshot: the caller does not mark it as a typing edit.
    um.push("a", &(1..1), None);
    // The next edit's diff against the previous snapshot is a newline: never merged.
    um.push_typing_at(
        "a\n",
        &(2..2),
        None,
        UndoRunKind::Insert,
        t0 + Duration::from_millis(300),
    );
    assert_eq!(um.undo_stack.len(), 3, "newline starts a new entry");
    // A different kind (backspace after typing) also starts a new entry. The push carries the
    // PRE-edit text, so the typed character must already be in it for the run to be observed.
    um.push_typing_at(
        "a\nb",
        &(3..3),
        None,
        UndoRunKind::DeleteBackward,
        t0 + Duration::from_millis(400),
    );
    assert_eq!(um.undo_stack.len(), 4, "a kind change starts a new entry");
}

#[test]
fn undo_breaks_the_run_after_the_five_second_window() {
    use std::time::{Duration, Instant};
    let mut um = UndoManager::new();
    let t0 = Instant::now();
    um.push_typing_at("", &(0..0), None, UndoRunKind::Insert, t0);
    um.push_typing_at(
        "a",
        &(1..1),
        None,
        UndoRunKind::Insert,
        t0 + Duration::from_secs(4),
    );
    assert_eq!(um.undo_stack.len(), 1, "within the window the run merges");
    um.push_typing_at(
        "ab",
        &(2..2),
        None,
        UndoRunKind::Insert,
        t0 + Duration::from_secs(10),
    );
    assert_eq!(
        um.undo_stack.len(),
        2,
        "six seconds after the last edit starts a new entry"
    );
}

#[test]
fn undo_redo_basic_flow() {
    let mut um = UndoManager::new();
    // push the current state before every edit (matching how kb_handler calls it)
    um.push("", &(0..0), None); // before typing 'h'
    um.push("h", &(1..1), None); // before typing 'e'
    um.push("he", &(2..2), None); // before typing 'x'
    // The current state "hex"
    let (t1, s1, c1) = um.undo(("hex".into(), 3..3, None)).expect("undo1");
    assert_eq!((t1.as_str(), s1.start, c1), ("he", 2, None));
    let (t2, s2, _) = um.undo((t1.clone(), s1.clone(), None)).expect("undo2");
    assert_eq!((t2.as_str(), s2.start), ("h", 1));
    // redo returns exactly to the pre-undo state (the current state goes onto the redo stack)
    let (t3, _, _) = um.redo((t2.clone(), s2.clone(), None)).expect("redo1");
    assert_eq!(t3, "he");
    let (t4, _, _) = um.redo((t3.clone(), s1, None)).expect("redo2");
    assert_eq!(t4, "hex", "redo 回到当前状态（含未入栈的最新编辑）");
    assert!(
        um.redo(("hex".into(), 3..3, None)).is_none(),
        "已回最新，无 redo"
    );
    // Nothing left to undo at the stack bottom
    let mut um2 = UndoManager::new();
    assert!(
        um2.undo(("x".into(), 1..1, None)).is_none(),
        "无快照时 undo 为 None"
    );
}

#[test]
fn undo_merges_same_text_selection() {
    // Aligned with Compose: identical text only updates the selection (cursor moves do not create entries)
    let mut um = UndoManager::new();
    um.push("abc", &(1..1), None);
    um.push("abc", &(2..2), None); // same text → merged
    um.push("abc", &(3..3), None);
    assert_eq!(um.undo_stack.len(), 1, "三次同文本快照合并为一条");
    assert_eq!(um.undo_stack[0].1, 3..3, "selection 取最新");
    // A text change creates a new entry; undo reverts the text and selection
    um.push("abc", &(3..3), None); // before typing 'd' (same text as base → merged)
    let (t, s, _) = um.undo(("abcd".into(), 4..4, None)).unwrap();
    assert_eq!((t.as_str(), s.clone()), ("abc", 3..3));
    // Snapshots exhausted (identical-text merging leaves one entry)
    assert!(um.undo((t, s, None)).is_none(), "合并后仅一条快照");
}

#[test]
fn undo_truncates_redo_branch_on_new_edit() {
    let mut um = UndoManager::new();
    um.push("a", &(1..1), None);
    um.push("ab", &(2..2), None);
    let _ = um.undo(("ab".into(), 2..2, None)); // back to "a"
    // A new edit (typing 'c' after undo → current "a") discards the redo branch
    um.push("ac", &(2..2), None);
    assert!(um.redo_stack.is_empty(), "undo 后编辑丢弃 redo 分支");
    assert_eq!(um.undo_stack.len(), 2);
}

// §5.2: undo snapshots carry composing_range — the composition range survives interleaved preedit/undo
#[test]
fn undo_restores_composing_range() {
    let mut um = UndoManager::new();
    // Before typing 'a' (no composition)
    um.push("", &(0..0), None);
    // pinyin composition state: text "你" (composing range 0..3)
    um.push("你", &(0..0), Some(0..3));
    // current state: "你好" (composing 0..3, caret at the composition end)
    let cur = ("你好".to_string(), 3..3, Some(0..3));
    let (t, s, c) = um.undo(cur).expect("undo");
    assert_eq!((t.as_str(), s), ("你", 0..0));
    assert_eq!(c, Some(0..3), "undo 恢复 composing_range");
    // Identical-text merge: a composing change also merges into the update (cursor moves / composition changes do not create entries)
    let mut um2 = UndoManager::new();
    um2.push("ab", &(1..1), Some(1..2));
    um2.push("ab", &(1..1), Some(1..1)); // same text → merged, composing takes the latest
    assert_eq!(um2.undo_stack.len(), 1, "同文本 composing 变化合并");
    assert_eq!(um2.undo_stack[0].2, Some(1..1), "composing 取最新");
    // redo restores composing (symmetric with undo — added in review)
    // scenario: text "a" (caret 1) → pinyin composition "a你" (composing 1..4)
    let mut um3 = UndoManager::new();
    um3.push("a", &(1..1), None); // snapshot from before first_preedit modified it (no composition)
    let cur = ("a你".to_string(), 2..2, Some(1..4));
    let (t, s, c) = um3.undo(cur).expect("undo");
    assert_eq!((t.as_str(), s.clone()), ("a", 1..1));
    assert_eq!(c, None, "undo 回到组合前（无 composing）");
    // current state back to "a" (no composition) — redo should restore "a你" and its composing
    let (t2, s2, c2) = um3.redo((t.clone(), s.clone(), None)).expect("redo");
    assert_eq!((t2.as_str(), s2), ("a你", 2..2));
    assert_eq!(c2, Some(1..4), "redo 恢复 composing_range");
}

/// Verify: reading a State inside a restartable group → after an update that group recomposes and reruns
/// (the dependency path of the label font-size animation — the closure's get() registers into the label's wrapping group)
#[test]
fn state_read_in_group_triggers_recompose() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let s = crate::runtime::state::State::new(0.0f32);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    composer.compose(|ctx| {
        ctx.start_restartable_group(0x1111, Modifier::new(), crate::layout::BoxLayout::new());
        let v = s.get();
        seen2.lock().unwrap().push(v);
        ctx.end_restartable_group();
    });
    assert_eq!(seen.lock().unwrap().clone(), vec![0.0]);
    s.set(1.0);
    composer.compose(|ctx| {
        let s2 = seen.clone();
        ctx.start_restartable_group(0x1111, Modifier::new(), crate::layout::BoxLayout::new());
        let v = s.get();
        s2.lock().unwrap().push(v);
        ctx.end_restartable_group();
    });
    let vals = seen.lock().unwrap().clone();
    assert!(
        vals.contains(&1.0),
        "State 更新后 group 应重组重跑（读到 1.0），实际 {:?}",
        vals
    );
}

/// Simulate the demo loop: focus → the label_progress animation drives → recomposition →
/// the label closure reruns (get registers the dependency) → the font size interpolates with progress.
/// Verifies the "font-size animation" chain end to end (regression for the demo screenshot where the size never changed).
#[test]
fn label_font_size_animates_with_progress() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = crate::runtime::state::State::new(TextFieldValue::new(""));
    let focus_src = crate::input::interaction::MutableInteractionSource::new();
    let progress_log: std::sync::Arc<std::sync::Mutex<Vec<f32>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    // First frame: unfocused (label expanded, progress target 0)
    for frame in 0..3 {
        let log = progress_log.clone();
        let field = TextField::new(value.clone())
            .filled()
            .interaction_source(focus_src.clone())
            .label(move |ctx| {
                // TextField provides the animated font size via LOCAL_TEXT_STYLE — inside the closure
                // the Text default size follows the animation (16sp ↔ 12sp)
                let fs = crate::components::text::LOCAL_TEXT_STYLE
                    .current()
                    .font_size;
                log.lock().unwrap().push(
                    fs.map(|f| f.to_logical_px(crate::runtime::density::current_density()))
                        .unwrap_or(0.0),
                );
                crate::components::Text::new("Name").build(ctx);
            });
        composer.compose(|ctx| {
            field.build(ctx);
        });
        crate::animation::update_animations();
    }
    // Focus: the label floats (progress target 1)
    focus_src.emit_focus();
    for frame in 0..20 {
        let log = progress_log.clone();
        let field = TextField::new(value.clone())
            .filled()
            .interaction_source(focus_src.clone())
            .label(move |ctx| {
                let fs = crate::components::text::LOCAL_TEXT_STYLE
                    .current()
                    .font_size;
                log.lock().unwrap().push(
                    fs.map(|f| f.to_logical_px(crate::runtime::density::current_density()))
                        .unwrap_or(0.0),
                );
                crate::components::Text::new("Name").build(ctx);
            });
        composer.compose(|ctx| {
            field.build(ctx);
        });
        std::thread::sleep(std::time::Duration::from_millis(8));
        crate::animation::update_animations();
    }
    let log = progress_log.lock().unwrap();
    let last = *log.last().unwrap();
    // Animation-driven recomposition: the closure reruns several times and the size drops clearly (under parallel-test timing 20 frames
    // may not fully converge to 12 — the test asserts "reruns with the animation", not an exact final value)
    assert!(
        log.len() > 5 && last < 14.0,
        "label 闭包应随 progress 动画多次重跑且字号下降（实际 len={} last={} log={:?}）",
        log.len(),
        last,
        &log[..log.len().min(8)]
    );
}

/// Reproduce the demo structure (Column nesting a TextField): a child slot's dirty flag must propagate upward
/// to the Column to trigger a rerun — the label closure reruns with the animation (regression for the demo screenshot where the size never changed)
#[test]
fn label_font_size_animates_nested_in_column() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = crate::runtime::state::State::new(TextFieldValue::new(""));
    let focus_src = crate::input::interaction::MutableInteractionSource::new();
    let progress_log: std::sync::Arc<std::sync::Mutex<Vec<f32>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mk_field = |log: std::sync::Arc<std::sync::Mutex<Vec<f32>>>| {
        TextField::new(value.clone())
            .filled()
            .interaction_source(focus_src.clone())
            .label(move |ctx| {
                let fs = crate::components::text::LOCAL_TEXT_STYLE
                    .current()
                    .font_size;
                log.lock().unwrap().push(
                    fs.map(|f| f.to_logical_px(crate::runtime::density::current_density()))
                        .unwrap_or(0.0),
                );
                crate::components::Text::new("Name").build(ctx);
            })
    };
    for _frame in 0..3 {
        let field = mk_field(progress_log.clone());
        composer.compose(|ctx| {
            crate::layout::Column::new().build(ctx, |ctx| {
                field.build(ctx);
            });
        });
        crate::animation::update_animations();
    }
    focus_src.emit_focus();
    for _frame in 0..20 {
        let field = mk_field(progress_log.clone());
        composer.compose(|ctx| {
            crate::layout::Column::new().build(ctx, |ctx| {
                field.build(ctx);
            });
        });
        std::thread::sleep(std::time::Duration::from_millis(8));
        crate::animation::update_animations();
    }
    let log = progress_log.lock().unwrap();
    let last = *log.last().unwrap();
    assert!(
        log.len() > 3 && last > 0.9,
        "嵌套 Column 下 label 闭包应随动画重跑收敛 1.0（实际 len={} last={} log={:?}）",
        log.len(),
        last,
        &log[..log.len().min(8)]
    );
}

/// Placeholder fade-in: after focus an alpha animation runs 0 → 1 — the closure reruns several times and alpha
/// converges (regression for the demo where the placeholder was invisible after click-to-focus)
#[test]
fn placeholder_alpha_animates_on_focus() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = crate::runtime::state::State::new(TextFieldValue::new(""));
    let focus_src = crate::input::interaction::MutableInteractionSource::new();
    let alpha_log: std::sync::Arc<std::sync::Mutex<Vec<f32>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mk_field = |log: std::sync::Arc<std::sync::Mutex<Vec<f32>>>| {
        TextField::new(value.clone())
            .filled()
            .interaction_source(focus_src.clone())
            .label(|ctx| {
                crate::components::Text::new("Name").build(ctx);
            })
            .placeholder(move |ctx| {
                // the placeholder's default style comes via LOCAL_TEXT_STYLE (16sp + fade-in alpha)
                let a = crate::components::text::LOCAL_TEXT_STYLE
                    .current()
                    .color
                    .map(|c| c.a as f32 / 255.0)
                    .unwrap_or(0.0);
                log.lock().unwrap().push(a);
                crate::components::Text::new("ph").build(ctx);
            })
    };
    // First frame: unfocused (placeholder not built)
    for _frame in 0..2 {
        let field = mk_field(alpha_log.clone());
        composer.compose(|ctx| {
            field.build(ctx);
        });
        crate::animation::update_animations();
    }
    focus_src.emit_focus();
    for _frame in 0..25 {
        let field = mk_field(alpha_log.clone());
        composer.compose(|ctx| {
            field.build(ctx);
        });
        std::thread::sleep(std::time::Duration::from_millis(8));
        crate::animation::update_animations();
    }
    let log = alpha_log.lock().unwrap();
    let last = *log.last().unwrap();
    assert!(
        log.len() > 3 && last > 0.8,
        "placeholder 闭包应随 alpha 动画重跑且收敛 >0.8（实际 len={} last={} log={:?}）",
        log.len(),
        last,
        &log[..log.len().min(8)]
    );
}

/// Rapid focus switching (animation unfinished): focus → blur mid-animation → focus again mid-animation —
/// the placeholder must end up visible (alpha converges to 1) — regression: after switching the placeholder
/// stayed invisible (remember key drift / alpha stuck at 0)
#[test]
fn placeholder_alpha_survives_rapid_focus_toggle() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = crate::runtime::state::State::new(TextFieldValue::new(""));
    let focus_src = crate::input::interaction::MutableInteractionSource::new();
    let alpha_log: std::sync::Arc<std::sync::Mutex<Vec<f32>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mk_field = |log: std::sync::Arc<std::sync::Mutex<Vec<f32>>>| {
        TextField::new(value.clone())
            .filled()
            .interaction_source(focus_src.clone())
            .label(|ctx| {
                crate::components::Text::new("Name").build(ctx);
            })
            .placeholder(move |ctx| {
                let a = crate::components::text::LOCAL_TEXT_STYLE
                    .current()
                    .color
                    .map(|c| c.a as f32 / 255.0)
                    .unwrap_or(0.0);
                log.lock().unwrap().push(a);
                crate::components::Text::new("ph").build(ctx);
            })
    };
    let mut frames = |n: usize| {
        for _ in 0..n {
            let field = mk_field(alpha_log.clone());
            composer.compose(|ctx| {
                field.build(ctx);
            });
            std::thread::sleep(std::time::Duration::from_millis(8));
            crate::animation::update_animations();
        }
    };
    frames(2); // unfocused
    focus_src.emit_focus();
    frames(4); // focused — the animation just started (unfinished)
    focus_src.emit_unfocus();
    frames(4); // blurred mid-animation
    focus_src.emit_focus();
    frames(30); // focused again mid-animation — wait for the animation to finish
    let log = alpha_log.lock().unwrap();
    let last = *log.last().unwrap();
    assert!(
        log.len() > 3 && last > 0.8,
        "快速切换后 placeholder alpha 应收敛 >0.8（实际 len={} last={} log={:?}）",
        log.len(),
        last,
        &log[..log.len().min(10)]
    );
}

/// Full UI flow regression: focus inside a scrolling container → blur mid-animation → focus again mid-animation —
/// the placeholder node's final measured_size is non-zero (visible when rendered) — regression for the demo's
/// "placeholder not shown after rapid switching" (tree [0,0])
#[test]
fn placeholder_visible_after_rapid_focus_toggle_in_scroll() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = crate::runtime::state::State::new(TextFieldValue::new(""));
    let focus_src = crate::input::interaction::MutableInteractionSource::new();
    let scroll = crate::modifier::ScrollState::new();
    let scroll2 = scroll.clone();
    let mk = || {
        TextField::new(value.clone())
            .filled()
            .interaction_source(focus_src.clone())
            .label(|ctx| {
                crate::components::Text::new("Name").build(ctx);
            })
            .placeholder(|ctx| {
                crate::components::Text::new("ph placeholder text").build(ctx);
            })
    };
    let mut frames = |n: usize| {
        for _ in 0..n {
            let field = mk();
            let sc = scroll2.clone();
            composer.compose(|ctx| {
                crate::layout::Column::new()
                    .modifier(
                        crate::modifier::Modifier::new()
                            .fill_max_size()
                            .vertical_scroll(sc),
                    )
                    .build(ctx, |ctx| {
                        field.build(ctx);
                    });
            });
            std::thread::sleep(std::time::Duration::from_millis(8));
            crate::animation::update_animations();
        }
    };
    frames(2);
    focus_src.emit_focus();
    frames(4); // focused — animation running
    focus_src.emit_unfocus();
    frames(4); // blurred mid-animation
    focus_src.emit_focus();
    frames(30); // focused again mid-animation — wait for the animation to finish
    composer.layout(crate::layout::Constraints::new(0.0, 500.0, 0.0, 600.0));
    // Find the placeholder node (TextFieldSlotRole::Placeholder marker or text content)
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    fn find_placeholder(
        nodes: &[crate::layout::node::LayoutNode],
        idx: usize,
    ) -> Option<(f32, f32)> {
        let has = nodes[idx].modifier.elements().iter().any(|el| {
            matches!(el, crate::modifier::ModifierElement::TextFieldSlot { role }
                    if *role == TextFieldSlotRole::Placeholder)
        });
        if has {
            return Some((
                nodes[idx].measured_size.width,
                nodes[idx].measured_size.height,
            ));
        }
        for &c in &nodes[idx].children {
            if let Some(s) = find_placeholder(nodes, c) {
                return Some(s);
            }
        }
        None
    }
    let ph = find_placeholder(nodes, root);
    assert!(
        ph.map(|(w, h)| w > 0.0 && h > 0.0).unwrap_or(false),
        "快速切换后 placeholder 节点尺寸应为非 0（实际 {:?}）——渲染不可见",
        ph
    );
}

/// A read-only field draws no caret, and a normal one does.
///
/// material3: `val showCursor = enabled && !readOnly && windowInfo.isWindowFocused && …`
/// (`foundation/text/CoreTextField.kt`). winia drew a caret whenever the focused node had a collapsed
/// selection, so a READ-ONLY field — the exposed dropdown's, for one — blinked a cursor in text nobody
/// could type into.
///
/// Teeth: dropping the `read_only` term from `text_field_show_cursor` fails the first case here; that is
/// the exact shape of the bug this replaced, and the second case keeps the first from passing because
/// the helper answers `false` for everything.
#[test]
fn a_read_only_field_draws_no_caret() {
    fn show_cursor(read_only: bool) -> bool {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let value = State::new(TextFieldValue::new("value"));
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            TextField::new(value.clone())
                .outlined()
                .read_only(read_only)
                .build(ctx);
        });
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        text_field_show_cursor(nodes, root, root)
    }

    assert!(
        !show_cursor(true),
        "a read-only field must not draw a caret (material3's showCursor excludes readOnly)"
    );
    assert!(
        show_cursor(false),
        "an editable field still draws one, so the check above cannot pass by answering false always"
    );
}

#[test]
fn an_ime_delete_surrounding_edit_reaches_the_field_value() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue {
        text: "hello world".to_owned(),
        selection: 5..5,
        composing_range: None,
    });
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        TextField::new(value.clone()).build(ctx);
    });
    let nodes = composer.arena_nodes();
    let index = nodes
        .iter()
        .position(|node| node.ime_edit_callback.borrow().is_some())
        .expect("the TextField input leaf registers an IME edit callback");
    let callback = nodes[index].ime_edit_callback.borrow();
    let callback = callback.as_ref().expect("callback present");
    callback(crate::layout::node::ImeEdit::DeleteSurrounding {
        before_bytes: 2,
        after_bytes: 2,
    });
    assert_eq!(value.get().text, "helorld");
    assert_eq!(value.get().selection, 3..3);
}

#[test]
fn an_input_transformation_filters_a_committed_ime_edit() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue {
        text: "ab".to_owned(),
        selection: 2..2,
        composing_range: None,
    });
    let mut composer = Composer::new();
    {
        let v = value.clone();
        composer.compose(move |ctx| {
            TextField::new(v)
                .input_transformation(max_length_reject(3))
                .build(ctx);
        });
    }
    let nodes = composer.arena_nodes();
    let index = nodes
        .iter()
        .position(|node| node.ime_edit_callback.borrow().is_some())
        .expect("the TextField input leaf registers an IME edit callback");
    let callback = nodes[index].ime_edit_callback.borrow();
    let callback = callback.as_ref().expect("callback present");
    callback(crate::layout::node::ImeEdit::Commit("c".into()));
    assert_eq!(value.get().text, "abc");
    callback(crate::layout::node::ImeEdit::Commit("d".into()));
    assert_eq!(value.get().text, "abc", "the over-long commit is reverted");
    assert_eq!(value.get().selection, 3..3, "and the caret stays put");
}

/// The leading/trailing icons centre in the 56 dp container, NOT in the input line: filled padding
/// starts the text 24 dp down, which used to drag the icons to y=26 in a 56 dp box.
#[test]
fn the_leading_icon_is_centred_in_the_container() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        TextField::new(State::new(TextFieldValue::new("")))
            .supporting_text("support")
            .leading_icon(|ctx| {
                crate::components::Icon::new(crate::graphics::IconSource::svg_path(
                    "M12,4.5C7,4.5 2.73,7.61 1,12c1.73,4.39 6,7.5 11,7.5s9.27,-3.11 11,-7.5C21.27,7.61 17,4.5 12,4.5z",
                ))
                .build(ctx);
            })
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let icon = nodes[root]
        .children
        .iter()
        .copied()
        .find(|&c| {
            nodes[c].modifier.elements().iter().any(|el| {
                matches!(el, ModifierElement::TextFieldSlot { role }
                    if *role == TextFieldSlotRole::Leading)
            })
        })
        .expect("the icon is a child of the container");
    let (y, h) = (nodes[icon].position.y, nodes[icon].measured_size.height);
    assert!(
        (y - (56.0 - h) / 2.0).abs() < 0.5,
        "icon centred in the 56 dp container: y={y}, h={h}"
    );
}

/// The resting label is centred in the painted container: 56 dp box, 24 dp label -> y = 16, for both
/// variants (filled's 24 dp top padding used to push it to 24).
#[test]
fn the_resting_label_is_centred_in_the_container() {
    fn label_y(field: TextField) -> f32 {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            field.build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let child = nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role }
                        if *role == TextFieldSlotRole::Label)
                })
            })
            .expect("the label is a child of the container");
        nodes[child].position.y
    }
    let build = |variant: Option<TextFieldVariant>| {
        let mut f = TextField::new(State::new(TextFieldValue::new(""))).label(|ctx| {
            crate::components::Text::new("Label").build(ctx);
        });
        f = match variant {
            Some(TextFieldVariant::Filled) => f.filled(),
            Some(TextFieldVariant::Outlined) => f.outlined(),
            _ => f,
        };
        f
    };
    assert_eq!(
        label_y(build(Some(TextFieldVariant::Filled))),
        16.0,
        "filled: (56 - 24) / 2"
    );
    assert_eq!(
        label_y(build(Some(TextFieldVariant::Outlined))),
        16.0,
        "outlined: (56 - 24) / 2"
    );
}

/// RTL mirrors the whole field once, at the end of measure: the leading icon moves to the right,
/// the trailing one to the left, and the affixes swap sides of the input. LTR must not move.
#[test]
fn an_rtl_field_mirrors_its_slots() {
    fn slot_of(
        nodes: &[crate::layout::node::LayoutNode],
        parent: usize,
        role: TextFieldSlotRole,
    ) -> Option<usize> {
        nodes[parent].children.iter().copied().find(|&c| {
            nodes[c]
                .modifier
                .elements()
                .iter()
                .any(|el| matches!(el, ModifierElement::TextFieldSlot { role: r } if *r == role))
        })
    }

    struct SlotGeometry {
        width: f32,
        leading_x: f32,
        trailing_x: f32,
        prefix_x: f32,
        suffix_x: f32,
        input_x: f32,
        input_w: f32,
        label_x: f32,
        label_w: f32,
    }

    fn geometry(direction: crate::layout::LayoutDirection) -> SlotGeometry {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        {
            let value = State::new(TextFieldValue::new("abc"));
            composer.compose(move |ctx| {
                TextField::new(value)
                    .filled()
                    .modifier(Modifier::new().layout_direction(direction))
                    .label(|ctx| {
                        crate::components::Text::new("Label").build(ctx);
                    })
                    .leading_icon(|ctx| {
                        crate::components::Text::new("L").build(ctx);
                    })
                    .trailing_icon(|ctx| {
                        crate::components::Text::new("T").build(ctx);
                    })
                    .prefix(|ctx| {
                        crate::components::Text::new("$").build(ctx);
                    })
                    .suffix(|ctx| {
                        crate::components::Text::new("kg").build(ctx);
                    })
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let x_of = |role| {
            let c = slot_of(nodes, root, role).expect("slot present");
            (nodes[c].position.x, nodes[c].measured_size.width)
        };
        let (leading_x, _) = x_of(TextFieldSlotRole::Leading);
        let (trailing_x, _) = x_of(TextFieldSlotRole::Trailing);
        let (prefix_x, _) = x_of(TextFieldSlotRole::Prefix);
        let (suffix_x, _) = x_of(TextFieldSlotRole::Suffix);
        let (input_x, input_w) = x_of(TextFieldSlotRole::Input);
        let (label_x, label_w) = x_of(TextFieldSlotRole::Label);
        SlotGeometry {
            width: nodes[root].measured_size.width,
            leading_x,
            trailing_x,
            prefix_x,
            suffix_x,
            input_x,
            input_w,
            label_x,
            label_w,
        }
    }

    let ltr = geometry(crate::layout::LayoutDirection::Ltr);
    // The container's own horizontal padding (12dp in M3) shifts every child, so "the start edge"
    // is `pad`, not zero — read it off the LTR run instead of hard-coding the Material value.
    let pad = ltr.leading_x;
    assert!(pad > 0.0, "the field pads its content");
    assert!(
        (ltr.trailing_x + 24.0 - (ltr.width - pad)).abs() < 0.5,
        "LTR keeps the trailing icon at the end: {} vs {}",
        ltr.trailing_x + 24.0,
        ltr.width - pad
    );
    assert!(
        (ltr.label_x - ltr.input_x).abs() < 0.5,
        "LTR rests the label at the text start"
    );
    assert!(
        ltr.prefix_x < ltr.input_x,
        "LTR puts the prefix before the text"
    );
    assert!(
        ltr.suffix_x > ltr.input_x + ltr.input_w,
        "LTR puts the suffix after the text"
    );

    let rtl = geometry(crate::layout::LayoutDirection::Rtl);
    assert!(
        (rtl.leading_x + 24.0 - (rtl.width - pad)).abs() < 0.5,
        "RTL mirrors the leading icon to the right: {} vs {}",
        rtl.leading_x + 24.0,
        rtl.width - pad
    );
    assert_eq!(
        rtl.trailing_x, pad,
        "RTL mirrors the trailing icon to the left"
    );
    assert!(
        (rtl.label_x + rtl.label_w - (rtl.input_x + rtl.input_w)).abs() < 0.5,
        "RTL rests the label at the text start, which is the RIGHT edge of the input box: {} vs {}",
        rtl.label_x + rtl.label_w,
        rtl.input_x + rtl.input_w
    );
    assert!(
        rtl.prefix_x > rtl.input_x + rtl.input_w,
        "RTL puts the prefix on the right of the text"
    );
    assert!(
        rtl.suffix_x < rtl.input_x,
        "RTL puts the suffix on the left"
    );
}

/// The ambient path — what a theme provides — reaches the field even when the caller sets no
/// modifier of its own. Same geometry as the explicit-modifier test, through `provides`.
#[test]
fn an_ambient_rtl_direction_mirrors_the_field() {
    fn leading_x() -> (f32, f32) {
        fn walk(
            nodes: &[crate::layout::node::LayoutNode],
            parent: usize,
            role: TextFieldSlotRole,
        ) -> Option<usize> {
            nodes[parent].children.iter().copied().find(|&c| {
                nodes[c].modifier.elements().iter().any(
                    |el| matches!(el, ModifierElement::TextFieldSlot { role: r } if *r == role),
                )
            })
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        {
            // A theme provides the direction; the field itself carries no modifier.
            crate::layout::direction::provides(crate::layout::LayoutDirection::Rtl, || {
                let value = State::new(TextFieldValue::new("abc"));
                composer.compose(move |ctx| {
                    TextField::new(value)
                        .filled()
                        .leading_icon(|ctx| {
                            crate::components::Text::new("L").build(ctx);
                        })
                        .build(ctx);
                });
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let c = walk(nodes, root, TextFieldSlotRole::Leading).expect("leading slot");
        (nodes[c].position.x, nodes[root].measured_size.width)
    }
    let (x, width) = leading_x();
    // 12dp container padding on each side; the icon is 24 wide and now hugs the right edge.
    assert!(
        (x + 24.0 - (width - 12.0)).abs() < 0.5,
        "ambient RTL mirrors the leading icon to the right: {} vs {}",
        x + 24.0,
        width - 12.0
    );
}

/// Flipping the ambient direction mid-run has to mirror the live field, not reuse the layout policy
/// it was built with.
#[test]
fn flipping_the_direction_mirrors_a_live_field() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("abc"));
    {
        let value = value.clone();
        // The theme path: the field carries no direction modifier of its own.
        crate::layout::direction::provides(crate::layout::LayoutDirection::Ltr, || {
            composer.compose(move |ctx| {
                TextField::new(value)
                    .filled()
                    .leading_icon(|ctx| {
                        crate::components::Text::new("L").build(ctx);
                    })
                    .build(ctx);
            });
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let first = {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let c = nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Leading)
                })
            })
            .expect("leading slot");
        (nodes[c].position.x, nodes[root].measured_size.width)
    };
    assert_eq!(first.0, 12.0, "LTR starts at the left padding");

    composer.mark_content_dirty();
    {
        let value = value.clone();
        crate::layout::direction::provides(crate::layout::LayoutDirection::Rtl, || {
            composer.compose(move |ctx| {
                TextField::new(value)
                    .filled()
                    .leading_icon(|ctx| {
                        crate::components::Text::new("L").build(ctx);
                    })
                    .build(ctx);
            });
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let c = nodes[root]
        .children
        .iter()
        .copied()
        .find(|&c| {
            nodes[c].modifier.elements().iter().any(|el| {
                matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Leading)
            })
        })
        .expect("leading slot");
    assert!(
        (nodes[c].position.x + 24.0 - (nodes[root].measured_size.width - 12.0)).abs() < 0.5,
        "the live field follows the direction flip: {} vs {}",
        nodes[c].position.x + 24.0,
        nodes[root].measured_size.width - 12.0
    );
}

#[test]
fn a_disabled_field_refuses_an_accessibility_set_text() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("old"));
    {
        let value = value.clone();
        composer.compose(move |ctx| {
            TextField::new(value).filled().enabled(false).build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let input = nodes[root].children.iter().copied().find(|&c| {
        nodes[c].modifier.elements().iter().any(|el| matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input))
    }).unwrap();
    assert!(
        !crate::semantics::set_text_node_by_id(composer.arena_nodes(), nodes[input].id, "hacked"),
        "a disabled field registers no edit callback"
    );
    assert_eq!(value.get().text, "old");
}

/// Compose reports composition through `onValueChange`, not only the committed text: a controlled
/// observer has to see the preedit or it cannot render/validate the field while IME is composing.
#[test]
fn a_preedit_reports_through_on_value_change() {
    use std::sync::{Arc, Mutex};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new(""));
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    {
        let value = value.clone();
        let seen = seen.clone();
        composer.compose(move |ctx| {
            TextField::new(value)
                .filled()
                .on_value_change(move |v| seen.lock().unwrap().push(v.text.clone()))
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let input = nodes[root].children.iter().copied().find(|&c| {
        nodes[c].modifier.elements().iter().any(|el| matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input))
    }).unwrap();
    {
        let callback = nodes[input].ime_callback.borrow();
        let callback = callback
            .as_ref()
            .expect("an editable field registers a preedit callback");
        callback("拼", Some((0, 1)));
    }
    assert_eq!(value.get().text, "拼");
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        &["拼".to_owned()],
        "the preedit is a value change Compose reports"
    );
}

// PageUp/PageDown move by the field's VISIBLE height (Compose's jumpByPagesOffset). The harness
// lays the field out 200 px high, so 60 lines are several pages tall.
fn page_key_text() -> String {
    (0..60)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn page_keys_jump_by_the_visible_height() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let text = page_key_text();
    let len = text.len();
    let at = |selection: std::ops::Range<usize>| TextFieldValue {
        text: text.clone(),
        selection,
        composing_range: None,
    };
    let down = text_field_nav_key(
        LayoutDirection::Ltr,
        at(0..0),
        &[Key::Named(NamedKey::PageDown)],
        false,
        false,
    );
    assert!(down.start > 0, "PageDown leaves the first line");
    assert!(down.start < len, "PageDown stays inside the text");
    let back = text_field_nav_key(
        LayoutDirection::Ltr,
        at(down.clone()),
        &[Key::Named(NamedKey::PageUp)],
        false,
        false,
    );
    assert_eq!(back, 0..0, "PageUp returns to where the jump started");
}

#[test]
fn shift_page_down_extends_the_selection() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let text = page_key_text();
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text,
            selection: 0..0,
            composing_range: None,
        },
        &[Key::Named(NamedKey::PageDown)],
        true,
        false,
    );
    assert_eq!(selection.start, 0, "the anchor stays at the origin");
    assert!(selection.end > 0, "the moving edge follows the page jump");
}

fn text_field_nav(
    direction: crate::layout::LayoutDirection,
    initial: TextFieldValue,
    left: bool,
) -> std::ops::Range<usize> {
    text_field_nav_with(direction, initial, left, false, true)
}

fn text_field_nav_with(
    direction: crate::layout::LayoutDirection,
    initial: TextFieldValue,
    left: bool,
    shift: bool,
    single_line: bool,
) -> std::ops::Range<usize> {
    use winit::keyboard::{Key, NamedKey};
    let key = Key::Named(if left {
        NamedKey::ArrowLeft
    } else {
        NamedKey::ArrowRight
    });
    text_field_nav_key(direction, initial, &[key], shift, single_line)
}

fn text_field_nav_key(
    direction: crate::layout::LayoutDirection,
    initial: TextFieldValue,
    keys: &[winit::keyboard::Key],
    shift: bool,
    single_line: bool,
) -> std::ops::Range<usize> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(initial);
    {
        let value = value.clone();
        composer.compose(move |ctx| {
            TextField::new(value)
                .filled()
                .single_line(single_line)
                .modifier(Modifier::new().layout_direction(direction))
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    let root = composer.layout_root_idx().unwrap();
    let nodes = composer.arena_nodes();
    let input = nodes[root]
        .children
        .iter()
        .copied()
        .find(|&c| {
            nodes[c].modifier.elements().iter().any(|el| {
                matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input)
            })
        })
        .expect("input leaf");
    // The focus system is not driven in this harness; mark the leaf the way a focused field is.
    nodes[input].display_focused.set(true);
    for key in keys {
        let ke = crate::input::KbEvent {
            key: key.clone(),
            event_type: crate::input::KbEventType::KeyDown,
            is_alt_pressed: false,
            is_ctrl_pressed: false,
            is_shift_pressed: shift,
            is_meta_pressed: false,
            repeat: false,
        };
        assert!(
            crate::app::dispatch_key_in_arena(composer.arena_nodes(), root, nodes[root].id, &ke),
            "the navigation path consumes the key"
        );
    }
    value.get().selection.clone()
}

#[test]
fn arrow_up_and_down_round_trip_on_a_wrapped_line() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let text = "a".repeat(120);
    let up = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: text.clone(),
            selection: 60..60,
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowUp)],
        false,
        false,
    );
    assert!(
        up.start > 0 && up.start < 60,
        "Up lands on the previous VISUAL line at the same column, got {up:?}"
    );
    let down = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text,
            selection: up.clone(),
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowDown)],
        false,
        false,
    );
    assert_eq!(down.start, 60, "Down returns to the remembered column");
}

#[test]
fn arrow_down_from_a_wrap_boundary_moves_one_line() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    // 28 'a' fill one line at the harness width (measured on the 400px field).
    let text = "a".repeat(120);
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text,
            selection: 28..28,
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowDown)],
        false,
        false,
    );
    assert_eq!(
        selection.start, 56,
        "the next visual line's end, not two lines down"
    );
}

#[test]
fn arrow_right_at_a_soft_wrap_end_moves_into_the_next_line() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    // 28 'a' fill one line at the harness width (measured on the 400px field).
    let text = "a".repeat(120);
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text,
            selection: 28..28,
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowRight)],
        false,
        false,
    );
    assert_eq!(
        selection.start, 29,
        "the boundary offset is drawn at the previous line's end; Right steps into line 2"
    );
}

#[test]
fn arrow_left_after_the_first_character_of_a_soft_wrap_start_reaches_it() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let text = "a".repeat(120);
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text,
            selection: 29..29,
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowLeft)],
        false,
        false,
    );
    assert_eq!(
        selection.start, 28,
        "Left crosses back to the soft-wrap boundary, not the previous line's start"
    );
}

/// The RTL mirror of the soft-wrap boundary trap: in an RTL paragraph the boundary offset
/// is drawn at the previous line's (left) end, and the visual arrows must cross it — Right
/// (logical previous) and Left (logical next) — instead of being consumed in place.
#[test]
fn rtl_soft_wrap_boundary_arrows_cross_lines() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let build = |initial: TextFieldValue| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        let value = State::new(initial);
        {
            let value = value.clone();
            composer.compose(move |ctx| {
                TextField::new(value)
                    .filled()
                    .modifier(Modifier::new().layout_direction(LayoutDirection::Rtl))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let input = nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input)
                })
            })
            .expect("input leaf");
        nodes[input].display_focused.set(true);
        (value, composer, root, input)
    };
    let dispatch = |composer: &mut Composer, root: usize, key: Key| {
        let ke = crate::input::KbEvent {
            key,
            event_type: crate::input::KbEventType::KeyDown,
            is_alt_pressed: false,
            is_ctrl_pressed: false,
            is_shift_pressed: false,
            is_meta_pressed: false,
            repeat: false,
        };
        assert!(
            crate::app::dispatch_key_in_arena(composer.arena_nodes(), root, composer.arena_nodes()[root].id, &ke),
            "the navigation path consumes the key"
        );
    };
    // Hebrew letters (2 bytes each): logical order runs right-to-left on screen.
    let text = "\u{5d0}".repeat(120);
    let (_v, mut probe, _proot, pinput) = build(TextFieldValue {
        text: text.clone(),
        selection: 0..0,
        composing_range: None,
    });
    let boundary = {
        let nodes = probe.arena_nodes();
        let borrow = nodes[pinput].cached_paragraph.borrow();
        let para = borrow.as_ref().expect("leaf paragraph");
        crate::text::TextLayout::new(para)
            .get_line_range(0)
            .expect("first line")
            .end
    };
    assert!(boundary > 0 && boundary < text.len(), "measured boundary: {boundary}");
    let (value, mut composer, root, _input) = build(TextFieldValue {
        text: text.clone(),
        selection: boundary..boundary,
        composing_range: None,
    });
    dispatch(&mut composer, root, Key::Named(NamedKey::ArrowRight));
    assert_eq!(
        value.get().selection.end,
        boundary - 2,
        "Right at the RTL wrap boundary steps to the previous char"
    );
    let (value, mut composer, root, _input) = build(TextFieldValue {
        text: text.clone(),
        selection: boundary..boundary,
        composing_range: None,
    });
    dispatch(&mut composer, root, Key::Named(NamedKey::ArrowLeft));
    assert_eq!(
        value.get().selection.end,
        boundary + 2,
        "Left at the RTL wrap boundary steps into the next line"
    );
}

#[test]
fn arrow_up_from_the_text_end_moves_to_the_previous_line() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let text = "aa\nbb\ncc";
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: text.to_owned(),
            selection: text.len()..text.len(),
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowUp)],
        false,
        false,
    );
    assert_eq!(selection.start, 5, "the end of the second line");
}

#[test]
fn arrow_down_at_the_text_end_stays_on_the_last_line() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let text = "aa\nbb\ncc";
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: text.to_owned(),
            selection: text.len()..text.len(),
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowDown)],
        false,
        false,
    );
    assert_eq!(
        selection.start,
        text.len(),
        "there is no line below the last"
    );
}

#[test]
fn rtl_arrows_move_the_caret_visually() {
    use crate::layout::LayoutDirection;
    // "مرحبا": every character is two bytes, so the first logical boundary after 0 is 2.
    let into = text_field_nav(
        LayoutDirection::Rtl,
        TextFieldValue {
            text: "مرحبا".to_owned(),
            selection: 0..0,
            composing_range: None,
        },
        true,
    );
    assert_eq!(into, 2..2, "ArrowLeft at the RTL start moves into the run");

    let back = text_field_nav(
        LayoutDirection::Rtl,
        TextFieldValue {
            text: "مرحبا".to_owned(),
            selection: 2..2,
            composing_range: None,
        },
        false,
    );
    assert_eq!(back, 0..0, "ArrowRight steps back to the start");
}

#[test]
fn ltr_arrows_keep_their_logical_steps() {
    use crate::layout::LayoutDirection;
    let back = text_field_nav(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: "abc".to_owned(),
            selection: 1..1,
            composing_range: None,
        },
        true,
    );
    assert_eq!(back, 0..0);

    let forward = text_field_nav(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: "abc".to_owned(),
            selection: 1..1,
            composing_range: None,
        },
        false,
    );
    assert_eq!(forward, 2..2);
}

/// Shift+Arrow extends the selection along the VISUAL direction, so an RTL run grows toward the
/// logical end when the user holds Shift and presses Left.
#[test]
fn rtl_shift_arrow_extends_visually() {
    use crate::layout::LayoutDirection;
    let selection = text_field_nav_with(
        LayoutDirection::Rtl,
        TextFieldValue {
            text: "مرحبا".to_owned(),
            selection: 0..0,
            composing_range: None,
        },
        true,
        true,
        true,
    );
    assert_eq!(selection, 0..2, "Shift+Left extends toward the logical end");
}

/// A multi-line field wraps at the line's logical start: ArrowLeft on line 2 lands on the end of
/// line 1 rather than staying on the same line.
#[test]
fn a_multiline_field_wraps_left_at_the_line_start() {
    use crate::layout::LayoutDirection;
    let selection = text_field_nav_with(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: "ab\ncd".to_owned(),
            selection: 3..3,
            composing_range: None,
        },
        true,
        false,
        false,
    );
    assert_eq!(
        selection,
        2..2,
        "ArrowLeft at a line start wraps to the previous end"
    );
}

fn container_shape(composer: &mut Composer) -> Option<crate::graphics::Shape> {
    let root = composer.layout_root_idx()?;
    let nodes = composer.arena_nodes();
    nodes[root]
        .modifier
        .elements()
        .iter()
        .find_map(|el| match el {
            ModifierElement::TextFieldVisual { shape, .. } => Some(shape.eval()),
            _ => None,
        })
}

/// A hoisted scroll state is authoritative: rendering reconciles the stored offset so
/// the caret stays in the window (and writes it back), while an unfocused field keeps
/// its programmatic offset (clamped to the measured max).
#[test]
fn a_hoisted_scroll_state_offsets_the_render_and_reconciles_to_the_caret() {
    let run = |initial: f32, caret_at_end: bool, focused: bool| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let text = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
        let mut composer = Composer::new();
        let scroll = TextFieldScrollState::with_initial(
            crate::scroll::overscroll::Orientation::Horizontal,
            initial,
        );
        let scroll_in = scroll.clone();
        {
            let value = State::new(TextFieldValue::new(text.clone()));
            composer.compose(move |ctx| {
                TextField::new(value)
                    .single_line(true)
                    .no_container()
                    .scroll_state(scroll_in.clone())
                    .modifier(Modifier::new().width(100.0).height(40.0))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 60.0));
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        assert!(
            leaf.modifier.text_field_scroll_state().is_some(),
            "the hoisted state rides the input leaf"
        );
        leaf.display_focused.set(focused);
        leaf.cursor_visible.set(true);
        leaf.cursor_index
            .set(if caret_at_end { text.len() } else { 0 });
        let mut surface = skia_safe::surfaces::raster_n32_premul((200, 60)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        crate::render::render(composer.arena_nodes(), root, canvas);
        (
            scroll.offset.peek(),
            scroll.max_offset(),
            scroll.viewport_size(),
        )
    };

    let (offset, max_off, viewport) = run(0.0, true, true);
    assert!(
        offset > 0.0,
        "the caret at the end pulls the stored window forward: {offset}"
    );
    assert!(
        max_off >= offset,
        "the window sits at most at the measured max: {max_off}"
    );
    assert!(viewport > 0.0, "the viewport wrote back: {viewport}");

    let (offset, _, _) = run(80.0, false, true);
    assert!(
        offset < 1.0,
        "the caret at the start pulls the window back to the start: {offset}"
    );

    let (offset, max_off, _) = run(80.0, false, false);
    assert_eq!(
        offset,
        80.0f32.min(max_off),
        "unfocused keeps the programmatic offset (clamped)"
    );
}
/// Under `max_lines` a vertical scroll state builds the FULL paragraph and caps the viewport
/// at max_lines lines (Compose scrolls within maxLines): the container stays at the capped
/// height while max_offset spans the whole text, and the caret window reconciles to the end.
#[test]
fn vertical_scroll_state_windows_a_full_paragraph_under_max_lines() {
    let text = format!("{}line", "line\n".repeat(19));
    let run = |focused_caret_end: bool| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        let scroll = TextFieldScrollState::with_initial(
            crate::scroll::overscroll::Orientation::Vertical,
            0.0,
        );
        let scroll_in = scroll.clone();
        {
            let value = State::new(TextFieldValue::new(text.clone()));
            composer.compose(move |ctx| {
                TextField::new(value)
                    .max_lines(3)
                    .scroll_state(scroll_in.clone())
                    .modifier(Modifier::new().width(200.0))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        if focused_caret_end {
            leaf.display_focused.set(true);
            leaf.cursor_visible.set(true);
            leaf.cursor_index.set(text.len());
        }
        let mut surface = skia_safe::surfaces::raster_n32_premul((400, 400)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        crate::render::render(composer.arena_nodes(), root, canvas);
        let para_h = {
            let borrow = leaf.cached_paragraph.borrow();
            borrow.as_ref().expect("the leaf paragraph").height()
        };
        (
            scroll.offset.peek(),
            scroll.max_offset(),
            scroll.viewport_size(),
            para_h,
            nodes[root].measured_size.height,
        )
    };
    let (_off, max_off, viewport, para_h, root_h) = run(false);
    assert!(para_h > 300.0, "the paragraph built full (20 lines): {para_h}");
    assert!(root_h < 170.0, "the container caps at max_lines, not the full text: {root_h}");
    assert!(max_off > 200.0, "the window spans the hidden lines: {max_off}");
    assert!((para_h - viewport - max_off).abs() < 3.0, "para = viewport + max: {para_h} vs {viewport} + {max_off}");
    let (off, _max_off, viewport, para_h, _) = run(true);
    assert!(off + viewport >= para_h - 3.0, "caret window reaches the last line: {off} + {viewport} vs {para_h}");
}
/// A hoisted VERTICAL scroll state turns a bounded multiline field into a viewport: the
/// container stops growing at the bound, limits write back, and a focused caret at the end
/// reconciles the window so the caret stays inside.
#[test]
fn a_hoisted_vertical_scroll_state_windows_the_multiline_render() {
    let text = format!("{}line", "line\n".repeat(19));
    let run = |initial: f32, focused_caret_end: bool| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        let scroll = TextFieldScrollState::with_initial(
            crate::scroll::overscroll::Orientation::Vertical,
            initial,
        );
        let scroll_in = scroll.clone();
        {
            let value = State::new(TextFieldValue::new(text.clone()));
            composer.compose(move |ctx| {
                TextField::new(value)
                    .scroll_state(scroll_in.clone())
                    .modifier(Modifier::new().width(200.0).height(100.0))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        if focused_caret_end {
            leaf.display_focused.set(true);
            leaf.cursor_visible.set(true);
            leaf.cursor_index.set(text.len());
        }
        let mut surface = skia_safe::surfaces::raster_n32_premul((400, 400)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        crate::render::render(composer.arena_nodes(), root, canvas);
        let para_h = {
            let borrow = leaf.cached_paragraph.borrow();
            borrow.as_ref().expect("the leaf paragraph").height()
        };
        let root_h = nodes[root].measured_size.height;
        (
            scroll.offset.peek(),
            scroll.max_offset(),
            scroll.viewport_size(),
            para_h,
            root_h,
        )
    };
    let (off, max_off, viewport, para_h, root_h) = run(0.0, false);
    assert!(max_off > 0.0, "overflow writes back a max offset: {max_off}");
    assert!(
        viewport > 40.0 && viewport < 140.0,
        "viewport is the bounded content height: {viewport}"
    );
    assert!(
        root_h <= 101.0,
        "the container stops at the 100px bound instead of growing: {root_h} (para {para_h})"
    );
    assert!(
        (para_h - viewport - max_off).abs() < 2.0,
        "para height spans viewport + max: {para_h} vs {viewport} + {max_off}"
    );
    assert_eq!(off, 0.0, "unfocused keeps the initial offset");
    let (off, max_off, viewport, para_h, _) = run(0.0, true);
    // The caret bottom is the TRIMMED line box (para.height() includes the bottom trim,
    // ~1.4px here), so the window reaching it lands a trim short of the raw para height.
    assert!(
        off + viewport >= para_h - 3.0,
        "caret window reaches the last line: off {off} + viewport {viewport} vs para {para_h}"
    );
    assert!(off <= max_off + 0.01, "offset clamped to max: {off} vs {max_off}");
    let (off, max_off, _, _, _) = run(99999.0, false);
    assert_eq!(off, max_off, "an out-of-range initial offset clamps to max");
}
/// Selection handles are drawn (and grab-tested) from the same points the painter uses: on a
/// horizontally windowed single-line field the points must sit at the PAINTED glyph positions,
/// not in unshifted paragraph space. Covers both windows — a hoisted scroll state's stored
/// offset and the derived caret window.
#[test]
fn selection_handles_follow_the_horizontal_window() {
    let run = |with_state: bool, initial: f32| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let text = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
        let mut composer = Composer::new();
        let scroll = TextFieldScrollState::with_initial(
            crate::scroll::overscroll::Orientation::Horizontal,
            initial,
        );
        let scroll_in = scroll.clone();
        {
            let value = State::new(TextFieldValue::new(text.clone()));
            composer.compose(move |ctx| {
                let mut field = TextField::new(value).single_line(true).no_container();
                if with_state {
                    field = field.scroll_state(scroll_in.clone());
                }
                field
                    .modifier(Modifier::new().width(100.0).height(40.0))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 60.0));
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        let reg = leaf
            .registrar
            .borrow()
            .clone()
            .expect("the leaf registrar");
        reg.set_selection(10, 30);
        leaf.display_focused.set(true);
        leaf.cursor_index.set(text.len());
        let (abs_x, _) = crate::app::node_abs_position(nodes, root, leaf.id);
        let para_ref = leaf.cached_paragraph.borrow();
        let para = para_ref.as_ref().expect("the leaf paragraph");
        let (cx30, _, _) = crate::text::TextLayout::new(para)
            .get_cursor_position(30)
            .expect("caret 30");
        let (pad_s, _, pad_e, _) = leaf.resolved_padding;
        let content_w = (leaf.content_box().width - pad_s - pad_e).max(0.0);
        let window = if with_state {
            let max_off = (para.max_intrinsic_width() - content_w).max(0.0);
            initial.clamp(0.0, max_off)
        } else {
            let (cx_end, _, _) = crate::text::TextLayout::new(para)
                .get_cursor_position(text.len())
                .expect("caret end");
            crate::render::pass::horizontal_window_offset(cx_end, content_w)
        };
        let points = crate::layout::selection_handles::selection_handle_points(nodes, root, &reg)
            .expect("two handles");
        (points[1].x, abs_x + pad_s + cx30 - window)
    };

    let (got, want) = run(true, 120.0);
    assert!((got - want).abs() < 0.5, "stored-offset handle x: got {got}, want {want}");
    let (got, want) = run(false, 0.0);
    assert!((got - want).abs() < 0.5, "derived-window handle x: got {got}, want {want}");
}
/// The painted handle is Compose's shape — a bulb (circle) unioned with the square quadrant
/// on the tip side, hanging below the line — not a dot on a stem. The bulb centre and the
/// tip quadrant carry the handle colour; just outside the bulb the background shows.
#[test]
fn selection_handles_paint_the_compose_shape() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new("abcdefghij"));
        composer.compose(move |ctx| {
            TextField::new(value)
                .single_line(true)
                .no_container()
                .modifier(Modifier::new().width(200.0).height(40.0))
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 240.0, 0.0, 80.0));
    let root = composer.layout_root_idx().expect("root");
    let nodes = composer.arena_nodes();
    let leaf = nodes
        .iter()
        .find(|n| {
            n.modifier
                .elements()
                .iter()
                .any(|el| matches!(el, ModifierElement::TextContent { .. }))
        })
        .expect("the input leaf");
    let reg = leaf
        .registrar
        .borrow()
        .clone()
        .expect("the leaf registrar");
    reg.set_selection(2, 5);
    leaf.display_focused.set(true);
    leaf.cursor_visible.set(true);
    leaf.cursor_index.set(5);
    let points = crate::layout::selection_handles::selection_handle_points(nodes, root, &reg)
        .expect("two handles");
    assert!(
        points[0].is_left && !points[1].is_left,
        "ltr handles mirror: {points:?}"
    );
    let mut surface = skia_safe::surfaces::raster_n32_premul((240, 80)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    crate::render::render(composer.arena_nodes(), root, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let at = |x: f32, y: f32| px[(y as usize) * 240 + (x as usize)];
    let white = [255u8, 255, 255, 255];
    // End (right) handle: bulb centre and tip quadrant are handle-coloured; left of the bulb is not.
    let end = points[1];
    let bulb = at(end.x + 12.5, end.y + 12.5);
    assert_ne!(bulb, white, "the end bulb is painted");
    assert_eq!(
        at(end.x + 3.0, end.y + 3.0),
        bulb,
        "the tip quadrant joins the bulb"
    );
    assert_eq!(
        at(end.x - 6.0, end.y + 12.5),
        white,
        "left of the end bulb is background"
    );
    // Start (left, mirrored) handle: bulb hangs left of its tip; right of the bulb is background.
    let start = points[0];
    let bulb = at(start.x - 12.5, start.y + 12.5);
    assert_ne!(bulb, white, "the start bulb is painted");
    assert_eq!(at(start.x - 3.0, start.y + 3.0), bulb, "the mirrored tip quadrant joins the bulb");
    assert_eq!(at(start.x + 6.0, start.y + 12.5), white, "right of the start bulb is background");
}

/// M3's caret stroke is 2dp (`TextFieldDefaults.CursorWidth`): at scale 1 the summed
/// per-column coverage of the caret line (coverage estimated against its darkest column)
/// measures 2.0 logical pixels regardless of sub-pixel placement.
#[test]
fn caret_stroke_measures_two_logical_pixels() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        // Empty text: no glyphs share the caret row, so the coverage sum is the stroke alone.
        let value = State::new(TextFieldValue::new(""));
        composer.compose(move |ctx| {
            TextField::new(value)
                .single_line(true)
                .no_container()
                .modifier(Modifier::new().width(200.0).height(40.0))
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 240.0, 0.0, 80.0));
    let root = composer.layout_root_idx().expect("root");
    let nodes = composer.arena_nodes();
    let leaf = nodes
        .iter()
        .find(|n| {
            n.modifier
                .elements()
                .iter()
                .any(|el| matches!(el, ModifierElement::TextContent { .. }))
        })
        .expect("the input leaf");
    let reg = leaf
        .registrar
        .borrow()
        .clone()
        .expect("the leaf registrar");
    reg.set_selection(0, 0);
    leaf.display_focused.set(true);
    leaf.cursor_visible.set(true);
    leaf.cursor_index.set(0);
    let (abs_x, abs_y) = crate::app::node_abs_position(nodes, root, leaf.id);
    let (pad_s, _, _, _) = leaf.resolved_padding;
    let (cx, cy, ch) = {
        let borrow = leaf.cached_paragraph.borrow();
        let para = borrow.as_ref().expect("the leaf paragraph");
        crate::text::TextLayout::new(para)
            .get_cursor_position(0)
            .expect("caret 0")
    };
    let caret_x = abs_x + pad_s + cx;
    let row = (abs_y + cy + ch / 2.0) as usize;
    let mut surface = skia_safe::surfaces::raster_n32_premul((240, 80)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    crate::render::render(composer.arena_nodes(), root, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    let x0 = (caret_x.round() as i32 - 3).max(0) as usize;
    let window: Vec<f32> = (0..13)
        .map(|i| px[row * 240 + x0 + i][0] as f32)
        .collect();
    let darkest = window.iter().copied().fold(f32::MAX, f32::min);
    assert!(darkest < 200.0, "the caret column is painted (darkest {darkest})");
    let coverage: f32 = window
        .iter()
        .map(|v| (255.0 - v) / (255.0 - darkest))
        .sum();
    assert!(
        (coverage - 2.0).abs() < 0.25,
        "caret coverage sums to 2 logical px, got {coverage} (darkest {darkest})"
    );
}
/// A single-line field is a NOWRAP line in a moving window: typing past the right edge has to keep
/// the caret inside the box. Rendering used to paint the whole line at the box origin and clip it,
/// so the caret sat past the edge and was never visible.
#[test]
fn a_long_single_line_scrolls_its_caret_into_view() {
    let sample = |caret_at_end: bool| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let text = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
        let mut composer = Composer::new();
        {
            let value = State::new(TextFieldValue::new(text.clone()));
            composer.compose(move |ctx| {
                TextField::new(value)
                    .single_line(true)
                    .no_container()
                    .modifier(Modifier::new().width(100.0).height(40.0))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 200.0, 0.0, 60.0));
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        leaf.display_focused.set(true);
        leaf.cursor_visible.set(true);
        leaf.cursor_index
            .set(if caret_at_end { text.len() } else { 0 });
        let mut surface = skia_safe::surfaces::raster_n32_premul((200, 60)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        crate::render::render(composer.arena_nodes(), root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        // A cheap signature of the LEFTMOST columns: the window slides the glyphs there, so a caret
        // far to the right changes what those columns show.
        let mut hash = 0u64;
        for y in 0..40 {
            for x in 16..40 {
                hash = hash
                    .wrapping_mul(31)
                    .wrapping_add(px[y * 200 + x][2] as u64);
            }
        }
        hash
    };
    assert_ne!(
        sample(true),
        sample(false),
        "typing past the edge slides the line so the caret stays visible"
    );
}

// ── Component styling (docs/component-authoring.md section 6.1) ──

/// A `TextFieldStyling` in scope changes exactly what it sets, and `build` resolves through the same
/// helper — calling `filled_from_theme` directly would have ignored it.
#[test]
fn a_text_field_styling_reaches_the_container() {
    use crate::components::component_styles::{ComponentStyles, with_component_styles};
    let theme = crate::theme::ThemeColors::light_from_seed(0x6750A4);
    let green = crate::graphics::Color::from_argb(255, 0, 128, 0);
    let plain = crate::text::field::text_field_colors_with_styles(&theme, TextFieldVariant::Filled);
    let styled = with_component_styles(
        ComponentStyles::new().with(crate::text::field::TextFieldStyling::new(move |scope| {
            scope.container(green);
        })),
        || crate::text::field::text_field_colors_with_styles(&theme, TextFieldVariant::Filled),
    );
    assert_eq!(styled.container, green, "the styling sets the container");
    assert_eq!(
        styled.focused_container, green,
        "the focused fill moves with it"
    );
    assert_eq!(
        styled.text, plain.text,
        "everything the styling did not set keeps the theme derivation"
    );
}

#[test]
fn the_build_resolves_its_colours_through_the_styling() {
    use crate::components::component_styles::{ComponentStyles, with_component_styles};
    let theme = crate::theme::ThemeColors::light_from_seed(0x6750A4);
    let green = crate::graphics::Color::from_argb(255, 0, 128, 0);
    let container = with_component_styles(
        ComponentStyles::new().with(crate::text::field::TextFieldStyling::new(move |scope| {
            scope.container(green);
        })),
        || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _guard = rt.enter();
            let mut composer = Composer::new();
            let value = State::new(TextFieldValue::new("a"));
            composer.compose(move |ctx| {
                TextField::new(value).filled().build(ctx);
            });
            let root = composer.layout_root_idx().unwrap();
            composer.arena_nodes()[root]
                .modifier
                .elements()
                .iter()
                .find_map(|el| match el {
                    ModifierElement::TextFieldVisual { colors, .. } => Some(colors.container),
                    _ => None,
                })
                .expect("the container visual")
        },
    );
    assert_eq!(
        container, green,
        "the field builds with the styled container"
    );
    assert_ne!(
        green,
        crate::text::field::text_field_colors_with_styles(&theme, TextFieldVariant::Filled)
            .container,
        "and that differs from the plain theme derivation"
    );
}

#[test]
fn the_default_shape_is_the_m3_rounded_rectangle() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new("a"));
        composer.compose(move |ctx| {
            TextField::new(value).filled().build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    assert_eq!(
        container_shape(&mut composer),
        Some(crate::components::TextFieldDefaults::shape()),
        "a field that sets no shape uses the M3 default"
    );
}

/// The painter used to ignore the shape and always draw a 4 dp all-corner rectangle, so a custom
/// shape reached the visual element but changed nothing on screen.
#[test]
fn the_painter_honours_the_container_shape() {
    let theme = crate::theme::ThemeColors::light_from_seed(0x6750A4);
    let sample = |shape: crate::graphics::Shape| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        {
            let value = State::new(TextFieldValue::new("a"));
            composer.compose(move |ctx| {
                TextField::new(value)
                    .filled()
                    .shape(shape)
                    .modifier(Modifier::new().width(200.0).height(56.0))
                    .build(ctx);
            });
        }
        composer.layout(crate::layout::Constraints::new(0.0, 300.0, 0.0, 120.0));
        let mut surface = skia_safe::surfaces::raster_n32_premul((300, 120)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        let root = composer.layout_root_idx().expect("root");
        crate::render::render(composer.arena_nodes(), root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
        let p = px[1 * 300 + 1];
        (p[2] as i32, p[1] as i32, p[0] as i32)
    };
    let container = crate::text::field::TextFieldDefaults::filled_colors(&theme).container;
    let container = (container.r as i32, container.g as i32, container.b as i32);
    let square = sample(crate::graphics::Shape::RoundedRect { corner_radius: 0.0 });
    assert!(
        (square.0 - container.0).abs() <= 8
            && (square.1 - container.1).abs() <= 8
            && (square.2 - container.2).abs() <= 8,
        "a square shape fills its own top-left corner: {square:?} vs {container:?}"
    );
    let rounded = sample(crate::graphics::Shape::TopRoundedRect { radius: 12.0 });
    assert!(
        (rounded.0 - container.0).abs() > 8 || (rounded.1 - container.1).abs() > 8,
        "a rounded shape leaves the corner to the background: {rounded:?} vs {container:?}"
    );
}

#[test]
fn a_custom_shape_reaches_the_container_visual() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new("a"));
        composer.compose(move |ctx| {
            TextField::new(value)
                .outlined()
                .shape(crate::graphics::Shape::RoundedRect {
                    corner_radius: 12.0,
                })
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 200.0));
    assert_eq!(
        container_shape(&mut composer),
        Some(crate::graphics::Shape::RoundedRect {
            corner_radius: 12.0
        }),
        "the caller's shape is what the container draws"
    );
}

/// Up/Down land on the same column of the adjacent line, not at its start.
#[test]
fn down_keeps_the_caret_column() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    // Two equally wide lines; column 2 on line 1 is the same x as column 2 on line 2.
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: "aaaa\nbbbb".to_owned(),
            selection: 2..2,
            composing_range: None,
        },
        &[Key::Named(NamedKey::ArrowDown)],
        false,
        false,
    );
    assert_eq!(selection, 7..7, "line 2, third column");
}

/// Crossing a SHORT line must not lose the column: the second Down returns to the original x on
/// the next full line, which is what `caret_column` remembers.
#[test]
fn a_short_line_does_not_lose_the_column() {
    use crate::layout::LayoutDirection;
    use winit::keyboard::{Key, NamedKey};
    let down = Key::Named(NamedKey::ArrowDown);
    let selection = text_field_nav_key(
        LayoutDirection::Ltr,
        TextFieldValue {
            text: "aaaa\nb\naaaa".to_owned(),
            selection: 3..3,
            composing_range: None,
        },
        &[down.clone(), down],
        false,
        false,
    );
    assert_eq!(
        selection,
        10..10,
        "back on the column the first line had, past the short line"
    );
}

/// The field is one accessibility control: an edit box named by its label, carrying its text.
#[test]
fn a_text_field_declares_its_role_name_and_text() {
    fn walk<'a>(
        nodes: &'a [crate::semantics::SemanticsNode],
        out: &mut Vec<&'a crate::semantics::SemanticsNode>,
    ) {
        for node in nodes {
            out.push(node);
            walk(&node.children, out);
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new("12"));
        composer.compose(|ctx| {
            TextField::new(value)
                .filled()
                .label(|ctx| {
                    crate::components::Text::new("Amount").build(ctx);
                })
                .supporting_text("USD")
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let root = composer.layout_root_idx().unwrap();
    let tree = crate::semantics::semantics_tree(composer.arena_nodes(), root);
    let mut all = Vec::new();
    walk(&tree, &mut all);
    let field = all
        .iter()
        .find(|node| node.role == Some(crate::semantics::SemanticsRole::TextField))
        .expect("the field is in the semantics tree");
    assert_eq!(
        field.name.as_deref(),
        Some("Amount"),
        "the label names the edit box"
    );
    assert_eq!(field.state.editable_text_value(), Some("12"));
    assert_eq!(field.state.enabled_value(), Some(true));
    assert_eq!(field.state.read_only_value(), Some(false));
    assert!(
        field.bounds.2 > 0.0 && field.bounds.3 > 0.0,
        "the bounds are the field box"
    );
    assert!(
        all.iter()
            .all(|node| node.role != Some(crate::semantics::SemanticsRole::Image)),
        "a decorative leading icon must not become a sibling element"
    );
}

fn field_semantics(composer: &mut Composer) -> Option<crate::semantics::SemanticsNode> {
    fn walk(
        nodes: &[crate::semantics::SemanticsNode],
        out: &mut Option<crate::semantics::SemanticsNode>,
    ) {
        for node in nodes {
            if node.role == Some(crate::semantics::SemanticsRole::TextField) {
                *out = Some(node.clone());
            }
            walk(&node.children, out);
        }
    }
    let root = composer.layout_root_idx()?;
    let tree = crate::semantics::semantics_tree(composer.arena_nodes(), root);
    let mut out = None;
    walk(&tree, &mut out);
    out
}

/// A read-only field keeps the caret movable (Compose keeps it focusable and selectable) and
/// refuses every edit, including a programmatic SetText.
#[test]
fn a_read_only_field_moves_the_caret_but_refuses_edits() {
    use crate::layout::node::ImeEdit;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("abc"));
    {
        let v = value.clone();
        composer.compose(move |ctx| {
            TextField::new(v).filled().read_only(true).build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let nodes = composer.arena_nodes();
    let leaf = nodes
        .iter()
        .find(|n| n.ime_edit_callback.borrow().is_some())
        .expect("the read-only field carries the movement channel");
    let callback = leaf.ime_edit_callback.borrow();
    let callback = callback.as_ref().expect("borrowed");
    callback(ImeEdit::MoveVisual {
        target: 1,
        extend: false,
        backward: false,
    });
    assert_eq!(value.get().selection, 1..1, "the caret moves");
    callback(ImeEdit::Commit("X".into()));
    assert_eq!(value.get().text, "abc", "a commit is refused");
    assert_eq!(value.get().selection, 1..1, "and leaves the caret alone");
}

#[test]
fn a_read_only_field_reports_its_text_as_read_only() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new("locked"));
        composer.compose(|ctx| {
            TextField::new(value).filled().read_only(true).build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let field = field_semantics(&mut composer).expect("the field is in the tree");
    assert_eq!(field.state.editable_text_value(), Some("locked"));
    assert_eq!(field.state.read_only_value(), Some(true));
}

#[test]
fn an_error_field_reports_its_supporting_text() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new(""));
        composer.compose(|ctx| {
            TextField::new(value)
                .filled()
                .is_error(true)
                .supporting_text("Invalid amount")
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let field = field_semantics(&mut composer).expect("the field is in the tree");
    assert_eq!(field.state.error_value(), Some("Invalid amount"));
    assert_eq!(field.state.enabled_value(), Some(true));
}

/// A masked field announces what is on screen, not the secret behind it: the value a reader speaks
/// is the transformed text (Compose exposes the raw text; recorded as a deliberate difference).
#[test]
fn a_password_field_reports_the_masked_text() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    {
        let value = State::new(TextFieldValue::new("secret"));
        composer.compose(|ctx| {
            TextField::new(value)
                .filled()
                .visual_transformation(
                    crate::text::transformation::PasswordTransformation::default(),
                )
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let field = field_semantics(&mut composer).expect("the field is in the tree");
    assert_eq!(
        field.state.editable_text_value(),
        Some("••••••"),
        "the announced text is the mask, never the password"
    );
}

/// UIA's Value pattern writes through the same edit channel the IME uses; a read-only field
/// registers no edit callback, so the write is refused instead of silently ignored.
#[test]
fn an_accessibility_set_text_replaces_the_value() {
    fn input_id(composer: &mut Composer) -> u64 {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input)
                })
            })
            .map(|c| nodes[c].id)
            .expect("the input slot is a child of the container")
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("old"));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    {
        let value = value.clone();
        let seen = seen.clone();
        composer.compose(|ctx| {
            TextField::new(value)
                .filled()
                .on_value_change(move |v| seen.lock().unwrap().push(v.text))
                .build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let id = input_id(&mut composer);
    assert!(
        crate::semantics::set_text_node_by_id(composer.arena_nodes(), id, "written"),
        "an editable field accepts a set-text write"
    );
    assert_eq!(value.get().text, "written");
    assert_eq!(value.get().selection, 7..7);
    assert_eq!(*seen.lock().unwrap(), vec!["written".to_owned()]);
}

#[test]
fn a_read_only_field_refuses_an_accessibility_set_text() {
    fn input_id(composer: &mut Composer) -> u64 {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input)
                })
            })
            .map(|c| nodes[c].id)
            .expect("the input slot is a child of the container")
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("locked"));
    {
        let value = value.clone();
        composer.compose(|ctx| {
            TextField::new(value).filled().read_only(true).build(ctx);
        });
    }
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let id = input_id(&mut composer);
    assert!(
        !crate::semantics::set_text_node_by_id(composer.arena_nodes(), id, "nope"),
        "a read-only field has no edit callback to write through"
    );
    assert_eq!(value.get().text, "locked");
}

/// Skip is the point of the content signature: an unchanged field must not rebuild its slots.
#[test]
fn an_unchanged_field_skips_recomposing_its_slots() {
    fn frame(
        composer: &mut Composer,
        value: &State<TextFieldValue>,
        counter: &std::sync::Arc<std::sync::Mutex<usize>>,
    ) {
        let value = value.clone();
        let counter = counter.clone();
        composer.compose(|ctx| {
            TextField::new(value)
                .filled()
                .label(move |ctx| {
                    *counter.lock().unwrap() += 1;
                    crate::components::Text::new("Label").build(ctx);
                })
                .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("x"));
    let builds = std::sync::Arc::new(std::sync::Mutex::new(0usize));
    frame(&mut composer, &value, &builds);
    assert_eq!(*builds.lock().unwrap(), 1);
    frame(&mut composer, &value, &builds);
    assert_eq!(
        *builds.lock().unwrap(),
        1,
        "an unchanged field rebuilt its label, so the container group did not Skip"
    );
}

/// The caret is state the container body composes; moving it has to re-enter the group even though
/// the text did not change.
#[test]
fn moving_the_caret_reenters_the_container() {
    fn frame(
        composer: &mut Composer,
        value: &State<TextFieldValue>,
        counter: &std::sync::Arc<std::sync::Mutex<usize>>,
    ) {
        let value = value.clone();
        let counter = counter.clone();
        composer.compose(|ctx| {
            TextField::new(value)
                .filled()
                .label(move |ctx| {
                    *counter.lock().unwrap() += 1;
                    crate::components::Text::new("Label").build(ctx);
                })
                .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("abc"));
    let builds = std::sync::Arc::new(std::sync::Mutex::new(0usize));
    fn caret(composer: &mut Composer) -> usize {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let input = nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input)
                })
            })
            .expect("the input slot is a child of the container");
        nodes[input].cursor_index.get()
    }
    frame(&mut composer, &value, &builds);
    assert_ne!(caret(&mut composer), 1);
    value.update(|v| v.selection = 1..1);
    frame(&mut composer, &value, &builds);
    assert_eq!(
        caret(&mut composer),
        1,
        "moving the caret must re-enter the container group, or the caret is frozen"
    );
}

/// Skip is only safe if everything the body reads is a parameter. The text lives on the input
/// LEAF's modifier inside the container group, not on the container's chain, so an edit has to
/// force that group to Enter explicitly — otherwise the field keeps painting the old text.
#[test]
fn an_edit_still_reaches_the_painted_text() {
    fn painted_text(composer: &mut Composer) -> String {
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        let input = nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(|el| {
                    matches!(el, ModifierElement::TextFieldSlot { role } if *role == TextFieldSlotRole::Input)
                })
            })
            .expect("the input slot is a child of the container");
        nodes[input]
            .modifier
            .elements()
            .iter()
            .find_map(|el| match el {
                ModifierElement::TextContent { content, .. } => Some(content.clone()),
                _ => None,
            })
            .expect("the input leaf carries its text")
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new("a"));
    let mut frame = |composer: &mut Composer, value: &State<TextFieldValue>| {
        let value = value.clone();
        composer.compose(|ctx| {
            TextField::new(value).build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    };
    frame(&mut composer, &value);
    assert_eq!(painted_text(&mut composer), "a");
    value.set(TextFieldValue::new("ab"));
    frame(&mut composer, &value);
    assert_eq!(
        painted_text(&mut composer),
        "ab",
        "the edit has to reach the leaf, or Skip froze the painted text"
    );
}

/// The container's modifier chain must compare equal to itself. Without a `TextFieldVisual` arm in
/// `param_eq` the match fell through to `_ => false`, so a variant field's group could never Skip:
/// every parent recomposition rebuilt all its slots, and the `ctx.changed` list had nothing to stop.
#[test]
fn per_state_colors_resolve_in_compose_priority() {
    let theme = crate::theme::ThemeColors::light_from_seed(0x6750A4);
    let colors = TextFieldColors::filled_from_theme(&theme);
    assert_eq!(colors.text_color(true, false, false), colors.text);
    assert_eq!(colors.text_color(true, false, true), colors.focused_text);
    assert_eq!(colors.text_color(true, true, false), colors.error_text);
    assert_eq!(
        colors.text_color(true, true, true),
        colors.error_text,
        "error wins over focus"
    );
    assert_eq!(
        colors.text_color(false, true, true),
        colors.disabled_text,
        "disabled wins over error"
    );
    assert_eq!(colors.container_color(true, false, false), colors.container);
    assert_eq!(
        colors.container_color(true, false, true),
        colors.focused_container
    );
    assert_eq!(
        colors.container_color(true, true, false),
        colors.error_container
    );
    assert_eq!(
        colors.container_color(false, false, false),
        colors.disabled_container,
        "disabled wins over the rest"
    );
    assert_eq!(colors.label_color(true, false, true), colors.label_focused);
    assert_eq!(colors.error_text, theme.error);
    assert_eq!(colors.error_container, theme.error_container);
}

#[test]
fn the_container_fill_follows_the_error_and_disabled_state() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();

    let capture = |field: fn(TextField) -> TextField| {
        let mut composer = Composer::new();
        let value = State::new(TextFieldValue::new("a"));
        composer.compose(move |ctx| {
            field(TextField::new(value).filled()).build(ctx);
        });
        let root = composer.layout_root_idx().unwrap();
        composer.arena_nodes()[root]
            .modifier
            .elements()
            .iter()
            .find_map(|el| match el {
                ModifierElement::TextFieldVisual {
                    colors,
                    container_color,
                    ..
                } => Some((
                    colors.error_container,
                    colors.disabled_container,
                    *container_color,
                )),
                _ => None,
            })
            .expect("the container visual")
    };

    let (error_role, _, error_resolved) = capture(|field| field.is_error(true));
    assert_eq!(
        error_resolved, error_role,
        "the error state paints the error container fill"
    );
    let (_, disabled_role, disabled_resolved) = capture(|field| field.enabled(false));
    assert_eq!(
        disabled_resolved, disabled_role,
        "the disabled state paints the disabled container fill"
    );
}

#[test]
fn an_unchanged_container_chain_compares_equal() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let mut pair = None;
    composer.compose(|_ctx| {
        let theme = WiniaTheme::colors();
        let colors = TextFieldColors::filled_from_theme(&theme);
        // Remembered handles: cloning shares the state, which is what a rebuild sees.
        let indicator = State::new(colors.indicator_unfocused);
        let progress = State::new(0.0);
        let make = |cursor: crate::graphics::Color| {
            Modifier::new().text_field_visual(
                TextFieldVariant::Filled,
                crate::graphics::Shape::Rectangle,
                colors.clone(),
                colors.container_color(true, false, false),
                true,
                false,
                cursor,
                indicator.clone(),
                progress.clone(),
                None,
                None,
            )
        };
        pair = Some((
            make(colors.cursor),
            make(colors.cursor),
            make(colors.error_cursor),
        ));
    });
    let (same_a, same_b, other) = pair.unwrap();
    assert!(
        same_a.param_eq(&same_b),
        "an unchanged container chain must compare equal, or the field never Skips"
    );
    assert!(
        !same_a.param_eq(&other),
        "a different caret colour is a different parameter"
    );
}

/// The outlined floating label slides sideways while it rises: at rest it starts at the input text
/// (after the leading icon), at full float it reaches the border cutout at the container's content
/// start. Regression for a label that only animated y and jumped horizontally when focus changed.
#[test]
fn the_floating_label_slides_to_the_container_start() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    let value = State::new(TextFieldValue::new(""));
    let focus_src = crate::input::interaction::MutableInteractionSource::new();

    fn slot_x(
        composer: &mut Composer,
        value: &State<TextFieldValue>,
        focus: &crate::input::interaction::MutableInteractionSource,
        wanted: TextFieldSlotRole,
        variant: TextFieldVariant,
    ) -> f32 {
        let value = value.clone();
        let focus = focus.clone();
        composer.compose(|ctx| {
            let field = match variant {
                TextFieldVariant::Filled => TextField::new(value).filled(),
                TextFieldVariant::Outlined => TextField::new(value).outlined(),
            };
            field
                .leading_icon(|ctx| {
                    crate::components::Icon::new(crate::graphics::IconSource::svg_path(
                        "M12,4.5C7,4.5 2.73,7.61 1,12c1.73,4.39 6,7.5 11,7.5s9.27,-3.11 11,-7.5C21.27,7.61 17,4.5 12,4.5z",
                    ))
                    .build(ctx);
                })
                .interaction_source(focus)
                .label(|ctx| {
                    crate::components::Text::new("Amount").build(ctx);
                })
                .build(ctx);
        });
        composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
        let root = composer.layout_root_idx().unwrap();
        let nodes = composer.arena_nodes();
        nodes[root]
            .children
            .iter()
            .copied()
            .find(|&c| {
                nodes[c].modifier.elements().iter().any(
                    |el| matches!(el, ModifierElement::TextFieldSlot { role } if *role == wanted),
                )
            })
            .map(|c| nodes[c].position.x)
            .expect("the slot is a child of the container")
    }

    let variant = TextFieldVariant::Outlined;
    let rest_label_x = slot_x(
        &mut composer,
        &value,
        &focus_src,
        TextFieldSlotRole::Label,
        variant,
    );
    let input_x = slot_x(
        &mut composer,
        &value,
        &focus_src,
        TextFieldSlotRole::Input,
        variant,
    );
    assert!(
        rest_label_x > 0.0,
        "the resting label starts after the leading icon, got {rest_label_x}"
    );
    assert!(
        (rest_label_x - input_x).abs() < 0.01,
        "the resting label sits at the input text position: label {rest_label_x}, input {input_x}"
    );

    focus_src.emit_focus();
    let mut xs = Vec::new();
    for _ in 0..40 {
        xs.push(slot_x(
            &mut composer,
            &value,
            &focus_src,
            TextFieldSlotRole::Label,
            variant,
        ));
        std::thread::sleep(std::time::Duration::from_millis(8));
        crate::animation::update_animations();
    }
    let content_start_x = slot_x(
        &mut composer,
        &value,
        &focus_src,
        TextFieldSlotRole::Leading,
        variant,
    );
    let last = *xs.last().unwrap();
    assert!(
        (last - content_start_x).abs() < 0.01,
        "the fully floated label reaches the content start ({content_start_x}), got {last} (frames: {xs:?})"
    );
    assert!(
        xs.iter().any(|x| *x > 0.01 && *x < rest_label_x - 0.01),
        "the label should pass through intermediate x positions, got {xs:?}"
    );

    // Filled keeps the label where the text starts: its floating band (8..24) overlaps a leading icon
    // centred at 16..40, so M3 only slides the outlined cutout.
    let filled_src = crate::input::interaction::MutableInteractionSource::new();
    let mut filled_composer = Composer::new();
    let filled_rest = slot_x(
        &mut filled_composer,
        &value,
        &filled_src,
        TextFieldSlotRole::Label,
        TextFieldVariant::Filled,
    );
    filled_src.emit_focus();
    let mut filled_last = filled_rest;
    for _ in 0..40 {
        filled_last = slot_x(
            &mut filled_composer,
            &value,
            &filled_src,
            TextFieldSlotRole::Label,
            TextFieldVariant::Filled,
        );
        std::thread::sleep(std::time::Duration::from_millis(8));
        crate::animation::update_animations();
    }
    assert!(
        (filled_last - filled_rest).abs() < 0.01,
        "the filled label never moves sideways: was {filled_rest}, ended {filled_last}"
    );
}

/// `label_position(Inside)` keeps the minimized outline label below the container's top edge: the
/// pass only cuts the border while the label's y is above it, so the outline stays continuous.
/// Attached (the default) still straddles the border and slides to the content start.
#[test]
fn inside_label_position_does_not_cut_the_outline() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();

    fn floated_geometry(
        position: TextFieldLabelPosition,
        padding: Option<(f32, f32, f32, f32)>,
    ) -> (f32, f32, f32) {
        let mut composer = Composer::new();
        let value = State::new(TextFieldValue::new(""));
        let focus = crate::input::interaction::MutableInteractionSource::new();
        let read = |composer: &mut Composer| {
            let value = value.clone();
            let focus = focus.clone();
            composer.compose(|ctx| {
                let mut field = TextField::new(value)
                    .outlined()
                    .label(|ctx| {
                        crate::components::Text::new("Amount").build(ctx);
                    })
                    .label_position(position)
                    .leading_icon(|ctx| {
                        crate::components::Icon::new(crate::graphics::IconSource::svg_path(
                            "M12,4.5C7,4.5 2.73,7.61 1,12c1.73,4.39 6,7.5 11,7.5s9.27,-3.11 11,-7.5C21.27,7.61 17,4.5 12,4.5z",
                        ))
                        .build(ctx);
                    });
                if let Some(padding) = padding {
                    field = field.content_padding(padding);
                }
                field.interaction_source(focus).build(ctx);
            });
            composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
            let root = composer.layout_root_idx().unwrap();
            let nodes = composer.arena_nodes();
            let find = |role| {
                nodes[root]
                    .children
                    .iter()
                    .copied()
                    .find(|&c| {
                        nodes[c].modifier.elements().iter().any(|el| {
                            matches!(el, ModifierElement::TextFieldSlot { role: r } if *r == role)
                        })
                    })
                    .expect("slot is a direct child")
            };
            let label = find(TextFieldSlotRole::Label);
            let input = find(TextFieldSlotRole::Input);
            (
                nodes[label].position.x,
                nodes[label].position.y,
                nodes[input].position.x,
            )
        };

        let mut geometry = read(&mut composer);
        focus.emit_focus();
        for _ in 0..40 {
            geometry = read(&mut composer);
            std::thread::sleep(std::time::Duration::from_millis(8));
            crate::animation::update_animations();
        }
        geometry
    }

    let (attached_x, attached_y, _) = floated_geometry(TextFieldLabelPosition::attached(), None);
    let (inside_x, inside_y, input_x) = floated_geometry(TextFieldLabelPosition::inside(), None);
    assert!(
        attached_y < -0.5,
        "Attached floats the label above the container top (the cutout), got {attached_y}"
    );
    assert!(
        inside_y >= -0.01,
        "Inside keeps the label top at/inside the container edge, got {inside_y}"
    );
    assert!(
        (inside_x - input_x).abs() < 0.01,
        "Inside does not slide to the cutout: label {inside_x}, input {input_x}"
    );
    assert!(
        attached_x < inside_x - 1.0,
        "Attached slides to the content start: {attached_x} vs {inside_x}"
    );

    // The floating anchor is container-space: a custom top padding moves the text but must not
    // push the cutout label below the border (the old 8/16 constants were the default pad_top).
    let (_, padded_attached_y, _) = floated_geometry(
        TextFieldLabelPosition::attached(),
        Some((16.0, 30.0, 16.0, 16.0)),
    );
    assert!(
        padded_attached_y < -0.5,
        "with a 30px top content padding the attached label still straddles the border, got {padded_attached_y}"
    );

    // Minimized alignment moves the cutout label (and its border gap) within the text box.
    let (centered_attached_x, _, _) = floated_geometry(
        TextFieldLabelPosition::Attached {
            always_minimize: false,
            minimized_alignment: crate::layout::Alignment::Center,
            expanded_alignment: crate::layout::Alignment::Start,
        },
        None,
    );
    assert!(
        centered_attached_x > attached_x + 40.0,
        "center-minimized attached label leaves the content start: {centered_attached_x} vs {attached_x}"
    );
}

/// `keyboard_type` is stored API surface beside `ime_action` (no soft keyboard consumes it).
#[test]
fn keyboard_type_defaults_to_text_and_stores_the_choice() {
    let field = TextField::new(State::new(TextFieldValue::new("")));
    assert_eq!(field.keyboard_type, KeyboardType::Text, "Compose's default");
    let field = field.keyboard_type(KeyboardType::Password);
    assert_eq!(field.keyboard_type, KeyboardType::Password);
}
/// `Inside { is_always_minimized: true }` keeps the label floated (and the placeholder shown
/// alongside it) even unfocused-and-empty; the expanded/minimized alignments place the label
/// in the text box (Compose `TextFieldLabelPosition.Inside` parameters).
#[test]
fn inside_always_minimized_and_alignments() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    fn geometry(
        position: TextFieldLabelPosition,
        with_placeholder: bool,
        focused: bool,
    ) -> (f32, f32, f32, bool, f32) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        let value = State::new(TextFieldValue::new(""));
        let focus = crate::input::interaction::MutableInteractionSource::new();
        fn read(
            composer: &mut Composer,
            value: &State<TextFieldValue>,
            focus: &crate::input::interaction::MutableInteractionSource,
            position: TextFieldLabelPosition,
            with_placeholder: bool,
        ) -> (f32, f32, f32, bool, f32) {
            let value = value.clone();
            let focus = focus.clone();
            composer.compose(|ctx| {
                let mut field = TextField::new(value)
                    .outlined()
                    .label_position(position)
                    .label(|ctx| {
                        crate::components::Text::new("Amount").build(ctx);
                    })
                    .interaction_source(focus);
                if with_placeholder {
                    field = field.placeholder(|ctx| {
                        crate::components::Text::new("Hint").build(ctx);
                    });
                }
                field.build(ctx);
            });
            composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
            let root = composer.layout_root_idx().unwrap();
            let nodes = composer.arena_nodes();
            let find = |role| {
                nodes[root]
                    .children
                    .iter()
                    .copied()
                    .find(|&c| {
                        nodes[c].modifier.elements().iter().any(|el| {
                            matches!(el, ModifierElement::TextFieldSlot { role: r } if *r == role)
                        })
                    })
            };
            let label = find(TextFieldSlotRole::Label).expect("label slot");
            let input = find(TextFieldSlotRole::Input).expect("input slot");
            (
                nodes[label].position.x,
                nodes[label].position.y,
                nodes[label].measured_size.width,
                find(TextFieldSlotRole::Placeholder).is_some(),
                nodes[input].position.x,
            )
        }
        let mut out = read(&mut composer, &value, &focus, position, with_placeholder);
        if focused {
            focus.emit_focus();
            for _ in 0..40 {
                out = read(&mut composer, &value, &focus, position, with_placeholder);
                std::thread::sleep(std::time::Duration::from_millis(8));
                crate::animation::update_animations();
            }
        }
        out
    }

    // Default inside, unfocused+empty: the label is expanded (centred) and hides the placeholder.
    let (x, y, _w, ph, input_x) = geometry(TextFieldLabelPosition::inside(), true, false);
    assert!(!ph, "an expanded label hides the placeholder");
    assert!(y > 10.0, "the expanded label sits in the container middle, got y={y}");

    // Always minimized: floated at the top band, start-aligned at the input x, placeholder shown.
    let (ax, ay, _aw, aph, _) = geometry(
        TextFieldLabelPosition::Inside {
            is_always_minimized: true,
            minimized_alignment: crate::layout::Alignment::Start,
            expanded_alignment: crate::layout::Alignment::Start,
        },
        true,
        false,
    );
    assert!(aph, "always-minimized shows the placeholder alongside the label");
    assert!(ay < y - 5.0, "always-minimized floats to the top: {ay} vs expanded {y}");
    assert!((ax - input_x).abs() < 0.01, "minimized start-aligned at the input x: {ax} vs {input_x}");

    // Expanded alignment End: the label's right edge lands at the content end.
    let (ex, _ey, ew, _ph2, _) = geometry(
        TextFieldLabelPosition::Inside {
            is_always_minimized: false,
            minimized_alignment: crate::layout::Alignment::Start,
            expanded_alignment: crate::layout::Alignment::End,
        },
        false,
        false,
    );
    assert!(ex > x + 40.0, "End-aligned expanded label moves right: {ex} vs start {x}");
    assert!(ex + ew > 340.0, "End-aligned label ends near the content end: {ex} + {ew}");

    // Minimized alignment Center (focused): the floated label centers in the text box.
    let (fx, _fy, _fw, _ph3, finput_x) = geometry(
        TextFieldLabelPosition::Inside {
            is_always_minimized: false,
            minimized_alignment: crate::layout::Alignment::Center,
            expanded_alignment: crate::layout::Alignment::Start,
        },
        false,
        true,
    );
    assert!(fx > finput_x + 40.0, "centered minimized label leaves the input x: {fx} vs {finput_x}");
}

/// M3 keeps prefix/suffix hidden while the label occupies the input position (`$Amount` before the
/// fix); they appear once the label floats (non-empty content here).
#[test]
fn affixes_are_hidden_until_the_label_floats() {
    let empty = TextField::new(State::new(TextFieldValue::new("")))
        .label(|ctx| {
            crate::components::Text::new("Label").build(ctx);
        })
        .prefix(|ctx| {
            crate::components::Text::new("$").build(ctx);
        })
        .suffix(|ctx| {
            crate::components::Text::new("USD").build(ctx);
        });
    assert!(
        find_slot_modifier(empty, TextFieldSlotRole::Prefix).is_none(),
        "no prefix while the label sits in the input position"
    );
    let filled = TextField::new(State::new(TextFieldValue::new("12")))
        .label(|ctx| {
            crate::components::Text::new("Label").build(ctx);
        })
        .prefix(|ctx| {
            crate::components::Text::new("$").build(ctx);
        })
        .suffix(|ctx| {
            crate::components::Text::new("USD").build(ctx);
        });
    assert!(
        find_slot_modifier(filled, TextFieldSlotRole::Prefix).is_some(),
        "content floats the label, so the prefix appears"
    );
    assert!(
        find_slot_modifier(
            TextField::new(State::new(TextFieldValue::new("12"))).suffix(|ctx| {
                crate::components::Text::new("USD").build(ctx);
            }),
            TextFieldSlotRole::Suffix
        )
        .is_some(),
        "a field without a label always shows its suffix"
    );
}

/// The supporting strip sits BELOW the 56 dp container: the measured field is 56 + (4 + line), not
/// the old 100 (it added padding and the strip a second time).
#[test]
fn supporting_text_adds_one_strip_below_the_container() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        TextField::new(State::new(TextFieldValue::new("")))
            .supporting_text("support")
            .build(ctx);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
    let root = composer.layout_root_idx().unwrap();
    let h = composer.arena_nodes()[root].measured_size.height;
    assert!(
        (h - 76.0).abs() < 1.0,
        "56 container + 4 gap + one body_small line; measured {h}"
    );
}

/// A read-only field must not register the PREEDIT callback: the framework enables the IME from
/// its presence, and an IME commit used to edit the text anyway (`aXbc`). It does register the
/// commit channel, because that is how the caret moves (`MoveVisual`) and how a selection is set —
/// Compose keeps a read-only field focusable and selectable — while every text-changing arm is
/// refused inside the callback.
#[test]
fn a_read_only_field_registers_no_preedit_callback() {
    fn ime_callbacks(field: TextField) -> (bool, bool) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut composer = Composer::new();
        composer.compose(|ctx| {
            field.build(ctx);
        });
        let nodes = composer.arena_nodes();
        let preedit = nodes
            .iter()
            .any(|node| node.ime_callback.borrow().is_some());
        let commit = nodes
            .iter()
            .any(|node| node.ime_edit_callback.borrow().is_some());
        (preedit, commit)
    }
    let build = || TextField::new(State::new(TextFieldValue::new("abc")));
    assert_eq!(
        ime_callbacks(build().read_only(true)),
        (false, true),
        "read-only registers the movement channel but no preedit (which would enable the IME)"
    );
    assert_eq!(
        ime_callbacks(build()),
        (true, true),
        "an editable field still registers both, so the case above cannot pass by never registering"
    );
}

/// Drive a container KbEvent handler with a synthetic key (no app loop); returns whether a
/// handler consumed it.
fn fire_key(
    modifier: &Modifier,
    key: winit::keyboard::Key,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> bool {
    let ev = crate::input::KbEvent {
        key,
        event_type: crate::input::KbEventType::KeyDown,
        is_alt_pressed: alt,
        is_ctrl_pressed: ctrl,
        is_shift_pressed: shift,
        is_meta_pressed: false,
        repeat: false,
    };
    for el in modifier.elements() {
        if let ModifierElement::KbEvent {
            on_key: Some(h), ..
        } = el
            && h(&ev)
        {
            return true;
        }
    }
    false
}

/// Compose reports selection-only changes through `onValueChange`; a controlled field that owns the
/// selection outside the component must hear about Ctrl+A and the caret keys.
#[test]
fn a_selection_change_reaches_on_value_change() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let value = State::new(TextFieldValue {
        text: "hello".to_owned(),
        selection: 5..5,
        composing_range: None,
    });
    let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let mut composer = Composer::new();
    composer.compose(|ctx| {
        TextField::new(value.clone())
            .on_value_change(move |v| sink.lock().push(v.selection.clone()))
            .build(ctx);
    });
    let root = composer.layout_root_idx().unwrap();
    let modifier = composer.arena_nodes()[root].modifier.clone();
    assert!(
        fire_key(
            &modifier,
            winit::keyboard::Key::Character("a".into()),
            true,
            false,
            false
        ),
        "Ctrl+A is handled"
    );
    assert_eq!(value.get().selection, 0..5);
    assert!(
        fire_key(
            &modifier,
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::End),
            false,
            false,
            false
        ),
        "End is handled"
    );
    assert_eq!(value.get().selection, 5..5);
    assert_eq!(
        *seen.lock(),
        vec![0..5, 5..5],
        "each selection change is reported once"
    );
}
