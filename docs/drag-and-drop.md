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
hover, no scrolling, no gesture.

## 3. Targets are found by the hit path

On every move the hit path under the pointer is walked innermost-first and each node carrying a target
is offered to `accept`. The first target that accepts becomes the current one; a refusing target is
skipped, so a small drop zone inside a large one still wins. Entering, moving inside and leaving call
`on_enter` / `on_move` / `on_exit` exactly once per crossing, and the release calls `on_drop` on the
current target (an `on_exit` if it stopped accepting).

## 4. Ending the drag

Release over a target: `on_drop`. Release without a target, Escape, or the pointer leaving the window:
`on_exit` and no drop. The release is owned by the drag, so it does not also fire a click.

## 5. Not implemented

- OS-level drags (dragging out of the window or accepting files): the host owns the platform channel.
- A framework-drawn drag preview; a target shows the hover, and a source can follow with its own state.
- Cross-window drags: state is per window.
- Touch long-press-to-drag: the drag begins at the slop, not after a long press.

## 6. Verification

Six state-machine tests cover the slop threshold, enter/move/drop exactly once, crossing between
targets, skipping a refusing target, a release without a drag, and cancel. The demo was driven through
the debug server (`d 60 50`, `m 80 50`, `m 300 50`, `u 300 50`) and logged:

```text
[dnd] enter
[dnd] drop dragged!
```
