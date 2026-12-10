# TextField component

> Branch: `text-field-v2` (containerization refactor + iteration on this component)
> Reference: Jetpack Compose `material3.TextField` / `OutlinedTextField` (underpinned by foundation `BasicTextField`)
> Status: **usable** (input/caret/selection/IME/undo/visual transformation/error state all work); see §5 for pending items

## Sources

- `androidx.compose.material3.TextField` / `OutlinedTextField` / `TextFieldDefaults` (`TextField.kt`,
  `TextFieldDefaults.kt` in the material3 reference tree): the container, the 7 slots, the state
  colour precedence and the two shapes this component builds.
- `androidx.compose.foundation.text.BasicTextField` (`BasicTextField.kt`, `CoreTextField.kt`): the
  edit commands the keyboard table maps, the single-line nowrap semantics and the caret rule
  (`showCursor = enabled && !readOnly`).
- `androidx.compose.foundation.text.TextFieldValue` and the `TextFieldPreparedSelection` command set:
  what Home/End, Shift+Arrow and the word commands mean.

## Variants

| Variant | Constructor | Container | Shape default | Notes |
| --- | --- | --- | --- | --- |
| Filled | `.filled()` (the default) | `surfaceContainerHighest` fill plus a 1/2 dp bottom indicator | `TextFieldDefaults::filled_shape()` — 4 dp on the TOP corners only | label floats inside the container |
| Outlined | `.outlined()` | transparent with an outline that breaks around the label | `TextFieldDefaults::outlined_shape()` — 4 dp on all corners | the label's gap follows the label child's placement |
| Bare | `.no_container()` | none | the caller's own modifier chain | still carries the offset mapping element, so a visual transformation keeps working |

## 1. API

```rust
// Creation (single-argument form — binds the text state only; value-change callback ignored by default)
TextField::new(value: State<TextFieldValue>)      // parity with BasicTextField(value, onValueChange, ...)
    .on_value_change(|v: TextFieldValue| {})       // controlled: fires after an edit OR a selection change
    .ime_action(ImeAction)                         // what Enter means; Default keeps editing
    .keyboard_actions(KeyboardActions::new().on_done(..).on_search(..))
    .modifier(Modifier)
    .font_size(...)                                 // defaults to typography.body_large (16sp)
    .enabled(bool)                                  // false: not focusable/editable/selectable
    .read_only(bool)                                // true: focusable and copyable, never editable (no IME session)
    .placeholder(|ctx| { ... })                     // shown when empty (composition closure)
    .single_line(bool)                              // true: Enter is swallowed, newlines replaced with spaces
    .max_lines(usize) / .min_lines(usize)           // defaults to usize::MAX / 1
    .interaction_source(source)
    .is_error(bool)                                 // error state (border/text/caret use the error colour)
    .filled() / .outlined() / .no_container()       // variants (default Filled)
    .colors(TextFieldColors)
    .content_padding((start, top, end, bottom))     // overrides the M3 per-variant insets; each edge is a Dimension
    .label(|ctx| { ... })                           // floating/expanded label (position + font-size animation)
    .label_position(TextFieldLabelPosition::Inside) // Attached (default, cutout) or Inside (no border gap)
    .on_text_layout(|result| { ... })               // after every input measure (line count/size/overflow)
    .on_text_layout_with_layout(|result, layout| { ... }) // + TextLayout for per-line queries
    .supporting_text("...")                         // supporting text outside the bottom of the container
    .supporting_text_content(|ctx| { ... })         // Compose's composable supportingText (wins over the string form)
    .supporting_text_content(|ctx| { ... })         // Compose's composable supportingText (wins over the string form)
    .visual_transformation(t)                       // password masking/formatting (display ≠ edit, OffsetMapping converts across the boundary)
    .leading_icon(|ctx| { ... }) / .trailing_icon(|ctx| { ... })
    .prefix(|ctx| { ... }) / .suffix(|ctx| { ... })
    .build(ctx);
```

- **Controlled vs uncontrolled**: the caller owns the `State<TextFieldValue>` (shared through
  Arc). Without `on_value_change` it is display-only; with it, every value change is reported -
  edits, IME commits AND selection-only moves (arrows, Home/End, Ctrl+A, a mouse drag). Compose's
  `onValueChange` reports the same set.
- Difference from Compose: Compose requires the onValueChange value to be fed back on the next frame (otherwise the cursor jumps around);
  winia shares the `State` — the TextField reads and writes the same State internally, which naturally satisfies the feedback constraint,
  so the user never feeds values back manually.
- `build` differs from Column/Row: **no content closure** (all 7 slots come in via setters).
- **Affixes follow the label**: prefix/suffix are hidden while the label sits in the input position
  (with a label, an empty unfocused field shows just the label); they appear once it floats. Without a
  label they are always shown.
- **Supporting text sits below the 56 dp container**: the field measures 56 + 4 + one body_small line
  (76 with the default theme) — the strip is reserved once, outside the container background.

## 2. Core structure: the container / input leaf split (the key to understanding everything)

After the text-field-v2 containerization, the component splits into two node layers with **responsibilities on either side** — every later fix
revolves around aligning coordinates/lookups under "focus on the container, edit state on the leaf":

| Side | Node | Mounted content |
|---|---|---|
| **Container** | `start_restartable_group` (container_modifier) | `TextFieldVisual` (with offset_mapping, cursor_color, indicator animation, supporting), `Focusable`, `on_key_event` (keyboard handling), M3 padding/background/border/indicator line |
| **Input leaf** | `ctx.key(Input) + start_leaf` (input_modifier) | `cached_paragraph` (text measurement), `cursor_index`, `ime_callback`, `registrar` (selection), `display_focused`, `text_content` |

**Key conventions derived from this** (must be followed when changing things):
- **Focus/keyboard on the container**: `focusable` hangs on the container → `apply_ime_for_focus`/Preedit dispatch/
  the IME candidate-window area must search **downward** for the leaf (`find_descendant_ime_callback`).
- **Paragraph/caret on the leaf**: click positioning/rendering the caret start from the leaf, but `TextFieldVisual`
  is on the container → search **upward** (`offset_mapping_for_node` / `text_field_visual_color`).
- **The registrar registers with the leaf's slot_key** (`input_key`, not the container key) — rendering the highlight
  `selected_range(node.slot_key)` and drag positioning `segment_info` both query by the leaf.
- **Blank-click fallback**: clicking the container padding/right of the text → the innermost node is the container (no para) →
  after `find_anchor_text_node` fails searching upward, a **downward** DFS looks for the input leaf that "has a para + has a registrar";
  the downward branch runs only when the innermost node is a TextField container (`TextFieldVisual`),
  preventing blank page areas from accidentally hitting a distant TextField.

## 3. Implementation details

### 3.1 Layout (TextFieldLayout — positioning for 7 roles)

`TextFieldLayout` is the container MeasurePolicy, positioning child nodes by `TextFieldSlotRole`:
`Leading(12dp left, vertically centered in the container) | Label(floating top / expanded input position, progress interpolation) |
`Placeholder/Prefix(before the input) | Input(remaining width) | Suffix(after the input) | Trailing(12dp right, centered)`.

- **Multi-round measurement**: the first round measures the leading/trailing/prefix/suffix widths → the second round measures the input's remaining width
  (`width - left - prefix - 2 - suffix - right`); the container width starts at min_width(280) and
  grows from the content for overly long input.
- **Empty-text minimum size**: an empty paragraph measures 0×0 → rendering returns early → no caret shows.
  The input node is forced to `width ≥ 1, height ≥ the resolved input lineHeight`; the default is the Typography
  `body_large` 24sp line height, and `.font_size()` can still override the input font size.
- **Supporting height**: `measure height = input + supporting_h` — on the render side
  `container_rect = node height - supporting_h` (supporting is drawn 4dp outside the container's bottom).
  `supporting_h` takes the fixed Typography `body_small` line height; measure must reserve that space,
  otherwise after multi-line wrapping the indicator line/border would move up through the last line of text.
  With composable supporting content (`supporting_text_content`) there is no string visual: the
  content is built as the `Supporting` slot, the policy measures it and reserves 4 + its measured
  height (the build-time body_small value only seeds the chain minimum), and the pass carves the
  same measured amount out of the container rect.
  On a bare field (`no_container()`) the string form is ignored entirely — Compose's
  BasicTextField has no supportingText parameter — while composable content still parks below
  the input (the decorationBox analogue).
- **Label/icon centering anchor**: when multi-line, `text_field_content_height` takes
  `max(min_h - supporting, input_h)` — after the container grows taller, the icons/expanded label follow the center downward.
- Inside a scroll container the constraint height = f32::MAX → derive from min_height as a fallback.

### 3.2 Rendering (render.rs)

- **Container visuals** (`draw_text_field_container`): the Filled fill + the bottom indicator line
  (focus animates the width 1→2px, the color uses a 100ms Tween); the Outlined border + the label notch
  (the cutout is built from the label child's placement; there is a notch only when `ly < container top`).
- **Caret**: drawn when `display_focused || focused` and there is no selection; a 1.5px vertical line;
  drawn at the content start for empty text (line-height approximation); the index goes through OffsetMapping to a display offset.
- **Selection**: highlighted via `get_rects_for_range`, color = primary alpha 60.
- **Composition underline**: `composing_range` maps to a display offset; a 1px line under the text.
- **Supporting**: 4dp outside the container bottom, default Typography `body_small` (12sp/16sp/Regular/0.4sp); in the error state only the color is overridden.

### 3.3 Keyboard (complete mapping table, winia/src/components/text_field/field.rs kb_handler)

| Key | Action | Compose KeyCommand counterpart |
|---|---|---|
| Character | insert (delete the selection first if present) | — |
| Backspace / Delete | delete the previous **code point or emoji sequence** / next grapheme (selection first) | DELETE_PREV/NEXT_CHAR |
| Ctrl+Backspace / Ctrl+Delete | delete the previous/next **word** | DELETE_PREV/NEXT_WORD |
| ← / → | move to the previous/next grapheme; Shift extends | LEFT/RIGHT_CHAR, SELECT_* |
| Ctrl+← / Ctrl+→ | jump to the word start/end; Shift extends | LEFT/RIGHT_WORD, SELECT_* |
| Ctrl+↑ / Ctrl+↓ | previous/next paragraph edge (`\n` approximation); Shift extends | PREV_PARAGRAPH, NEXT_PARAGRAPH, SELECT_* |
| PageUp / PageDown | move by the field's visible height, keeping the caret column; Shift extends | PAGE_UP/PAGE_DOWN, SELECT_* |
| Ctrl+H | delete the previous code point or emoji sequence (the same helper as Backspace) | DELETE_PREV_CHAR |
| Alt+Delete | delete the selection, or to the end of the `\n` line | DELETE_TO_LINE_END |
| ↑ / ↓ | the previous/next line start (`\n` approximation); single line hands off to focus navigation | UP/DOWN |
| Home / End | line start/end; Ctrl = document start/end | LINE_START/END, HOME/END |
| Enter | insert a newline; swallowed in single line | NEW_LINE |
| Tab | handed to framework focus navigation | TAB |
| Ctrl+A / C / X / V | select all/copy/cut/paste (pasted newlines → spaces in single line) | SELECT_ALL, COPY, CUT, PASTE |
| Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y | undo/redo | UNDO/REDO |

- **Word boundary** = `is_alphanumeric` (aligned with Compose `isLetterOrDigit`, not UAX#29 —
  the punctuation in "a.b" is a boundary).
- **Snapshot before each key is handled** (aligned with `forceNextSnapshot`): same-text updates only touch the selection
  (cursor moves merge and produce no new undo entry).
- **End the IME composition before editing** (`FinishComposingTextCommand` semantics); Ctrl+A/C excepted.
- Modifier detection: Ctrl (Cmd on macOS); **Windows Meta (⊞) is not included** (to avoid conflicts with
  system shortcuts).

### 3.4 IME

- **Opening**: `node_or_descendant_wants_ime` looks for an `ime_callback` descendant. A read-only
  field registers none, so the IME never opens and no commit/preedit can reach the value.
- **Preedit dispatch**: from the focus node, search downward for `ime_callback` (`find_descendant_ime_callback`),
  and the callback inserts the composing text + sets `composing_range` + keeps the caret a single point.
- **Candidate-window area**: after rendering, `request_ime_update(cursor_area)` — computed from the input leaf's
  paragraph/cursor (the container has no paragraph), following the caret every frame.
- **Commit**: character-by-character through the container `on_key_event`'s Character insertion path.

### 3.5 Selection and dragging

- Click positioning: `handle_pointer_down` → `find_anchor_text_node` (up/down) →
  `get_closest_grapheme_cluster_cluster_at` (skia paragraph positioning, multi-line aware) →
  OffsetMapping converts to an edit offset → `cursor_index` + callback.
- Dragging: `handle_pointer_move` reuses the SelectionContainer drag pipeline
  (`compute_selection` + registrar) — down records the anchor, move takes min..max by the current index,
  and writes back to the registrar (display space), converted to edit space through the mapping.
- **Scroll consistency**: `node_abs_position` subtracts ancestor scroll offsets while accumulating (the same
  coordinate space as hit_test) — otherwise multi-line clicks/drags inside a scroll container all land on the first line.

### 3.6 Caret blinking

- A tokio task polls every 100ms and **flips only while focused** (`is_focused()` check — an unfocused
  set would trigger a full recomposition of 17 fields); the timer resets after flipping (to prevent rapid flashing).
- Click/keyboard actions call `blink_reset`: visible immediately + phase reset.
- Navigation keys are consumed by the bidi-aware navigation path **before** the field's own key handler,
  so they reset through the IME edit callback (`MoveVisual` / `SetSelection`) instead: arrows, Home/End,
  PageUp/PageDown, accessibility caret moves and text-changing IME edits all snap the caret visible and
  restart the 500ms phase (verified on the demo with `r` + `px`: the caret pixel is absent 700ms after
  Home and present in the frame captured right after Right/Left).

### 3.7 Visual transformation (visual_transformation)

- The displayed text = `filter(edit text)`; **every cross-boundary conversion goes through OffsetMapping**:
  rendering the caret/selection/composition underline = `original_to_transformed`; click/drag positioning =
  `transformed_to_original`.
- `TextFieldVisual` (with the offset_mapping) is on the container; when the leaf cannot find it → use
  `offset_mapping_for_node` up the parent chain (a bare TextField mounts a
  `TextFieldOffsetMapping` element) — otherwise the display offset of a masked character ('•' 3 bytes)
  is written straight into the selection → `replace_range` panics out of bounds.

### 3.8 Real-window interaction regression

`fixture_text_field` sends keyboard events character-by-character over the debug-server stdin protocol, covering container click focus, input/Backspace, password transformation state, multi-line Enter, error clearing, and read-only/disabled constraints. Run:

```bash
cargo test -p winia --features debug-server --test ui_test text_field_
```

The test locates the field by the fixture root node's `Modifier::test_tag` and asserts State recomposition through a separate status text beside it; it does not depend on TextFieldSlotRole, which the debug tree does not expose. Real system IME commits are outside this fixture's coverage.


### 3.9 Accessibility (semantics tree / UIA)

- The field is ONE Edit control in the semantics tree: `role = TextField` with `merge_descendants`, so
  its label names the box; prefix/suffix/placeholder text and the icons are removed with
  `clear_and_set_semantics` so they cannot leak into that name.
- Its value is the displayed text (the MASK for a password field), with `readOnly`, `enabled`, and the
  supporting text as `error` when the field is in error (string form only — composable supporting
  content is cleared from semantics like the other decoration slots).
- UIA: `UIA_EditControlTypeId` + the Value pattern. `SetValue` queues `UiAction::SetText`, which rides
  the node's IME edit channel (`ImeEdit::Replace`): it ends the composition, takes an undo snapshot and
  fires `on_value_change`. A read-only field registers no edit callback, so `SetValue` answers
  `UIA_E_NOTSUPPORTED` instead of pretending.
- Android bridge: `android.widget.EditText`, with `text` / `editable` / `readonly` in its JSON.

### 3.10 RTL

- Direction source: an explicit `Modifier::layout_direction()` wins over `direction::current()` (the
  theme / debug override), the same rule BoxLayout and Row follow. The build reads the resolved
  direction through `ctx.changed`, so flipping it re-enters the container group instead of reusing the
  layout policy it was built with.
- Layout: every slot is still positioned in start-space; at the end of measure, an RTL field mirrors all
  placements once with `x' = width - x - width_of(node)` — leading icon to the right, trailing to the
  left, prefix/suffix swapped, the floating label following the text start.
- Text: the input node gets a PHYSICAL alignment (Right under RTL; the render path's nowrap-alignment
  shift still treats Start/End as left). The paragraph's base direction comes from
  `build_plain_paragraph`'s final `direction` argument (`ParagraphStyle::set_text_direction`), and
  `TextAlign::Start/End` are resolved against the direction at the paragraph layer too.
- Caret, selection and hit-testing follow node positions and glyph positions, so they need no direction
  branch. The debug server's `dir rtl` drives the same path through its debug override.
- Bidi arrows: the field asks the laid-out paragraph for the VISUAL neighbour
  (`TextLayout::visual_step`) and moves the caret through `ImeEdit::MoveVisual`; Shift extends the
  selection and line edges wrap in reading order. The field's logical grapheme step only runs when no
  paragraph is available.
- `TextFieldDefaults` carries the M3 shape (4 dp rounded) and the filled/outlined colour sets, and
  `TextField::shape(..)` overrides the container shape (the border/background follow it).
- `TextFieldColors` resolves per state with M3's precedence disabled > error > focused > unfocused,
  but only fills in the text colour when `text_style` leaves it unspecified (M3's
  `textStyle.color.takeOrElse { colors.textColor(...) }`, verified against androidx-main): a
  colour set on the text style wins in every state, error and disabled included:
  `text`/`focused_text`/`disabled_text`/`error_text` and
  `container`/`focused_container`/`disabled_container`/`error_container` (the indicator and label
  roles were already per state). The filled disabled fill is onSurface@12% and the error fill
  errorContainer; outlined stays transparent in every state. The container fill is static — M3
  animates it and winia animates only the indicator (the deviation is recorded in `layout.rs`).
- The content padding is the M3 per-variant inset (16 horizontal, 12 with icons; 24/8 filled with a
  label and 16/16 outlined; 8 all round for a bare field). `TextField::content_padding((start, top,
  end, bottom))` replaces it as a whole: the text, affixes, icons and the outlined label cutout all
  move with it, and the field keeps the 56 minimum (a large vertical padding grows it). The
  floating/cutout label keeps its container-space anchor, so a custom top inset moves the text
  but not the label.
- `label_position(TextFieldLabelPosition::Attached)` is the M3 default: the outlined minimized label
  straddles the border and cuts the gap. `Inside` puts the label's top on the container's top edge
  (one label height lower), so the outline is never cut, and keeps it at the input x instead of
  sliding to the content start. A filled field looks the same in either position.
- `on_text_layout` is Compose's callback after the input paragraph is measured: the INPUT box
  (`size`), `line_count`, `did_exceed_max_lines`, the overflow flags and the baselines.
  `on_text_layout_with_layout` additionally borrows the `TextLayout` for the per-line queries
  (`getLineForOffset`, `getLineRange`, `getCursorRect`, `getBoundingBox`); both fire at the same
  point and can coexist. The callback runs inside the measure pass, so do not write a `State` the
  field reads from it. A closure built inline is a changed parameter on every rebuild; build the
  `Arc` once and use `on_text_layout_shared` for a stable parameter.

- UndoManager: dual stacks + same-text selection merging + a 100-entry cap + new edits clear redo.
- Clipboard: arboard (opened temporarily, no long-lived handle).
- Visual defaults: Filled (the `new` default); `no_container()` bare input (transformations still supported).
- demo 14 shows reactive `is_error`: `value.get()` registers a dependency → edits automatically recompose and recolor.

## 4. Gap list vs Compose (improvement directions)

> The 2026-12-03 review (bugs, Compose gaps, authoring-guide conformance) is recorded in
> [text-field-review.md](text-field-review.md).

> The 2026-12-03 audit moved double/triple click, Shift+click, Up/Down column movement and bidi
> arrow movement into the implementation; rows 1-3 below record the state before that work.
### P0 (behavioral correctness)

| # | Gap | Compose behavior | winia today |
|---|---|---|---|
| 1 | **double-click word / triple-click paragraph** | 1/2/3 clicks = None/Word/Paragraph (shared with mouse) | implemented at the app layer (pointer click counting in `per_window/pointer.rs`): double-click selects the word, triple-click the paragraph, in fields (through the edit channel) and containers alike; tests `a_double_click_selects_the_word_in_a_text_field`, `a_triple_click_selects_the_line_in_a_text_field`. Deviation: a drag right after a multi-click extends by characters instead of re-adjusting by word (2026-12-10) |
| 2 | **Shift+click selection extension** | extends from the anchor as soon as pressed | implemented at the app layer (`per_window/pointer.rs`): Shift+press extends from the existing selection's end—or from the caret when collapsed—through the field edit channel (`ImeEdit::SetSelection`); test `shift_click_extends_the_selection_in_a_text_field`. Selection direction is tracked: the registrar slots and the value's ordered range (`start` = anchor, `end` = active, reversed when `end < start` — Compose `TextRange.reversed`) keep a right-to-left drag's press point as the anchor, and Shift+click extends from that stored anchor in either direction. `SelectionContainer` publishes the ordered selection too (`Selection.start` = anchor, `.end` = active, `is_reversed()`), and `SelectionState::select(anchor, active)` round-trips it (2026-12-10) |
| 3 | **↑/↓ caret column alignment** | keeps the horizontal offset via TextLayoutResult | layout-based: Up/Down resolve the target line and column through the laid-out paragraph (visual line + hit test), keeping the column; the `\n` approximation remains only as the no-layout fallback |
| 4 | **deletion by code point** | emoji/surrogate-pair boundaries | implemented for Backspace/Ctrl+H: one code point, extended over variation selectors, skin tones, keycaps, tags, regional-indicator pairs and ZWJ chains; forward Delete stays the grapheme break (Compose `findFollowingBreak`) |
| 5 | **undo merging semantics** | staging merge (consecutive inserts/same-direction deletes/newlines do not merge/5s timeout) | staging merge for typing runs (same kind/direction, contiguous, no newline, 5 s window); a selection-replacing edit stays its own entry |
| 6 | **Ctrl+H** | DELETE_PREV_CHAR | mapped (shared `delete_prev_char` with Backspace) |
| 7 | **Alt+Delete / Ctrl+Shift+Backspace** | DELETE_TO_LINE_END / delete previous word | Alt+Delete mapped over the `\n` line; Ctrl+Shift+Backspace already deleted the previous word |
| 8 | **PageUp/PageDown, Ctrl+↑/↓ (paragraph)** | PAGE_UP/DOWN, PREV/NEXT_PARAGRAPH | all mapped; Ctrl+↑/↓ use the `\n` approximation, PageUp/PageDown convert the focused container's measured height into lines in the visual path |

### P1 (API surface)

| # | Gap | Compose | winia |
|---|---|---|---|
| 9 | **imeAction / keyboard actions** | KeyboardOptions.imeAction + KeyboardActions(onDone/onNext/...) | `ImeAction` + `KeyboardActions` (on_done/go/next/previous/search/send) are wired to Enter; `KeyboardType` is stored via `.keyboard_type(...)` for API parity; winia never opens a soft keyboard, so nothing consumes it yet (2026-12-10) |
| 10 | **inputTransformation** | filters user input (keyboard/paste/drag), leaves programmatic setText alone | implemented: `InputTransformation` + `TextFieldBuffer` for keyboard edits, pasted text and committed IME edits; a preedit is not filtered; programmatic writes bypass it |
| 11 | **scrollState** | internal scroll state (horizontal scrolling for long input) | `TextFieldScrollState` handle (`offset`/`max_offset`/`viewport_size`/`is_scroll_in_progress`, `scroll_by`/`scroll_to`/`can_scroll_forward`/`can_scroll_backward`) via `.scroll_state(...)`; both orientations wired end to end (stored offset authoritative, reconciled to keep the caret visible, limits written back by the render pass; the derived caret window still serves fields without a state). Multiline vertical: with a `Vertical` state and a bounded height the field becomes a viewport (the container stops growing; paint, hit-testing and handles window the full paragraph); unbounded height keeps the grow behavior; under `max_lines` the paragraph builds full and the viewport caps at that many lines (2026-12-10) |
| 12 | **contentPadding / shape customization** | customizable | `shape` takes effect (Filled defaults to the top two corners only); `content_padding((start, top, end, bottom))` overrides the per-variant insets (2026-12-09) |
| 13 | **labelPosition** | Attached / Inside / Cutout | `label_position(...)` takes all three shapes' parameters: `Attached { always_minimize, minimized_alignment, expanded_alignment }` (legacy; renders cutout on outlined, inside on filled — winia's deliberate default: it resolves per variant exactly like Compose's `normalize()` (Filled→Inside / Outlined→Cutout), so no separate per-variant default is stored; changing the stored default to `Inside` would restyle every default outlined field) and `Inside { is_always_minimized, minimized_alignment, expanded_alignment }` via `::attached()`/`::inside()` constructors. `always_minimized` forces the floated state (placeholder shows alongside); alignments place the label in the text box. an attached (cutout) label aligns within the text box from the content start, its border gap following |

### P2 (visual details)

| # | Gap | Compose | winia |
|---|---|---|---|
| 14 | caret thickness | 2dp (floored to px, odd half-pixels centered) | 2 px logical line (`render/pass.rs`); Compose's half-pixel snapping is left to Skia's AA (2026-12-09) |
| 15 | selection color | handle 0xFF4286F4 + bg alpha 0.4 | already Compose's default (`TextSelectionColors::default` = 0xFF4286F4 @40%); the theme can override `LOCAL_TEXT_SELECTION_COLORS` |
| 16 | indicator animation | width spring (stiffness 1400), color spring | width follows `SpringSpec::spatial_fast()` (0.9/1400), colour follows the FastEffects spring (2026-12-09) |
| 17 | placeholder alpha | FastEffects/SlowEffects both ways | present (150ms both ways) ✓ |
| 18 | label line-height interpolation | lerp(24, 16, progress) | `interpolate_text_style` interpolates bodyLarge's 24 → bodySmall's 16 with the same progress as the font size |
| 19 | drag auto-scroll | auto-scrolls when dragging past the boundary | implemented at the selection layer: an edge-band drag sets `SelectionAutoScroll` (`pointer.rs`), the frame tick scrolls the nearest ancestor scroll container and re-applies the drag at the held pointer (`per_window/core.rs`); test `dragging_at_the_edge_scrolls_and_the_selection_follows` |

### Audit follow-ups (2026-12-03)

- Bidi navigation: every field resolves Left/Right against the laid-out paragraph
  (`TextLayout::visual_step`) and moves the caret through `ImeEdit::MoveVisual`, so an RTL run moves
  visually. Shift+Arrow extends the selection toward the visual target, line edges wrap in reading order
  (line start → previous end, line end → next start), and Up/Down remain the documented line-start
  approximation.
- IME preedit updates the value but never calls `on_value_change` (only a commit does), so a controlled
  observer sees no composing text; Compose reports composition through `onValueChange`.
- Copy/cut in a masked field put the MASK on the clipboard (`display_slice` maps the selection into
  the transformed text). Cut still removes the underlying characters, so the field loses the secret
  while the clipboard never sees it. Compose copies the raw text; this is a deliberate difference.
- `max_lines(0)` and `min_lines > max_lines` are accepted without validation; a zero-line paragraph
  composes (no panic) but renders nothing.
- Double-click selects the word, triple-click the paragraph, and Shift+click extends the existing
  selection; the registrar adjustment is handed to the field's edit channel
  (`ImeEdit::SetSelection`), because the cursor callback used to collapse the value back to a caret.
- Up/Down keep the caret's wanted column across lines (`LayoutNode::caret_column`); single-line fields
  still leave them to focus navigation.

### Key commands added 2026-12-08

- Ctrl+H maps to `DELETE_PREV_CHAR` and shares `delete_prev_char` with Backspace.
- Alt+Delete maps to `DELETE_TO_LINE_END` (`delete_to_line_end`).
- Ctrl+↑/↓ map to Compose's paragraph commands (`paragraph_prev` / `paragraph_next`).
- PageUp/PageDown move by the field's visible height (`TextLayout::line_count` plus the focused
  container's `measured_size.height`), keeping the wanted column like Up/Down.
- Undo groups a typing run into one entry (Compose's staging merge): same kind and direction,
  contiguous with the previous edit, no newline insertion, 5 s window.
- Backspace and Delete route through the same clamped helpers as the new keys, so a stale
  selection degrades to an edit there too instead of reaching `replace_range` unclamped.

### Input transformations (2026-12-08)

`TextField::input_transformation(InputTransformation::new(|buffer| { .. }))` runs before a user edit
is committed. `TextFieldBuffer` mirrors Compose's subset: `text`, `original_text`, `selection`,
`set_selection`, `replace`, `insert`, `delete`, `has_changes` and `revert_all_changes`. A reverted
edit writes nothing and fires no `on_value_change`; the selection is clamped after every accepted
edit. Prebuilt filters: `max_length_reject`, `max_length_trim` and `all_caps` (lengths count chars).

Scope: keyboard edits, pasted text and committed IME edits. A caret move has unchanged text and
skips the filter, and a preedit is never filtered — rewriting the composing run would desynchronise
the IME.

### Known limitations (design trade-offs)

- ↑/↓ have no TextLayoutResult (winia has no public layout query API) — line-start approximation.
- No selection handles (desktop touch scenarios not done).
- Backspace/Delete prev deletion is one code point or emoji sequence, not a grapheme cluster:
  ZWJ chains, modifier sequences and flags are deleted as a whole; a combining mark alone is
  deleted as one code point (the same approximation Home/End use).
- Undo merging covers typing runs only (character insert, Backspace, Delete): word deletes and menu commands each record a standalone entry, and the 5 s window is not reset by a mouse caret move.
- With `single_line`, Up/Down are handed to framework focus navigation (same as Compose).
- A rejected input edit still leaves the undo snapshot taken before the key press, so one Ctrl+Z
  after a rejection can be a visible no-op.
- Alt+Delete deletes to the end of the `\n` line rather than the laid-out soft-wrapped line: the
  fallback keyboard path has no layout query (the same approximation Home/End used before the
  visual path was added).
- The container group now checks `GroupStatus`: when neither the parameters nor the content signature changed it Skips, and slot closures do not re-run. The content signature (`TextFieldContentSignature`) covers the displayed text, selection, composition range, caret visibility, focus, and placeholder visibility — without those in the signature, Skip would freeze input.
- A field with a custom `visual_transformation` builds a fresh offset mapping every frame (a new `Arc`), unequal on the chain, so it does not participate in Skip; behavior is identical to before the optimization, just without the benefit.

## 5. Suggested improvement roadmap (ordered by dependency)

1. **P0-1 double/triple-click word and paragraph selection**: the gesture layer already recognizes tap/double-tap/long-press;
   add click-count state at `detect_click`/gesture → reuse the registrar selection +
   `get_word_boundary`/paragraph boundaries.
2. **P0-2 Shift+click extension**: `handle_pointer_down` already records shift → the anchor exists;
   after the click, `selection = min(anchor, idx)..max`.
3. **P0-3 ↑/↓ column alignment**: resolved — Up/Down resolve the column against the laid-out
   paragraph (`line_center_y`/`visual_line_for_offset`), and the public `on_text_layout` now
   exposes the same layout to callers.
4. **P0-4~8 key mapping completion**: fill in the KeyCommand branches directly against the §3.3 table (low risk).
   P0-4 deletion: Backspace/Delete previous is code point-or-emoji; next is grapheme break.
5. **P1-9 imeAction**: kb_handler exposes the Enter/action callback + a `keyboard_actions`
   setter.
6. **P2-14/15 visuals**: caret 2dp, tokenized selection color.

## 6. Tests

`cargo test -p winia --lib components::text_field` (114 cases). What the suite pins, by area:

| Area | Representative test |
| --- | --- |
| Layout geometry | `min_lines_height_grows_with_content`, `wrapped_text_grows_height`, `content_padding_insets_the_content_area` |
| onTextLayout | `on_text_layout_reports_the_input_layout`, `on_text_layout_with_layout_exposes_line_queries`, `on_text_layout_reports_the_max_lines_cut` |
| Per-state colours | `per_state_colors_resolve_in_compose_priority`, `the_container_fill_follows_the_error_and_disabled_state` |
| Caret and selection | `a_click_keeps_the_caret_after_the_release_fires`, `a_double_click_selects_the_word_in_a_text_field`, `shift_arrows_shrink_a_selection_in_a_text_field` |
| Keyboard commands | `ltr_arrows_keep_their_logical_steps`, `home_lands_on_the_visual_line_start`, `word_boundaries_prev_next` |
| Visual transformation | `a_password_field_steps_one_character_at_a_time`, `the_caret_of_a_long_single_line_stays_in_the_box` |
| Single line | `single_line_keeps_a_caret_position_for_long_text`, `on_search_fires_on_single_line_enter` |
| Semantics | `a_text_field_declares_its_role_name_and_text`, `a_read_only_field_reports_its_text_as_read_only` |
| Styling | `a_text_field_styling_reaches_the_container`, `the_build_resolves_its_colours_through_the_styling` |
| RTL | the `rtl_*` cases in section 3.10 |

Fixtures: `examples/text_field_demo.rs` is the manual harness (20 fields, each with its own state);
it is not wired into `ui_fixtures/fixture_all.rs`.
