//! S-1 (drag past the text) and S-3 (horizontal cross-container drag), through the real pointer path.

use super::PerWindow;
use crate::components::selection_container::SelectionContainer;
use crate::layout::Constraints;
use crate::layout::components::{Column, Row};
use crate::modifier::Modifier;
use crate::runtime::state::State;
use crate::text::selection::SelectionRegistrar;
use crate::theme::ThemeColors;
use std::sync::{Arc, Mutex};

type RegSlot = Arc<Mutex<Option<SelectionRegistrar>>>;

fn press(pw: &mut PerWindow, at: (f32, f32)) -> bool {
    super::pointer::handle_pointer_down(
        pw,
        at,
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Primary,
        },
        &winit::keyboard::ModifiersState::empty(),
        true,
    )
}
fn drag(pw: &mut PerWindow, to: (f32, f32)) -> bool {
    super::pointer::handle_pointer_move(
        pw,
        to,
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Primary,
        },
        &winit::keyboard::ModifiersState::empty(),
    )
}

/// Keep the multi-click window fresh between presses.
///
/// The window is 300 ms of real time, and the suite runs under load: a test thread that gets
/// descheduled between the two presses would turn the second click of a double click into a fresh
/// single click and fail for no reason. Only the clock is refreshed — the position and the count stay
/// whatever the press recorded, so the rules under test (slop, wrap-around) are unchanged.
fn refresh_click_clock(pw: &mut PerWindow, at: (f32, f32), count: u8) {
    pw.input.selection_click = Some((std::time::Instant::now(), at, count));
}

/// One container, 300x200, holding a single 300-wide line of text at the top.
fn container_with_padding_below(text: &'static str) -> (PerWindow, RegSlot) {
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 400.0, ThemeColors::default_light());
    let reg: RegSlot = Default::default();
    let reg_in = reg.clone();
    pw.content = Box::new(move |ctx| {
        let r = reg_in.clone();
        SelectionContainer::new()
            .modifier(Modifier::new().size(300.0, 200.0))
            .build(ctx, move |ctx| {
                *r.lock().unwrap() =
                    Some(crate::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                crate::components::Text::new(text)
                    .modifier(Modifier::new().width(300.0))
                    .build(ctx);
            });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    (pw, reg)
}

/// S-1: pressing inside the text and dragging BELOW it (into the container's own padding) has to
/// select through the end of the text. It used to freeze: the move block only ran when the node
/// under the pointer had a paragraph, and padding has none.
#[test]
fn dragging_below_the_text_selects_through_its_end() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    let total = r.total_text_len();

    assert!(press(&mut pw, (8.0, 10.0)), "the press lands in the text");
    assert!(drag(&mut pw, (8.0, 10.0)), "a move inside the text selects");
    let inside = r.build_selection().map(|s| (s.start(), s.end()));
    assert!(
        drag(&mut pw, (200.0, 120.0)),
        "a move into the padding still selects"
    );
    let past = r.build_selection().map(|s| (s.start(), s.end()));

    assert!(
        past.is_some(),
        "dragging past the text keeps a selection ({inside:?} -> {past:?})"
    );
    assert_eq!(
        past.map(|(_, e)| e),
        Some(total),
        "it reaches the end of the text"
    );
}

/// Two containers side by side (a Row), each 200x60 with one text.
fn two_containers_in_a_row() -> (PerWindow, RegSlot, RegSlot) {
    let mut pw = PerWindow::new(Box::new(|_| {}), 600.0, 300.0, ThemeColors::default_light());
    let a: RegSlot = Default::default();
    let b: RegSlot = Default::default();
    let (a_in, b_in) = (a.clone(), b.clone());
    pw.content = Box::new(move |ctx| {
        let (a_body, b_body) = (a_in.clone(), b_in.clone());
        Row::new().build(ctx, move |ctx| {
            let an = a_body.clone();
            SelectionContainer::new()
                .modifier(Modifier::new().size(200.0, 60.0))
                .build(ctx, move |ctx| {
                    *an.lock().unwrap() =
                        Some(crate::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                    crate::components::Text::new("aaaa bbbb")
                        .modifier(Modifier::new().width(200.0))
                        .build(ctx);
                });
            let bn = b_body.clone();
            SelectionContainer::new()
                .modifier(Modifier::new().size(200.0, 60.0))
                .build(ctx, move |ctx| {
                    *bn.lock().unwrap() =
                        Some(crate::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                    crate::components::Text::new("cccc dddd")
                        .modifier(Modifier::new().width(200.0))
                        .build(ctx);
                });
        });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 600.0, 0.0, 300.0));
    (pw, a, b)
}

/// S-3: press inside B's text and drag LEFT into A — the anchor is B, so the selection has to reach
/// B's START. A y-only direction test answered "the end" for both directions.
#[test]
fn dragging_left_into_another_container_reaches_the_anchor_start() {
    let (mut pw, _a, b) = two_containers_in_a_row();
    let reg = b.lock().unwrap().clone().expect("B registered");

    // B occupies x 200..400; its text runs along the top.
    assert!(press(&mut pw, (208.0, 10.0)), "the press lands in B's text");
    assert!(
        drag(&mut pw, (100.0, 10.0)),
        "dragging left into A updates the selection"
    );
    let sel = reg.build_selection().map(|s| (s.start(), s.end()));
    // Published ordered (anchor, active): the anchor stays at the press (1), the active
    // end dragged to B's start (0).
    assert_eq!(
        sel,
        Some((1, 0)),
        "leftward drag reaches B's start, not its end"
    );
}

/// The same press dragged RIGHT (into the empty area beside or past B) reaches B's END.
#[test]
fn dragging_right_reaches_the_anchor_end() {
    let (mut pw, _a, b) = two_containers_in_a_row();
    let reg = b.lock().unwrap().clone().expect("B registered");
    assert!(press(&mut pw, (208.0, 10.0)));
    assert!(drag(&mut pw, (390.0, 10.0)));
    let sel = reg.build_selection().map(|s| (s.start(), s.end()));
    assert_eq!(sel.map(|(_, e)| e), Some(reg.total_text_len()));
}

/// M-2 through the real pointer path: a drag has to reach a bound `SelectionState`, not only the
/// registrar's own callback.
#[test]
fn a_drag_publishes_into_a_bound_selection_state() {
    use crate::components::selection_container::SelectionState;
    use std::sync::Arc;

    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 300.0, ThemeColors::default_light());
    let state = SelectionState::new();
    let state_in = state.clone();
    pw.content = Box::new(move |ctx| {
        SelectionContainer::new()
            .state(state_in.clone())
            .modifier(Modifier::new().size(300.0, 200.0))
            .build(ctx, |ctx| {
                crate::components::Text::new("aaaa bbbb")
                    .modifier(Modifier::new().width(300.0))
                    .build(ctx);
            });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));

    assert!(
        state.selection().is_none(),
        "nothing selected before the drag"
    );
    assert!(press(&mut pw, (8.0, 10.0)), "the press lands in the text");
    assert!(drag(&mut pw, (60.0, 10.0)), "the move selects");

    // The registrar is read straight out of the arena rather than captured in the closure: the
    // point of this test is the pointer path, not the registration.
    let reg = {
        let nodes = pw.composer.arena_nodes();
        let mut found = None;
        for n in nodes.iter() {
            if let Some(r) = n.registrar.borrow().as_ref() {
                found = Some(r.clone());
            }
        }
        found.expect("the text registered")
    };
    reg.fire_on_change(); // what a pointer release does
    let published = state.selected_text();
    assert!(published.is_some(), "the state saw the drag: {published:?}");
    assert!(
        published.unwrap_or_default().starts_with('a'),
        "and it is the dragged text"
    );
}

/// A click places the caret; the release then fires `on_change` on the field's registrar. That
/// callback used to arrive as an EMPTY selection (the press cleared the registrar), and the field
/// wrote 0..0 back over the caret — the visible "caret jumps to the start" bug.
#[test]
fn a_click_keeps_the_caret_after_the_release_fires() {
    let (mut pw, value) = text_field_with("aaaa bbbb");
    assert!(press(&mut pw, (65.0, 25.0)));
    assert_eq!(value.get().selection, 7..7, "the press placed the caret");
    let reg = {
        let nodes = pw.composer.arena_nodes();
        nodes
            .iter()
            .find_map(|n| n.registrar.borrow().as_ref().cloned())
            .expect("the field registered a selection")
    };
    // What the pointer release does.
    reg.fire_on_change();
    assert_eq!(
        value.get().selection,
        7..7,
        "a release must not collapse the caret back to 0"
    );
}
fn text_field_with(
    text: &str,
) -> (
    PerWindow,
    State<crate::components::text_field::TextFieldValue>,
) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 400.0, ThemeColors::default_light());
    let value = State::new(crate::components::text_field::TextFieldValue::new(text));
    let value_in = value.clone();
    pw.content = Box::new(move |ctx| {
        crate::components::TextField::new(value_in.clone())
            .no_container()
            .modifier(Modifier::new().width(300.0))
            .build(ctx);
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    (pw, value)
}

fn narrow_text_field_with(
    text: &str,
    width: f32,
) -> (
    PerWindow,
    State<crate::components::text_field::TextFieldValue>,
) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 400.0, ThemeColors::default_light());
    let value = State::new(crate::components::text_field::TextFieldValue::new(text));
    let value_in = value.clone();
    pw.content = Box::new(move |ctx| {
        crate::components::TextField::new(value_in.clone())
            .no_container()
            .modifier(Modifier::new().width(width))
            .build(ctx);
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    focus_input(&mut pw);
    (pw, value)
}

/// Focus the container and mark the input leaf display-focused, then rebuild so the leaf reflects it.
fn focus_input(pw: &mut PerWindow) {
    let root = pw.composer.layout_root_idx().expect("root");
    let id = pw.composer.arena_nodes()[root].id;
    assert!(pw.focus_by_node_id(id), "the field container is focusable");
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    let nodes = pw.composer.arena_nodes();
    let leaf = nodes
        .iter()
        .find(|n| {
            n.modifier
                .elements()
                .iter()
                .any(|el| matches!(el, crate::modifier::ModifierElement::TextContent { .. }))
        })
        .expect("the input leaf");
    leaf.display_focused.set(true);
}

fn shift_press(pw: &mut PerWindow, at: (f32, f32)) -> bool {
    super::pointer::handle_pointer_down(
        pw,
        at,
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Primary,
        },
        &winit::keyboard::ModifiersState::SHIFT,
        true,
    )
}

/// Double click on a field selects the word: the registrar adjustment alone was erased by the

/// cursor callback, which collapsed the value back to a caret.
#[test]
fn a_double_click_selects_the_word_in_a_text_field() {
    let (mut pw, value) = text_field_with("aaaa bbbb");
    assert!(
        press(&mut pw, (65.0, 25.0)),
        "the press lands in the second word"
    );
    refresh_click_clock(&mut pw, (65.0, 25.0), 1);
    assert!(press(&mut pw, (65.0, 25.0)));
    let selection = value.get().selection.clone();
    assert_eq!(
        &value.get().text[selection.clone()],
        "bbbb",
        "the field's value carries the word selection: {selection:?}"
    );
}

/// Triple click selects the paragraph (the line, for a single-line value).
#[test]
fn a_triple_click_selects_the_line_in_a_text_field() {
    let (mut pw, value) = text_field_with("aaaa bbbb");
    assert!(press(&mut pw, (65.0, 25.0)));
    refresh_click_clock(&mut pw, (65.0, 25.0), 1);
    assert!(press(&mut pw, (65.0, 25.0)));
    refresh_click_clock(&mut pw, (65.0, 25.0), 2);
    assert!(press(&mut pw, (65.0, 25.0)));
    assert_eq!(value.get().selection, 0..9);
}

/// Shift+click extends from the existing caret instead of starting a new selection.
#[test]
fn shift_click_extends_the_selection_in_a_text_field() {
    let (mut pw, value) = text_field_with("aaaa bbbb");
    assert!(press(&mut pw, (65.0, 25.0)));
    assert!(shift_press(&mut pw, (20.0, 25.0)), "shift+press extends");
    let selection = value.get().selection.clone();
    // Stored ordered: the old caret (right) stays the anchor, the clicked offset (left)
    // becomes the active end, so the range reads reversed (anchor..active).
    assert!(
        selection.start >= 5,
        "keeps the old caret as the anchor: {selection:?}"
    );
    assert!(
        selection.end <= 1,
        "and reaches the clicked word: {selection:?}"
    );
    assert!(
        selection.start > selection.end,
        "stored reversed: {selection:?}"
    );
    assert!(value.get().text[selection.end..selection.start].starts_with("aaa"));
}
/// A right-to-left drag keeps its direction: the press point stays the anchor, and a later
/// Shift+click extends from that anchor instead of the range end.
#[test]
fn backward_drag_then_shift_click_extends_from_the_press_anchor() {
    let (mut pw, value) = text_field_with("aaaa bbbb cccc");
    assert!(press(&mut pw, (95.0, 25.0)), "press near the end");
    let anchor = value.get().selection.start;
    assert!(drag(&mut pw, (45.0, 25.0)), "drag leftwards");
    // The drag writes the registrar directly (the buffer catches up on recomposition):
    // the press point must be its anchor and the selection must read backward.
    let reg = {
        let nodes = pw.composer.arena_nodes();
        nodes
            .iter()
            .find_map(|n| n.registrar.borrow().as_ref().cloned())
            .expect("the field registered a selection")
    };
    assert_eq!(
        reg.selection_anchor().map(|(_, o)| o),
        Some(anchor),
        "the drag anchor is the press caret"
    );
    assert!(
        !reg.selection_is_forward(),
        "a leftward drag reads backward"
    );
    assert!(
        shift_press(&mut pw, (15.0, 25.0)),
        "shift+press further left extends"
    );
    let selection = value.get().selection.clone();
    assert_eq!(
        selection.start, anchor,
        "the press anchor is kept: {selection:?}"
    );
    assert!(
        selection.end < selection.start,
        "stored reversed: {selection:?}"
    );
    assert!(
        selection.end <= 3,
        "the active end reached the click: {selection:?}"
    );
}

/// The registrar stores anchor/active ordered: set_selection(anchor, active) keeps a
/// backward selection's direction, range queries still answer in document order, and
/// character extension moves the ACTIVE end only.
#[test]
fn registrar_keeps_anchor_and_active_ends() {
    let (_pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    r.set_selection(8, 2);
    assert_eq!(
        r.selection_anchor().map(|(_, o)| o),
        Some(8),
        "anchor is the first arg"
    );
    assert_eq!(
        r.selection_active().map(|(_, o)| o),
        Some(2),
        "active is the second arg"
    );
    assert!(
        !r.selection_is_forward(),
        "active before anchor reads backward"
    );
    let slot = r.selection_anchor().expect("anchor").0;
    assert_eq!(
        r.selected_range(slot),
        Some(2..8),
        "the span stays document-ordered"
    );
    let published = r.build_selection().expect("selection");
    assert_eq!(
        (published.start(), published.end()),
        (8, 2),
        "published ordered (anchor, active)"
    );
    assert!(
        published.is_reversed(),
        "a backward selection reads reversed"
    );
    assert_eq!(
        published.text(),
        "aa bbb",
        "stitched text stays document-ordered"
    );
    assert!(r.extend_selection_by_character(false), "extend backward");
    assert_eq!(
        r.selection_active().map(|(_, o)| o),
        Some(1),
        "the active end moved"
    );
    assert_eq!(
        r.selection_anchor().map(|(_, o)| o),
        Some(8),
        "the anchor did not"
    );
    r.set_selection(2, 8);
    assert!(
        r.selection_is_forward(),
        "the same span forward reads forward"
    );
}

// ── H3: a visual transformation must not mix editing and display offsets ──

fn password_field_with(
    text: &str,
) -> (
    PerWindow,
    State<crate::components::text_field::TextFieldValue>,
) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 400.0, ThemeColors::default_light());
    let value = State::new(crate::components::text_field::TextFieldValue::new(text));
    let value_in = value.clone();
    pw.content = Box::new(move |ctx| {
        crate::components::TextField::new(value_in.clone())
            .no_container()
            .visual_transformation(crate::text::transformation::PasswordTransformation::default())
            .modifier(Modifier::new().width(300.0))
            .build(ctx);
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    // Focus the container and rebuild once so the input leaf sees `focused` and marks itself
    // display-focused (the keyboard path only serves that node).
    let root = pw.composer.layout_root_idx().expect("root");
    let id = pw.composer.arena_nodes()[root].id;
    assert!(pw.focus_by_node_id(id), "the field container is focusable");
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    (pw, value)
}

fn arrow_right_event() -> crate::input::KbEvent {
    crate::input::KbEvent {
        key: winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowRight),
        event_type: crate::input::KbEventType::KeyDown,
        is_alt_pressed: false,
        is_ctrl_pressed: false,
        is_shift_pressed: false,
        is_meta_pressed: false,
        repeat: false,
    }
}

/// The paragraph is laid out from the masked text (each bullet is 3 bytes in UTF-8) while the
/// caret index is an editing byte offset. Feeding the editing offset to the display paragraph made
/// one Right press on `\"ab\"` jump straight to the end.
#[test]
fn a_password_field_steps_one_character_at_a_time() {
    let (mut pw, value) = password_field_with("ab");
    value.update(|v| v.selection = 0..0);
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    assert_eq!(value.get().selection, 0..0);
    // Focus the arena node AND mark the input leaf the way a focused build does; the app-level
    // navigation only serves the leaf that carries `display_focused`.
    {
        let nodes = pw.composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, crate::modifier::ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        leaf.display_focused.set(true);
    }
    assert!(
        super::dispatch_key_to_focus(&pw, &arrow_right_event()),
        "the field consumes the arrow"
    );
    assert_eq!(
        value.get().selection,
        1..1,
        "one Right moves one editing character, not to the end of the mask"
    );
}

// ── H2: a Shift move toward the opposite edge SHRINKS the selection ──

fn arrow_event(key: winit::keyboard::NamedKey, shift: bool) -> crate::input::KbEvent {
    crate::input::KbEvent {
        key: winit::keyboard::Key::Named(key),
        event_type: crate::input::KbEventType::KeyDown,
        is_alt_pressed: false,
        is_ctrl_pressed: false,
        is_shift_pressed: shift,
        is_meta_pressed: false,
        repeat: false,
    }
}

/// Shift+Right extends toward the end; a later Shift+Left must move that end back in, not be
/// swallowed by `min..max`.
#[test]
fn shift_arrows_shrink_a_selection_in_a_text_field() {
    let (mut pw, value) = text_field_with("abcdef");
    value.update(|v| v.selection = 0..0);
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 400.0));
    {
        let nodes = pw.composer.arena_nodes();
        let leaf = nodes
            .iter()
            .find(|n| {
                n.modifier
                    .elements()
                    .iter()
                    .any(|el| matches!(el, crate::modifier::ModifierElement::TextContent { .. }))
            })
            .expect("the input leaf");
        leaf.display_focused.set(true);
    }
    let root = pw.composer.layout_root_idx().expect("root");
    let id = pw.composer.arena_nodes()[root].id;
    assert!(pw.focus_by_node_id(id), "the field container is focusable");
    for _ in 0..3 {
        super::dispatch_key_to_focus(
            &pw,
            &arrow_event(winit::keyboard::NamedKey::ArrowRight, true),
        );
    }
    assert_eq!(value.get().selection, 0..3, "three Shift+Right extend to 3");
    super::dispatch_key_to_focus(
        &pw,
        &arrow_event(winit::keyboard::NamedKey::ArrowLeft, true),
    );
    assert_eq!(
        value.get().selection,
        0..2,
        "Shift+Left moves the end back in (min/max left it at 0..3)"
    );
}

/// Home/End mean the START/END of the laid-out line. The field's own handler only looks for `\n`,
/// so on a soft-wrapped multi-line value Home jumped to the paragraph start instead of the visual
/// line start.
#[test]
fn home_lands_on_the_visual_line_start() {
    let (pw, value) = narrow_text_field_with("aaaa bbbb cccc dddd", 60.0);
    value.update(|v| v.selection = v.text.len()..v.text.len());
    assert!(
        super::dispatch_key_to_focus(&pw, &arrow_event(winit::keyboard::NamedKey::Home, false)),
        "Home is consumed"
    );
    let caret = value.get().selection.start;
    assert!(
        caret > 0,
        "Home lands on the wrapped line's start, not the paragraph start: {caret}"
    );
    assert!(
        value.get().text[..caret].ends_with(' '),
        "the caret sits at the start of the last visual line: {caret}"
    );
}

// ── M-5: double click selects the word, triple click the line ──

/// Two presses inside the same word, close in time and place: the second one is a double click.
#[test]
fn a_double_click_selects_the_word_under_the_pointer() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");

    assert!(
        press(&mut pw, (60.0, 10.0)),
        "the press lands in the second word"
    );
    refresh_click_clock(&mut pw, (60.0, 10.0), 1);
    assert!(
        press(&mut pw, (60.0, 10.0)),
        "the second press of the double click"
    );

    assert_eq!(
        r.build_selection().map(|s| s.text().to_string()),
        Some("bbbb".to_string()),
        "a double click selects the whole word, not the two characters it covers"
    );
}

/// A third press turns it into a line selection.
#[test]
fn a_triple_click_selects_the_whole_line() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");

    assert!(press(&mut pw, (60.0, 10.0)));
    refresh_click_clock(&mut pw, (60.0, 10.0), 1);
    assert!(press(&mut pw, (60.0, 10.0)));
    refresh_click_clock(&mut pw, (60.0, 10.0), 2);
    assert!(press(&mut pw, (60.0, 10.0)));

    assert_eq!(
        r.build_selection().map(|s| s.text().to_string()),
        Some("aaaa bbbb".to_string()),
        "a triple click selects the paragraph (the line)"
    );
}

/// A second press further away is a new single click, not a double click: nothing is word-selected.
#[test]
fn a_second_press_elsewhere_is_not_a_double_click() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");

    assert!(press(&mut pw, (10.0, 10.0)));
    assert!(
        press(&mut pw, (90.0, 10.0)),
        "80 px away is outside the multi-click slop"
    );

    assert!(
        r.build_selection().is_none(),
        "a click elsewhere starts a new selection, so nothing is selected yet"
    );
}
/// S-8: a SECOND composer laying out must not touch this one's table.
///
/// The sweep that empties a container whose last text left used to be thread-wide, so any other
/// window — or an overlay layer — laying out with no selectable text emptied every container on the
/// thread. Measured before the fix: window A went from `total=11` to `total=0` and its selection from
/// `Some("hello world")` to `None`, from nothing but window B's layout.
#[test]
fn a_second_window_laying_out_keeps_the_first_windows_table() {
    let (_pw_a, reg_a) = container_with_padding_below("hello world");
    let r = reg_a.lock().unwrap().clone().expect("registered");
    r.set_selection(0, 11);

    let mut pw_b = PerWindow::new(Box::new(|_| {}), 300.0, 200.0, ThemeColors::default_light());
    pw_b.content = Box::new(|ctx| {
        crate::components::Text::new("plain").build(ctx);
    });
    let content = std::mem::replace(&mut pw_b.content, Box::new(|_| {}));
    pw_b.composer.recompose(|ctx| content(ctx));
    pw_b.content = content;
    pw_b.composer
        .layout(Constraints::new(0.0, 300.0, 0.0, 200.0));

    assert_eq!(r.total_text_len(), 11, "window A keeps its runs");
    assert_eq!(
        r.build_selection().map(|s| s.text().to_string()),
        Some("hello world".to_string()),
        "and its selection"
    );
}

/// S-9: a press in another window leaves this window's selection alone.
///
/// The press sweep was thread-wide too (measured before the fix: a press on window B's padding turned
/// window A's `Some("hello")` into `None`).
#[test]
fn a_press_in_another_window_keeps_this_windows_selection() {
    let (_pw_a, reg_a) = container_with_padding_below("hello world");
    let (mut pw_b, _reg_b) = container_with_padding_below("second");
    let r = reg_a.lock().unwrap().clone().expect("registered");
    r.set_selection(0, 5);

    assert!(
        press(&mut pw_b, (200.0, 200.0)),
        "the press lands on window B's padding"
    );

    assert_eq!(
        r.build_selection().map(|s| s.text().to_string()),
        Some("hello".to_string()),
        "window A's selection survives a press in window B"
    );
}

/// And the sweep still does its job inside the window it belongs to.
#[test]
fn a_press_in_the_same_window_still_ends_its_selection() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    r.set_selection(0, 4);
    assert!(r.build_selection().is_some());
    assert!(
        press(&mut pw, (200.0, 120.0)),
        "the press lands on the container's padding"
    );
    assert!(
        r.build_selection().is_none(),
        "a press inside the container still ends the selection"
    );
}
/// A container inside a container keeps its own table: the inner one must not steal the outer's
/// runs, and a text after the inner container belongs to the outer again.
#[test]
fn nested_containers_keep_their_own_tables() {
    let outer: Arc<Mutex<Option<SelectionRegistrar>>> = Default::default();
    let inner: Arc<Mutex<Option<SelectionRegistrar>>> = Default::default();
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 300.0, ThemeColors::default_light());
    let (o, i) = (outer.clone(), inner.clone());
    pw.content = Box::new(move |ctx| {
        let o = o.clone();
        let i = i.clone();
        SelectionContainer::new()
            .modifier(Modifier::new().size(300.0, 200.0))
            .build(ctx, move |ctx| {
                *o.lock().unwrap() =
                    Some(crate::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                crate::components::Text::new("aa").build(ctx);
                let i2 = i.clone();
                SelectionContainer::new()
                    .modifier(Modifier::new().size(200.0, 100.0))
                    .build(ctx, move |ctx| {
                        *i2.lock().unwrap() =
                            Some(crate::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                        crate::components::Text::new("bb").build(ctx);
                    });
                crate::components::Text::new("cc").build(ctx);
            });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    let o = outer.lock().unwrap().clone();
    let i = inner.lock().unwrap().clone();
    let (o, i) = (o.expect("outer registrar"), i.expect("inner registrar"));
    assert!(!o.is_same(&i), "two containers, two registrars");
    assert_eq!(
        o.selectable_texts(),
        vec!["aa".to_string(), "cc".to_string()],
        "the outer keeps its own runs"
    );
    assert_eq!(
        i.selectable_texts(),
        vec!["bb".to_string()],
        "the inner holds only its own"
    );
    assert_eq!(o.total_text_len(), 4);
    assert_eq!(i.total_text_len(), 2);
}

/// The container's group still Skips: M-1 hangs a `CopySelectionKey` on its modifier, and a modifier
/// that compares unequal to itself would re-enter the whole subtree on every frame.
#[test]
fn a_container_body_skips_a_frame_with_no_changes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let body = Arc::new(AtomicUsize::new(0));
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 300.0, ThemeColors::default_light());
    let b = body.clone();
    pw.content = Box::new(move |ctx| {
        let b = b.clone();
        SelectionContainer::new().build(ctx, move |ctx| {
            b.fetch_add(1, Ordering::SeqCst);
            crate::components::Text::new("hello").build(ctx);
        });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    for _ in 0..3 {
        pw.composer.recompose(|ctx| content(ctx));
        pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    }
    pw.content = content;
    assert_eq!(
        body.load(Ordering::SeqCst),
        1,
        "the body ran once, not once per frame"
    );
}
/// S-10: a `SelectionState` has to be released when its container leaves composition.
///
/// Compose does it in a `DisposableEffect` (`state.manager = null; state.selection = null`); without
/// the release the state stayed bound to a dead container, so handing it to the next one panicked
/// (measured: frame 3 of this test died with "A SelectionState can only be bound to one
/// SelectionContainer") and the stale selection kept being published.
#[test]
fn a_state_binds_again_after_its_container_leaves() {
    use crate::components::selection_container::SelectionState;
    use crate::runtime::state::State;
    let show = State::new(true);
    let state = SelectionState::new();
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 300.0, ThemeColors::default_light());
    let st = state.clone();
    let show_in = show.clone();
    pw.content = Box::new(move |ctx| {
        let st = st.clone();
        let show = show_in.clone();
        Column::new().build(ctx, move |ctx| {
            let st = st.clone();
            let visible = show.get();
            if visible {
                SelectionContainer::new()
                    .state(st)
                    .modifier(Modifier::new().size(200.0, 100.0))
                    .build(ctx, |ctx| {
                        crate::components::Text::new("aa").build(ctx);
                    });
            }
        });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    show.set(false);
    pw.composer.recompose(|ctx| content(ctx));
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    show.set(true);
    pw.composer.recompose(|ctx| content(ctx));
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    pw.content = content;
    assert!(
        state.selection().is_none(),
        "the state publishes nothing once its container is gone"
    );
}

/// S-12: a drag that leaves every node's box still extends the selection.
///
/// The move used to be dropped when the hit test found nothing (the pointer past the content, or out
/// of the window): the whole drag block sat behind `if let Some(&innermost) = path.last()`, so the
/// selection froze at its last value (measured: `3..6` while the pointer moved on to y=280). It now
/// falls back to the text the press anchored on, whose paragraph clamps the pointer — the same
/// fallback that already covered "drag past the end of the line" while still inside the container.
#[test]
fn dragging_out_of_every_node_still_extends_the_selection() {
    let (mut pw, a, _b) = two_containers_in_a_row();
    let r = a.lock().unwrap().clone().expect("A registered");
    let total = r.total_text_len();

    assert!(press(&mut pw, (20.0, 10.0)), "the press lands in A's text");
    assert!(
        drag(&mut pw, (40.0, 10.0)),
        "a move inside the text selects"
    );
    assert_eq!(
        r.build_selection().map(|s| (s.start(), s.end())),
        Some((3, 6))
    );

    // (380, 280) is below both containers and past the window content: no node contains it.
    assert!(
        drag(&mut pw, (380.0, 280.0)),
        "the move still belongs to the anchored text"
    );
    assert_eq!(
        r.build_selection().map(|s| (s.start(), s.end())),
        Some((3, total)),
        "dragging out of the tree reaches the end of the anchored run"
    );
}

/// Auto-scroll: a selection drag that rests in the container's bottom edge band keeps scrolling, and
/// the selection follows the content instead of stopping at the viewport.
///
/// Compose's `isSelectionAutoScrollEnabled`. Without it the pointer stops at the edge and the content
/// never moves, so a selection can never reach past the first screenful.
#[test]
fn dragging_at_the_edge_scrolls_and_the_selection_follows() {
    let text: String = (0..40)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut pw = PerWindow::new(Box::new(|_| {}), 400.0, 300.0, ThemeColors::default_light());
    let scroll = crate::modifier::ScrollState::new();
    let reg: RegSlot = Default::default();
    let reg_in = reg.clone();
    let scroll_in = scroll.clone();
    pw.content = Box::new(move |ctx| {
        // The content closure runs on every recomposition, so the handles are cloned per run
        // instead of being moved out of the captured values.
        let r = reg_in.clone();
        let scroll_run = scroll_in.clone();
        let text_run = text.clone();
        SelectionContainer::new()
            .modifier(Modifier::new().size(300.0, 100.0))
            .build(ctx, move |ctx| {
                *r.lock().unwrap() =
                    Some(crate::text::selection::LOCAL_SELECTION_REGISTRAR.current());
                Column::new()
                    .modifier(Modifier::new().fill_max_size().vertical_scroll(scroll_run))
                    .build(ctx, move |ctx| {
                        crate::components::Text::new(text_run)
                            .modifier(Modifier::new().width(300.0))
                            .build(ctx);
                    });
            });
    });
    let content = std::mem::replace(&mut pw.content, Box::new(|_| {}));
    pw.composer.recompose(|ctx| content(ctx));
    pw.content = content;
    pw.composer.layout(Constraints::new(0.0, 400.0, 0.0, 300.0));
    let reg = reg.lock().unwrap().clone().expect("registered");

    // Press on the first line, then hold the pointer against the container's bottom edge (y=95 of a
    // 100-tall viewport).
    assert!(press(&mut pw, (20.0, 10.0)), "the press lands in the text");
    assert!(drag(&mut pw, (20.0, 95.0)), "the move selects");
    pw.input.last_pos = Some((20.0, 95.0));
    let before = reg.build_selection().map(|s| s.end()).unwrap_or(0);

    // Frames: each tick scrolls by velocity*dt and re-runs the drag at the held position.
    let mut ticks = 0;
    for _ in 0..40 {
        pw.selection_autoscroll_tick();
        ticks += 1;
        std::thread::sleep(std::time::Duration::from_millis(16));
        if scroll.offset.get() > 200.0 {
            break;
        }
    }
    let offset = scroll.offset.get();
    let after = reg.build_selection().map(|s| s.end()).unwrap_or(0);
    assert!(
        offset > 1.0,
        "the container has to scroll ({ticks} ticks, offset {offset})"
    );
    assert!(
        after > before,
        "the selection follows the content: {before} -> {after} (offset {offset})"
    );
}
/// Keyboard selection needs a target: the press records which container it landed in, because a
/// selection container has no focused node of its own to route keys through.
#[test]
fn a_press_records_the_container_for_keyboard_keys() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");

    assert!(press(&mut pw, (8.0, 10.0)));
    let recorded = pw.input.last_selection_registrar.clone();
    assert!(
        recorded.as_ref().map(|x| x.is_same(&r)).unwrap_or(false),
        "the press has to name the container its keys belong to"
    );
}
/// The window key path: Ctrl+A after a press selects the whole container, and the change is
/// announced (the state, the caller's callback and the copy path all hang off `fire_on_change`).
#[test]
fn ctrl_a_through_the_window_key_path_selects_the_whole_container() {
    use crate::input::{KbEvent, KbEventType};
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_in = seen.clone();
    r.set_on_change(move |sel| seen_in.lock().unwrap().push(sel.text().to_string()));

    assert!(press(&mut pw, (8.0, 10.0)), "the press lands in the text");
    let ke = KbEvent {
        key: winit::keyboard::Key::Character("a".into()),
        event_type: KbEventType::KeyDown,
        is_alt_pressed: false,
        is_ctrl_pressed: true,
        is_shift_pressed: false,
        is_meta_pressed: false,
        repeat: false,
    };
    assert!(
        crate::app::app_state::try_selection_key(&mut pw, &ke),
        "Ctrl+A belongs to the container the press landed in"
    );
    assert_eq!(
        r.build_selection().map(|s| (s.start(), s.end())),
        Some((0, r.total_text_len())),
        "everything is selected"
    );
    assert_eq!(
        seen.lock().unwrap().last().map(|s| s.as_str()),
        Some("aaaa bbbb"),
        "the change was announced"
    );
}
/// A collapsed selection is a caret: no grab dots, which is what every text field used to show at
/// rest (`TextField` re-registers its collapsed selection each composition).
#[test]
fn a_collapsed_selection_has_no_handles() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    assert!(press(&mut pw, (8.0, 10.0)), "the press lands in the text");
    let points = {
        let nodes = pw.composer.arena_nodes();
        let root = pw.composer.layout_root_idx().expect("root");
        crate::layout::selection_handles::selection_handle_points(nodes, root, &r)
    };
    assert!(points.is_none(), "a caret has nothing to grab: {points:?}");
    r.set_selection(0, 4);
    let points = {
        let nodes = pw.composer.arena_nodes();
        let root = pw.composer.layout_root_idx().expect("root");
        crate::layout::selection_handles::selection_handle_points(nodes, root, &r)
    };
    assert!(points.is_some(), "a real range still has both ends");
}

/// M-3: the two ends of a selection have grab points, and a press on one drags THAT end.
#[test]
fn a_handle_drag_adjusts_that_end() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");

    // A real press first: it is what records the container the handles belong to.
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)), "a drag makes a selection");
    r.set_selection(0, 4);

    let points = {
        let nodes = pw.composer.arena_nodes();
        let root = pw.composer.layout_root_idx().expect("root");
        crate::layout::selection_handles::selection_handle_points(nodes, root, &r).expect("handles")
    };
    assert!(
        points[1].x > points[0].x,
        "the end handle sits to the right: {points:?}"
    );

    // Press exactly on the end handle's bulb centre and drag past the first word.
    let grab_r = crate::render::HANDLE_GRAB_RADIUS;
    let grab = (
        points[1].x + if points[1].is_left { -grab_r } else { grab_r },
        points[1].y + grab_r,
    );
    assert!(press(&mut pw, grab), "the press lands on the handle");
    assert!(drag(&mut pw, (200.0, 10.0)), "the move drags the end");

    let sel = r.build_selection().map(|s| (s.start(), s.end()));
    assert_eq!(
        sel.map(|(start, _)| start),
        Some(0),
        "the OTHER end stays put: {sel:?}"
    );
    assert!(
        sel.map(|(_, end)| end).unwrap_or(0) > 4,
        "the grabbed end follows the pointer: {sel:?}"
    );
}

/// Without a selection there is nothing to grab.
#[test]
fn no_handles_without_a_selection() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    assert!(press(&mut pw, (8.0, 10.0)));
    let nodes = pw.composer.arena_nodes();
    let root = pw.composer.layout_root_idx().expect("root");
    assert!(
        crate::layout::selection_handles::selection_handle_points(nodes, root, &r).is_none(),
        "a click with no drag has no selection, so no handles"
    );
}

/// M-4: a secondary press over a selection opens the container's menu (Copy / Select all).
#[test]
fn a_secondary_press_opens_the_context_menu() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)), "a drag makes a selection");
    let before = r.build_selection().map(|s| s.text().to_string());
    assert!(before.is_some(), "the drag made a selection");

    let secondary = crate::input::PointerKind::Mouse {
        button: crate::input::PointerButton::Secondary,
    };
    assert!(
        super::pointer::handle_pointer_down(
            &mut pw,
            (20.0, 10.0),
            secondary,
            &winit::keyboard::ModifiersState::empty(),
            true
        ),
        "the secondary press is answered by the menu"
    );
    assert_eq!(
        r.build_selection().map(|s| s.text().to_string()),
        before,
        "opening the menu leaves the selection alone"
    );

    // The menu is WINDOW state, not a popup: nothing to compose, nothing to sync.
    assert!(pw.input.selection_menu.is_some(), "the menu is open");
}
/// The point at the centre of menu `row` for an open menu.
fn menu_row_point(pw: &PerWindow, row: usize) -> (f32, f32) {
    let menu = pw.input.selection_menu.clone().expect("a menu is open");
    let (x, y, w, _h) = crate::render::selection_menu_rect(&menu, (pw.width, pw.height));
    (
        x + w / 2.0,
        y + crate::render::SELECTION_MENU_PADDING
            + crate::render::SELECTION_MENU_ROW_HEIGHT * (row as f32 + 0.5),
    )
}

fn secondary_press(pw: &mut PerWindow, at: (f32, f32)) -> bool {
    super::pointer::handle_pointer_down(
        pw,
        at,
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Secondary,
        },
        &winit::keyboard::ModifiersState::empty(),
        true,
    )
}

/// The reported defect, as a test: after the menu is opened and dismissed, selection in that same
/// container has to work again. The popup-hosted versions both failed exactly here (measured: a drag
/// that selected `2..28` in the demo stopped selecting after one cycle).
#[test]
fn a_menu_cycle_leaves_selection_working() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");

    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)), "the first drag selects");
    assert!(r.build_selection().is_some());

    assert!(
        secondary_press(&mut pw, (20.0, 10.0)),
        "the secondary press opens the menu"
    );
    assert!(
        pw.input.selection_menu.is_some(),
        "the menu is window state"
    );

    // A press elsewhere dismisses it — and this press is an ordinary press again.
    assert!(
        press(&mut pw, (200.0, 150.0)),
        "the dismissing press is handled"
    );
    assert!(
        !pw.input
            .selection_menu
            .as_ref()
            .map(|m| m.is_open())
            .unwrap_or(false),
        "the menu is no longer interactive (it fades out from here)"
    );

    // ... and selection still works in the same container.
    assert!(
        press(&mut pw, (8.0, 10.0)),
        "a new press still finds the text"
    );
    assert!(drag(&mut pw, (40.0, 10.0)), "and dragging still selects");
    assert!(
        r.build_selection().is_some(),
        "the selection works after the menu cycle"
    );
}

/// The Copy row copies the selection and closes the menu.
#[test]
fn the_menu_copy_row_copies_the_selection() {
    let _ = crate::clipboard::take_pending();
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)));
    let selected = r
        .build_selection()
        .map(|s| s.text().to_string())
        .expect("a selection");

    assert!(secondary_press(&mut pw, (20.0, 10.0)));
    let at = menu_row_point(&pw, 0);
    assert!(press(&mut pw, at), "the press lands on the Copy row");
    assert_eq!(
        crate::clipboard::take_pending(),
        vec![selected.clone()],
        "the selection is on the clipboard"
    );
    assert!(
        !pw.input
            .selection_menu
            .as_ref()
            .map(|m| m.is_open())
            .unwrap_or(false),
        "a chosen row stops taking input at once…"
    );
    assert!(
        pw.input.selection_menu.is_some(),
        "…but the menu is still there to fade out"
    );
}

/// The second row selects everything in the container.
#[test]
fn the_menu_select_all_row_selects_everything() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)));

    assert!(secondary_press(&mut pw, (20.0, 10.0)));
    let at = menu_row_point(&pw, 1);
    assert!(press(&mut pw, at), "the press lands on the Select all row");
    assert_eq!(
        r.build_selection().map(|s| (s.start(), s.end())),
        Some((0, r.total_text_len())),
        "the whole container is selected"
    );
}
/// The menu animates in and out: state the frame path and the renderer read.
#[test]
fn the_menu_animates_in_and_out() {
    use crate::app::gesture::SelectionMenu;
    let (mut pw, _reg) = container_with_padding_below("aaaa bbbb");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)));
    assert!(secondary_press(&mut pw, (20.0, 10.0)));

    let opened = std::time::Instant::now();
    let menu = pw.input.selection_menu.as_ref().expect("open");
    assert!(menu.is_open(), "a fresh menu is interactive");
    assert!(menu.progress(opened) < 1.0, "and still growing");

    // After the open duration the animation is settled.
    std::thread::sleep(std::time::Duration::from_millis(
        SelectionMenu::OPEN_MS as u64 + 30,
    ));
    let settled = std::time::Instant::now();
    let menu = pw.input.selection_menu.as_ref().expect("open");
    assert!(menu.progress(settled) > 0.99, "settled after OPEN_MS");
    assert!(!menu.is_animating(settled), "no more frames needed");

    // Dismissing starts the fade-out: not interactive, but still animating for a moment.
    assert!(press(&mut pw, (200.0, 150.0)));
    let closing = pw
        .input
        .selection_menu
        .as_ref()
        .expect("still drawn while it fades");
    assert!(!closing.is_open(), "a closing menu takes no input");
    assert!(
        closing.is_animating(std::time::Instant::now()),
        "and asks for frames"
    );
    std::thread::sleep(std::time::Duration::from_millis(
        SelectionMenu::CLOSE_MS as u64 + 30,
    ));
    assert!(
        !closing.is_animating(std::time::Instant::now()),
        "the fade finished"
    );
}
/// Escape closes an open menu and leaves the selection alone (Compose closes the menu first).
#[test]
fn escape_closes_the_menu_and_keeps_the_selection() {
    let (mut pw, reg) = container_with_padding_below("aaaa bbbb");
    let r = reg.lock().unwrap().clone().expect("registered");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)));
    let before = r.build_selection().map(|s| s.text().to_string());
    assert!(secondary_press(&mut pw, (20.0, 10.0)));
    assert!(
        pw.input
            .selection_menu
            .as_ref()
            .map(|m| m.is_open())
            .unwrap_or(false)
    );

    assert!(
        super::pointer::begin_closing_selection_menu(&mut pw),
        "Escape takes the menu"
    );
    assert!(
        !pw.input
            .selection_menu
            .as_ref()
            .map(|m| m.is_open())
            .unwrap_or(false),
        "the menu is closing"
    );
    assert_eq!(
        r.build_selection().map(|s| s.text().to_string()),
        before,
        "the selection survives"
    );
    // Nothing left to close.
    assert!(!super::pointer::begin_closing_selection_menu(&mut pw));
}

/// The menu's rows follow the pointer.
#[test]
fn a_move_over_the_menu_marks_the_row() {
    let (mut pw, _reg) = container_with_padding_below("aaaa bbbb");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)));
    assert!(secondary_press(&mut pw, (20.0, 10.0)));
    let row0 = menu_row_point(&pw, 0);
    let row1 = menu_row_point(&pw, 1);

    let modifiers = winit::keyboard::ModifiersState::empty();
    super::pointer::handle_pointer_move(
        &mut pw,
        row0,
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Primary,
        },
        &modifiers,
    );
    assert_eq!(
        pw.input.selection_menu.as_ref().and_then(|m| m.hovered),
        Some(0),
        "row 0 is hovered"
    );
    super::pointer::handle_pointer_move(
        &mut pw,
        row1,
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Primary,
        },
        &modifiers,
    );
    assert_eq!(
        pw.input.selection_menu.as_ref().and_then(|m| m.hovered),
        Some(1),
        "row 1 is hovered"
    );
    super::pointer::handle_pointer_move(
        &mut pw,
        (5.0, 250.0),
        crate::input::PointerKind::Mouse {
            button: crate::input::PointerButton::Primary,
        },
        &modifiers,
    );
    assert_eq!(
        pw.input.selection_menu.as_ref().and_then(|m| m.hovered),
        None,
        "and nothing outside"
    );
}
/// The menu opens with the row under the press point already highlighted.
#[test]
fn the_menu_opens_with_the_pressed_row_highlighted() {
    let (mut pw, _reg) = container_with_padding_below("aaaa bbbb");
    assert!(press(&mut pw, (8.0, 10.0)));
    assert!(drag(&mut pw, (30.0, 10.0)));
    assert!(secondary_press(&mut pw, (20.0, 10.0)));
    assert_eq!(
        pw.input.selection_menu.as_ref().and_then(|m| m.hovered),
        Some(0),
        "the press point sits in the first row of the menu it opens"
    );
}
