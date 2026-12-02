//! Drag and drop demo — drag the chip onto the drop zone.
//!
//! The chip declares `drag_and_drop_source`; the zone declares `drag_and_drop_target` and paints
//! itself differently while a drag hovers it. The drag starts only after the pointer leaves the touch
//! slop, and the payload is opaque to the framework — the target is the only thing that reads it.
//!
//! Run with: `cargo run -p winia --example drag_and_drop_demo --features debug-server`
//! Drive it without the mouse: `d 60 50`, `m 300 50`, `u 300 50`.

use letclone::clone;
use winia::input::drag_and_drop::{DragAndDropEvent, DragAndDropTarget, DragAndDropTransferData};
use winia::prelude::*;

#[derive(Debug)]
struct DropZone {
    hovering: State<bool>,
}

impl DragAndDropTarget for DropZone {
    fn accept(&self, data: &DragAndDropTransferData) -> bool {
        data.label() == "chip"
    }

    fn on_enter(&self, _event: &DragAndDropEvent) {
        println!("[dnd] enter");
        self.hovering.set(true);
    }

    fn on_exit(&self, _event: &DragAndDropEvent) {
        println!("[dnd] exit");
        self.hovering.set(false);
    }

    fn on_drop(&self, event: &DragAndDropEvent) -> bool {
        let text = event
            .data
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default();
        println!("[dnd] drop {text}");
        self.hovering.set(false);
        true
    }
}

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(440.0, 200.0)
                .title("Drag and drop demo")
                .build(ctx, |ctx| {
                    let hovering = ctx.remember(|| State::new(false)).get();
                    Row::new()
                        .spacing(40.0)
                        .modifier(Modifier::new().padding(30.0))
                        .build(ctx, |ctx| {
                            Row::new()
                                .modifier(
                                    Modifier::new()
                                        .size(120.0, 60.0)
                                        .background(
                                            Color::from_argb(255, 120, 110, 255),
                                            Shape::rounded(8.0),
                                        )
                                        .drag_and_drop_source_with_preview(
                                            || {
                                                DragAndDropTransferData::new(
                                                    "chip",
                                                    "dragged!".to_owned(),
                                                )
                                            },
                                            |canvas, rect| {
                                                // A translucent copy of the chip: the drag reads as
                                                // "this thing is following the pointer".
                                                let mut paint = skia_safe::Paint::default();
                                                paint.set_anti_alias(true);
                                                paint.set_color(skia_safe::Color::from_argb(
                                                    200, 120, 110, 255,
                                                ));
                                                canvas.draw_rrect(
                                                    skia_safe::RRect::new_rect_xy(rect, 8.0, 8.0),
                                                    &paint,
                                                );
                                            },
                                        ),
                                )
                                .build(ctx, |ctx| {
                                    Text::new("Drag me").build(ctx);
                                });

                            let fill = if hovering.get() {
                                Color::from_argb(255, 80, 160, 120)
                            } else {
                                Color::from_argb(255, 56, 56, 66)
                            };
                            let target = DropZone {
                                hovering: hovering.clone(),
                            };
                            Row::new()
                                .modifier(
                                    Modifier::new()
                                        .size(160.0, 60.0)
                                        .background(fill, Shape::rounded(8.0))
                                        .drag_and_drop_target(target),
                                )
                                .build(ctx, |ctx| {
                                    Text::new("Drop here").build(ctx);
                                });
                        });
                });
        });
    });
}
