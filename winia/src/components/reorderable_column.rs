//! Reorderable list: rows dragged into a new order.
//!
//! Built on the drag and drop primitives rather than a bespoke gesture: each row is a source with
//! its index as payload and a target that decides, from the pointer's position inside itself, whether
//! the drop goes above or below it. The list itself never measures anything, so the rows may have any
//! content as long as they share a height.
//!
//! A drag shows three things: the dragged row dims, the row under the pointer highlights, and on
//! release the list calls `on_move(from, to)` with final indices (both in `0..len`, no off-by-one for
//! the caller to fix up).

use crate::graphics::Shape;
use crate::input::drag_and_drop::{DragAndDropEvent, DragAndDropTarget, DragAndDropTransferData};
use crate::layout::Column;
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;
use crate::theme::WiniaTheme;
use std::sync::Arc;

/// The payload label a row's transfer data carries; a target only accepts its own kind.
pub const REORDERABLE_ITEM_LABEL: &str = "reorderable-item";

/// Which slot a pointer at `local_y` inside a row of `height` inserts into: `index` above the row's
/// middle, `index + 1` below it.
pub fn insertion_slot(local_y: f32, height: f32, index: usize) -> usize {
    if local_y < height / 2.0 {
        index
    } else {
        index + 1
    }
}

/// The final position of an item dragged from `from` into `slot` (a slot in `0..=len` before the item
/// is removed). Returns `from` when the move would not change anything, so callers can skip a redraw.
pub fn final_index(from: usize, slot: usize, len: usize) -> usize {
    let slot = slot.min(len);
    if slot > from { slot - 1 } else { slot }
}

/// A row as a drop target: accepts item payloads that are not itself, and reports the insertion slot.
struct RowTarget {
    index: usize,
    len: usize,
    hovered: State<bool>,
    on_move: Arc<dyn Fn(usize, usize) + Send + Sync>,
}

impl RowTarget {
    fn from_payload(data: &DragAndDropTransferData) -> Option<usize> {
        data.downcast_ref::<usize>().copied()
    }

    fn update(&self) {
        self.hovered.set(true);
    }

    fn clear(&self) {
        self.hovered.set(false);
    }
}

impl DragAndDropTarget for RowTarget {
    fn accept(&self, data: &DragAndDropTransferData) -> bool {
        data.label() == REORDERABLE_ITEM_LABEL
            && Self::from_payload(data).is_some_and(|from| from != self.index)
    }

    fn on_enter(&self, event: &DragAndDropEvent) {
        self.update();
    }

    fn on_move(&self, event: &DragAndDropEvent) {
        self.update();
    }

    fn on_exit(&self, _event: &DragAndDropEvent) {
        self.clear();
    }

    fn on_drop(&self, event: &DragAndDropEvent) -> bool {
        let from = Self::from_payload(&event.data);
        let slot = insertion_slot(event.local_position.1, event.target_size.1, self.index);
        self.clear();
        if let Some(from) = from {
            let to = final_index(from, slot, self.len);
            if to != from {
                (self.on_move)(from, to);
            }
        }
        true
    }
}

/// A vertical list whose rows can be dragged into a new order.
pub struct ReorderableColumn<T> {
    items: Vec<T>,
    row_height: f32,
    spacing: f32,
    on_move: Option<Arc<dyn Fn(usize, usize) + Send + Sync>>,
    keys: Option<Arc<dyn Fn(&T) -> u64 + Send + Sync>>,
}

impl<T: Clone + 'static> ReorderableColumn<T> {
    pub fn new(items: impl Into<Vec<T>>) -> Self {
        Self {
            items: items.into(),
            row_height: 56.0,
            spacing: 0.0,
            on_move: None,
            keys: None,
        }
    }

    /// Row height; every row uses the same one (the drag math assumes it).
    pub fn row_height(mut self, height: f32) -> Self {
        self.row_height = height;
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    /// Called with final indices (`0..len`) after a drop that changes the order.
    pub fn on_move(mut self, on_move: impl Fn(usize, usize) + Send + Sync + 'static) -> Self {
        self.on_move = Some(Arc::new(on_move));
        self
    }

    /// Identity of an item; without it the index is the identity, which resets a row's remembered
    /// state whenever the order changes.
    pub fn key(mut self, key: impl Fn(&T) -> u64 + Send + Sync + 'static) -> Self {
        self.keys = Some(Arc::new(key));
        self
    }

    /// Compose the list. `item` builds one row; `dragging` is true for the row being dragged.
    pub fn build(self, ctx: &mut ComposeCtx, item: impl Fn(&mut ComposeCtx, &T, bool))
    where
        T: Clone,
    {
        let len = self.items.len();
        let dragging: State<Option<usize>> = ctx.remember(|| None);
        let on_move = self.on_move.clone();
        let row_height = self.row_height;
        let spacing = self.spacing;
        let keys = self.keys.clone();
        Column::new().spacing(spacing).build(ctx, |ctx| {
            for (index, value) in self.items.iter().enumerate() {
                let key = keys
                    .as_ref()
                    .map(|keys| keys(value))
                    .unwrap_or(index as u64);
                ctx.key(("reorderable-row", key), |ctx| {
                    build_row(
                        ctx, index, len, value, row_height, &dragging, &on_move, &item,
                    );
                });
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn build_row<T>(
    ctx: &mut ComposeCtx,
    index: usize,
    len: usize,
    value: &T,
    row_height: f32,
    dragging: &State<Option<usize>>,
    on_move: &Option<Arc<dyn Fn(usize, usize) + Send + Sync>>,
    item: &impl Fn(&mut ComposeCtx, &T, bool),
) {
    let theme = WiniaTheme::colors();
    let hovered: State<bool> = ctx.remember(|| false);
    let source = dragging.clone();
    let drag_index = index;
    let target = RowTarget {
        index,
        len,
        hovered: hovered.clone(),
        on_move: on_move.clone().unwrap_or_else(|| Arc::new(|_, _| {})),
    };
    let is_dragging = dragging.get() == Some(index);
    let is_hovered = hovered.get();
    let fill = if is_hovered {
        theme.secondary_container
    } else {
        theme.surface_container_low
    };
    let preview = theme.surface_container_high;
    let content = value.clone();
    crate::layout::Row::new()
        .modifier(
            Modifier::new()
                .fill_max_width()
                .height(row_height)
                .background(fill, Shape::rounded(10.0))
                .alpha(if is_dragging { 0.38 } else { 1.0 })
                .padding_horizontal(16.0)
                .drag_and_drop_source_with_preview(
                    move || {
                        source.set(Some(drag_index));
                        let cleared = source.clone();
                        DragAndDropTransferData::new(REORDERABLE_ITEM_LABEL, drag_index)
                            .on_ended(move || cleared.set(None))
                    },
                    move |canvas, rect| {
                        // The preview is the row itself, lifted: a rounded surface block under the
                        // pointer, so the gap it will fill stays obvious.
                        let mut paint = skia_safe::Paint::default();
                        paint.set_anti_alias(true);
                        paint.set_color(skia_safe::Color::from_argb(
                            235, preview.r, preview.g, preview.b,
                        ));
                        canvas.draw_rrect(skia_safe::RRect::new_rect_xy(rect, 10.0, 10.0), &paint);
                    },
                )
                .drag_and_drop_target(target),
        )
        .build(ctx, |ctx| {
            item(ctx, &content, is_dragging);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_upper_half_inserts_above_and_the_lower_half_below() {
        // A 40px row: the midpoint decides.
        assert_eq!(insertion_slot(0.0, 40.0, 2), 2);
        assert_eq!(insertion_slot(19.9, 40.0, 2), 2);
        assert_eq!(
            insertion_slot(20.0, 40.0, 2),
            3,
            "at the midpoint the drop goes below"
        );
        assert_eq!(insertion_slot(39.9, 40.0, 2), 3);
    }

    #[test]
    fn the_final_index_compensates_for_the_removal() {
        // Moving down: the item above the slot disappears, so the slot shifts by one.
        assert_eq!(final_index(0, 3, 4), 2);
        // Moving up: nothing shifts.
        assert_eq!(final_index(2, 0, 4), 0);
        // Dropping on either edge of itself changes nothing.
        assert_eq!(final_index(1, 1, 4), 1);
        assert_eq!(final_index(1, 2, 4), 1);
        // The slot is clamped to the list.
        assert_eq!(final_index(0, 9, 3), 2);
    }
}
