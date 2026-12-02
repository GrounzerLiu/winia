# Focus

Status: implemented — `FocusManager`, `FocusDirection`, `FocusProperties`, `FocusState`, capture and
`focusRestorer()`. Where this document and the code disagree, the code is stale.

winia's focus model is Compose's: one focus target per window, moved by Tab, by the arrow keys, by a
`FocusRequester` or by `FocusManager`; a node can declare where focus goes next; a group bounds a region
and is entered at its first child.

## 1. One path for every move

```text
Tab / Shift+Tab ─┐
arrow keys ──────┤
debug server ────┼─→ FocusCommand queue ─→ PerWindow::focus_move ─→ clear + set + IME + reveal
FocusRequester ──┤        (next frame)         │
FocusManager ────┘                            ├─ sequential order (Tab)
                                              ├─ geometric search (arrows)
                                              └─ group entry/exit (In/Out)
```

Everything is queued and applied on the next frame, because composition never holds the window arena.
That is the one deliberate deviation from Compose, whose `moveFocus` returns a `Boolean` synchronously:
`move_focus` returns nothing, and a caller that needs the outcome observes focus through
`on_focus_changed`. Doing it synchronously would mean giving the composer a back-reference to the app
window, which the architecture deliberately avoids.

`FocusDirection::Left`/`Right` are **physical**: the geometric search works in coordinates and a
right-to-left layout does not mirror it. Text alignment does flip with direction; focus movement does
not.

## 2. Which arena a move touches

Focus lives per window and per arena: the main tree has one, each overlay has one. `keyboard_scope`
decides which one owns focus right now — the topmost non-closing overlay that was clicked into or is
modal, otherwise the page. Tab, arrows, `FocusManager` and `FocusRequester` all resolve against that
same scope, so a focus request behind a modal cannot steal it and an arrow key cannot walk out of it.

## 3. `focusProperties`

```rust
Modifier::new()
    .focusable()
    .focus_properties(|p| p.next(&ok_button).exit(&close_button))
```

| Property | Effect |
| --- | --- |
| `can_focus(false)` | the node is skipped by search **and** refuses programmatic requests |
| `next` / `previous` | the Tab targets instead of reading order |
| `left` / `right` / `up` / `down` | the arrow targets instead of the geometric search |
| `enter` | focus forwards here once when it lands on this node |
| `exit` | focus forwards here once when it leaves this node's subtree |

Resolution order for a move: the declaring node's explicit target wins first; otherwise the search
runs; then `exit` on the node being left, then `enter` on the node just reached. Each redirect happens
at most once, so two nodes pointing at each other cannot loop.

## 4. `FocusState` and `on_focus_changed`

```rust
Modifier::new().focusable().on_focus_changed(|state: FocusState| {
    // state.is_focused: this node is the target
    // state.has_focus: this node or an ancestor is the target
    // state.is_captured: this node holds a capture
})
```

`has_focus` is what a container uses to draw its own highlight while a child holds focus. The initial
inactive state is not reported: a callback only fires when some part of the state changes.

## 5. Capture

`FocusRequester::capture_focus()` freezes focus until `free_focus()`: requests from other nodes are
refused, moves do nothing, and `clear_focus(false)` is ignored (`clear_focus(true)` overrides and
releases). A popup that must not lose focus to the page behind it is the intended user.

The capture is tied to its requester, so it cannot outlive it: a requester that no longer resolves in
the keyboard scope is released on the next frame (a popup closed without freeing), `free_focus` only
releases the capture its own requester holds, and capturing with a requester no node carries is
ignored with a log instead of wedging the window.

## 6. `focusRestorer()`

```rust
Modifier::new().focus_restorer()
```

The window records the focused descendant's `slot_key` under the restorer node's `slot_key`; when the
subtree comes back with the same slots and nothing focused inside, focus is restored.

Restoring is gated, recording is not. A restore belongs to a RE-ENTRY: the restorer subtree has to be
absent for a frame and come back, which is what a screen returning from navigation looks like. A
subtree that stayed present must never take focus on its own, or Escape could not clear focus — the
restorer would put it back on the very next frame (measured: `move next` focuses A1, `k Escape`
reports `A1 is_focused: false` and nothing brings it back). Two more conditions apply: the arena has
to own the keyboard, so the page cannot take focus back behind a modal, and a held capture stops
restoring because that is the steal a capture exists to prevent. The remembered slots expire after roughly ten seconds
of frames, so a long navigation session cannot grow the map without bound.

Measured on `examples/focus_demo` (a restorer around the page plus a real dialog, driven through
the debug server): Tab put the page on A2, opening the dialog reported `A2 is_focused: false` and
nothing brought it back while the dialog was up; removing the gate makes A2 regain focus between
`[demo] dialog opened` and `[demo] dialog closed`, which is the steal this rule prevents. After the
dialog closes, focus goes back to the page's last focused node through the slot-key restore, not
through the restorer — the restorer only acts when its arena has no focus at all. Slot keys are
what survive a removal, which is why the modifier and the key must go together: a screen rebuilt at a
different slot cannot be matched.

## 6a. Focus groups

```text
Tab → the whole document in order, wrapping: A1 A2 A3 B1 B2 B3 C1 C2 C3 A1 …
```

A `focusGroup()` is a navigation boundary, NOT a memory: entering it with Tab always lands on its
**first** child (Shift+Tab: its last), which is what Compose's default traversal specifies. An
earlier version restored the group's previously focused child on entry, and that made a full pass
degenerate into a loop over the last child of every group (A3 → B3 → C3 → A3), so the cells before
the remembered one became unreachable.

A custom entry target is declared rather than remembered: `focusProperties { enter = … }` on the
group.

## 7. Debugging

The debug server exposes `move next|previous|left|right|up|down|in|out`, `focus_next`, `request_focus
<id>`, and window targets, so a focus change can be driven and observed without touching the mouse.

## 8. Known limits

- `move_focus` has no synchronous return (§1).
- `enter` / `exit` take a `FocusRequester`, the Compose 1.6 shape; the later lambda form is not
  implemented.
- IME services (input sessions, text-input focus handoff) remain a separate gap.
- The accessibility bridge does not yet follow focus; it publishes semantics only.
