//! Reorderable list demo — drag a row onto another row's upper or lower half.
//!
//! The list is `ReorderableColumn`: every row is a drag source and a drop target, so dropping above or
//! below a row is decided from the pointer's position inside that row. The dragged row dims, the row
//! under the pointer highlights, and the new order prints to stdout.
//!
//! Run with: `cargo run -p winia --example reorderable_list_demo --features debug-server`
//! Drive it without the mouse: `d 60 60`, `m 60 230`, `u 60 230`.

use winia::components::reorderable_column::ReorderableColumn;
use winia::prelude::*;

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(360.0, 420.0)
                .title("Reorderable list demo")
                .build(ctx, |ctx| {
                    let items = ctx.remember(|| {
                        vec![
                            "Write the design".to_owned(),
                            "Review the patch".to_owned(),
                            "Run the tests".to_owned(),
                            "Ship it".to_owned(),
                        ]
                    });
                    let order = items.clone();
                    Column::new()
                        .modifier(Modifier::new().padding(24.0))
                        .build(ctx, |ctx| {
                            ReorderableColumn::new(items.get())
                                .row_height(56.0)
                                .spacing(8.0)
                                .on_move(move |from, to| {
                                    let mut next = order.get();
                                    let value = next.remove(from);
                                    next.insert(to, value);
                                    println!("[reorder] {from} -> {to}: {next:?}");
                                    order.set(next);
                                })
                                .build(ctx, |ctx, text, dragging| {
                                    let label = if dragging {
                                        format!("{text} (moving)")
                                    } else {
                                        text.clone()
                                    };
                                    Text::new(label).build(ctx);
                                });
                        });
                });
        });
    });
}
