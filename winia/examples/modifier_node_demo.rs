//! Modifier-node demo — a custom draw node that reports its own lifecycle.
//!
//! The panel's border is not a framework element: it is a `DrawNode` this demo implements. Toggling
//! the button adds and removes it from the modifier chain, so `attach` / `detach` appear once per
//! toggle and NOT once per frame — that is what the lifecycle guarantees.
//!
//! Run with: `cargo run -p winia --example modifier_node_demo --features debug-server`

use letclone::clone;
use winia::modifier::DrawNode;
use winia::prelude::*;

/// Paints a 3 px outline and prints when it is attached, updated or detached.
#[derive(Debug)]
struct BorderNode {
    label: &'static str,
}

impl DrawNode for BorderNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        let mut paint = skia_safe::Paint::default();
        paint.set_anti_alias(true);
        paint.set_style(skia_safe::paint::Style::Stroke);
        paint.set_stroke_width(3.0);
        paint.set_color(skia_safe::Color::from_argb(255, 140, 110, 255));
        canvas.draw_rect(rect, &paint);
    }

    fn node_key(&self) -> String {
        format!("border:{}", self.label)
    }

    fn on_attach(&self) {
        println!("[node] attach {}", self.label);
    }

    fn on_update(&self) {
        println!("[node] update {}", self.label);
    }

    fn on_detach(&self) {
        println!("[node] detach {}", self.label);
    }
}

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(420.0, 260.0)
                .title("Modifier node demo")
                .build(ctx, |ctx| {
                    let outlined = ctx.remember(|| State::new(true)).get();
                    Column::new()
                        .spacing(16.0)
                        .modifier(Modifier::new().padding(24.0))
                        .build(ctx, |ctx| {
                            let mut panel = Modifier::new().width(320.0).height(120.0).background(
                                Color::from_argb(255, 40, 40, 48),
                                Shape::rounded(12.0),
                            );
                            if outlined.get() {
                                panel = panel.draw_node(BorderNode { label: "panel" });
                            }
                            Row::new().modifier(panel).build(ctx, |ctx| {
                                Text::new("A custom draw node").build(ctx);
                            });

                            Button::new()
                                .on_click({
                                    clone!(outlined);
                                    move || outlined.set(!outlined.get())
                                })
                                .build(ctx, |ctx| {
                                    Text::new(if outlined.get() {
                                        "Remove the node"
                                    } else {
                                        "Add the node"
                                    })
                                    .build(ctx);
                                });
                        });
                });
        });
    });
}
