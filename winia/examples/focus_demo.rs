//! Focus demo — Tab order, focus groups, `focusProperties`, and what `FocusState` reports.
//!
//! Three rows of focusable cells with a `focusRestorer` around them, plus a dialog: the restorer
//! brings focus back to the cell that had it when a screen returns, but never while a dialog owns the
//! keyboard. Every state change is printed, so the behaviour is visible in the log.
//!
//! Run with: `cargo run -p winia --example focus_demo --features debug-server`
//! Drive it without the mouse: `echo 'move next' | ./focus_demo`.

use letclone::clone;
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
                .size(560.0, 400.0)
                .title("Focus demo")
                .build(ctx, |ctx| {
                    let open = ctx.remember(|| State::new(false)).get();
                    Column::new()
                        .spacing(12.0)
                        .modifier(Modifier::new().padding(16.0).focus_restorer())
                        .build(ctx, |ctx| {
                            group_row(ctx, &["A1", "A2", "A3"]);
                            group_row(ctx, &["B1", "B2", "B3"]);
                            group_row(ctx, &["C1", "C2", "C3"]);
                            Button::new()
                                .on_click({
                                    clone!(open);
                                    move || {
                                        println!("[demo] dialog opened");
                                        open.set(true)
                                    }
                                })
                                .build(ctx, |ctx| {
                                    Text::new("Open dialog").build(ctx);
                                });
                        });

                    // Composed every frame (the overlay is released by recording `active = false`).
                    let close = {
                        clone!(open);
                        std::sync::Arc::new(move || {
                            println!("[demo] dialog closed");
                            open.set(false)
                        }) as std::sync::Arc<dyn Fn() + Send + Sync>
                    };
                    let close_for_request = close.clone();
                    let close_for_button = close.clone();
                    AlertDialog::new(open.get())
                        .dismiss_on_back_press(true)
                        .on_dismiss_request(move || close_for_request())
                        .title(|ctx| {
                            Text::new("Focus is in the dialog").build(ctx);
                        })
                        .text(|ctx| {
                            Text::new("The page behind must not take focus back while this is up.")
                                .build(ctx);
                        })
                        .confirm_button(move |ctx| {
                            let close = close_for_button.clone();
                            Button::new()
                                .on_click(move || close())
                                .build(ctx, |ctx| {
                                    Text::new("Close").build(ctx);
                                });
                        })
                        .build(ctx);
                });
        });
    });
}
