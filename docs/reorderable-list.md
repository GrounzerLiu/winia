# Reorderable list

Status: `ReorderableColumn` in `winia/src/components/reorderable_column.rs`, built on the drag and
drop primitives ([`drag-and-drop.md`](drag-and-drop.md)). It is the first real consumer of drags: a
row is both a source and a target.

## 1. Using it

```rust
let order = ctx.remember(|| vec!["Write".to_owned(), "Review".to_owned(), "Ship".to_owned()]);
let state = order.clone();
ReorderableColumn::new(order.get())
    .row_height(56.0)
    .spacing(8.0)
    .on_move(move |from, to| {
        let mut next = state.get();
        let value = next.remove(from);
        next.insert(to, value);
        state.set(next);
    })
    .build(ctx, |ctx, text, dragging| {
        Text::new(text.as_str()).build(ctx);
    });
```

`on_move(from, to)` receives final indices, both in `0..len`: the component has already compensated for
the removal, so `remove(from)` then `insert(to, ..)` is correct for a move in either direction. A drop
that would not change the order never calls it.

## 2. Which slot a drop picks

Every row is a target that accepts item payloads other than itself. From the pointer's position inside
the row (`DragAndDropEvent.local_position`, with the row's size in `target_size`), the upper half inserts
*above* that row and the lower half *below* it. The row under the pointer highlights, the dragged row
dims, and the preview paints the row's surface at the pointer.

`insertion_slot` and `final_index` are the two pure functions behind that; both are tested (midpoint
goes below, moving down shifts by one, dropping on either edge of itself is a no-op, slots clamp).

## 3. Keying

`key(|item| u64)` identifies rows across reorders. Without it the index is the identity, so a reordered
row loses the state it remembered (an expanded flag, a text field's selection).

## 4. Not implemented

- Rows of different heights: the drag math uses one `row_height`, and the layout gives every row that
  height.
- Auto-scroll while dragging past the viewport edge; the list is a plain `Column`, not a lazy list.
- Dragging between two lists, and dragging into or out of the list from elsewhere.
- The list owns no order state; the caller's `on_move` applies it and re-renders.

## 5. Verification

```text
drag row 0 onto row 2's lower half  → [reorder] 0 -> 2: [Review, Run, Write, Ship]
drag row 2 onto row 0's upper half  → [reorder] 2 -> 0: [Run, Write, Review, Ship]
drag row 0 within itself            → no [reorder] call (a self-target refuses the payload)
```

A held drag was captured: the dragged row reads "(moving)" at 38% opacity, the row under the pointer
is highlighted, and a translucent surface follows the pointer. After the drop the dim and the highlight
are gone (the source's `on_ended` clears them).
