//! Focus demo — Tab order, focus groups, `focusProperties`, and what `FocusState` reports.
//!
//! Three rows of focusable cells. Tab walks the document order and re-enters a row at the child that
//! had focus (`focusGroup`); every state change is printed, so `has_focus` shows up for a container
//! whose child holds the focus.
//!
//! Run with: `cargo run -p winia --example focus_demo --features debug-server`
//! Drive it without the mouse: `echo 'move next' | ./focus_demo`.

use winia::focus::FocusState;
use winia::prelude::*;

/// A focusable cell that paints a ring while focused and prints every state change.
#[composable]
fn cell(ctx: &mut ComposeCtx, label: &'static str) {
    let state = ctx.remember(|| State::new(FocusState::default())).get();
    let focused = state.get().is_focused;
    let fill = if focused {
        Color::from_argb(255, 120, 110, 255)
    } else {
        Color::from_argb(255, 58, 58, 68)
    };
    Row::new()
        .modifier(
            Modifier::new()
                .width(96.0)
                .height(40.0)
                .padding(8.0)
                .background(fill, Shape::rounded(6.0))
                .focusable()
                .on_focus_changed(move |focus_state| {
                    println!("[focus] {label}: {focus_state:?}");
                    state.set(focus_state);
                }),
        )
        .build(ctx, |ctx| {
            Text::new(label).build(ctx);
        });
}

#[composable]
fn group_row(ctx: &mut ComposeCtx, cells: &[&'static str]) {
    Row::new()
        .spacing(8.0)
        .modifier(Modifier::new().focus_group().padding(4.0))
        .build(ctx, |ctx| {
            for label in cells {
                cell(ctx, label);
            }
        });
}

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(520.0, 320.0)
                .title("Focus demo")
                .build(ctx, |ctx| {
                    Column::new()
                        .spacing(12.0)
                        .modifier(Modifier::new().padding(16.0))
                        .build(ctx, |ctx| {
                            group_row(ctx, &["A1", "A2", "A3"]);
                            group_row(ctx, &["B1", "B2", "B3"]);
                            group_row(ctx, &["C1", "C2", "C3"]);
                        });
                });
        });
    });
}
