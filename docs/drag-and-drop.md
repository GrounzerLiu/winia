# Drag and drop

Status: in-app drag and drop (2026-12). A drag starts inside one window and ends there; OS-level
drags and a framework-drawn preview are not implemented (see §5).

## 1. Declaring the two ends

```rust
// The source: a press that leaves the touch slop starts dragging this payload.
Modifier::new().drag_and_drop_source(|| {
    DragAndDropTransferData::new("chip", "dragged!".to_owned())
})

// The target: receives enter/move/exit/drop while the drag crosses it.
impl DragAndDropTarget for DropZone {
    fn accept(&self, data: &DragAndDropTransferData) -> bool { data.label() == "chip" }
    fn on_enter(&self, _event: &DragAndDropEvent) { /* highlight */ }
    fn on_exit(&self, _event: &DragAndDropEvent) { /* unhighlight */ }
    fn on_drop(&self, event: &DragAndDropEvent) -> bool { /* read event.data, return handled */ }
}
Modifier::new().drag_and_drop_target(zone)
```

`DragAndDropTransferData` carries an `Arc<dyn Any>` payload plus a label; the target reads it with
`downcast_ref::<T>()`. A provider closure runs when the drag starts, not when it is declared, so it can
read current state.

## 2. When a drag starts

A press on a source arms a candidate; the first move that leaves the touch slop (8 logical px, the
same constant the gesture detector uses) starts the drag. A release before that is an ordinary click —
the candidate is dropped without calling anything. While a drag is in flight the move is consumed: no
hover, no scrolling, no gesture, and the press interaction behind it is cancelled (the ripple does not
stay lit under the preview).

Only the primary mouse button and a pen start a drag. A secondary press opens a context menu, and a
touch drag is a scroll until long-press-to-drag exists, so neither may steal the gesture. A second
press while a drag is in flight is ignored: the drag that started keeps its payload.

## 3. Targets are found by the hit path

On every move the hit path under the pointer is walked innermost-first and each node carrying a target
is offered to `accept`. The first target that accepts becomes the current one; a refusing target is
skipped, so a small drop zone inside a large one still wins. Entering, moving inside and leaving call
`on_enter` / `on_move` / `on_exit` exactly once per crossing, and the release calls `on_drop` on the
current target (an `on_exit` if it stopped accepting).

## 4. Ending the drag

Release over a target: `on_drop`. Release without a target, Escape, or losing the window's OS focus:
`on_exit` and no drop. The release is owned by the drag, so it does not also fire a click, and Escape is
consumed by the drag (focus, overlays and the back dispatcher stay untouched).

## 4a. Preview

`drag_and_drop_source_with_preview(data, draw)` adds Compose's `drawDragDecoration`: while a drag is in
flight, the render pass paints `draw` once per frame, centered on the pointer, in a rect the size of
the source node. It is drawn after the tree and after every overlay, so the preview cannot be clipped
by the node it came from or hidden by a dialog.

A source without a preview keeps the old behaviour (no decoration). The preview state lives in the
drag session, so releasing the pointer removes it with the drag.

## 5. Not implemented

- OS-level drags (dragging out of the window or accepting files): the host owns the platform channel.
- A preview that leaves the window, or a platform drag shadow.
- Cross-window drags: state is per window, and losing the OS focus cancels the drag.
- Touch drags and long-press-to-drag: a touch drag scrolls; the drag begins at the slop, and only for a
  mouse or a pen.
- Targets inside an overlay (dialog, popup): the drag only hit-tests the main tree.

## 6. Verification

Six state-machine tests cover the slop threshold, enter/move/drop exactly once, crossing between
targets, skipping a refusing target, a release without a drag, and cancel. The demo was driven through
the debug server (`d 60 50`, `m 80 50`, `m 300 50`, `u 300 50`) and logged:

```text
[dnd] enter
[dnd] drop dragged!
```
