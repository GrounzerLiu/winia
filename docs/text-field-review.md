# TextField review — bugs, Compose gaps, authoring-guide conformance

Reviewed 2026-12-03 at `1418ac5`. Scope: [`winia/src/components/text_field.rs`](../winia/src/components/text_field.rs) and its module
([`field.rs`](../winia/src/components/text_field/field.rs), [`layout.rs`](../winia/src/components/text_field/layout.rs),
[`value.rs`](../winia/src/components/text_field/value.rs), [`edit.rs`](../winia/src/components/text_field/edit.rs),
[`colors.rs`](../winia/src/components/text_field/colors.rs), [`tests.rs`](../winia/src/components/text_field/tests.rs)).

Method: read-only review (three independent passes plus line-level verification). The 65 `text_field` tests pass at the
reviewed commit; no code was changed. Findings below are ordered by severity; every one names the code path so it can be
re-checked after a fix.

Status: the eight findings below were fixed on 2026-12-03 right after this review; each fix
squashes to one commit and carries a test that fails without it. What remains open is listed in
section 7.

## 1. High-severity bugs

### H1. A single-line field wraps, clips, and loses the caret

`single_line` only forces `max_lines = 1` (`field.rs:1226`); `soft_wrap` still comes from `TextStyle`, whose default is
`None` and is read as `true` (`field.rs:1235`, `winia/src/text/style.rs:380`). The module has no horizontal scroll state at
all. With `max_lines = 1` plus `TextOverflow::Clip`, every line after the first is dropped; a caret whose offset is on a
dropped line has no position, and the renderer skips drawing it (`winia/src/render/pass.rs:1189-1206`).

Repro: `.single_line(true)`, width 100, type 60 characters — the text stops on line 1 and the caret disappears.
Compose's `singleLine` means nowrap plus horizontal scrolling, so this state cannot occur there.

Note: `text-field.md` P1 item 11 already lists `scrollState` as missing and mentions overflow clipping; the invisible
caret is the new, user-visible part.

### H2. Shift+Arrow can extend a selection but never shrink it

Every arrow key goes through `ImeEdit::MoveVisual` (`winia/src/app/per_window/keyboard.rs:119-125`), whose extend branch
is `start.min(target)..end.max(target)` (`value.rs:67-74`). When the target lies inside the current range, min/max leave
the range unchanged, so the key is swallowed. The field's own fallbacks use the same shape (`field.rs:896-899`,
`915-918`, `928-929`, `940-941`).

Repro: caret 0; Shift+Right three times gives `0..3`; Shift+Left (target 2) still gives `0..3`. Compose keeps the anchor
and contracts to `0..2`. Root cause: `TextFieldValue` stores no anchor/head direction.

### H3. Direction keys use an editing offset as a display offset (password fields jump to the end)

`cursor_index` holds an editing byte offset (`field.rs:1474`). Rendering maps it through `offset_mapping.original_to_transformed`
before asking the paragraph (`winia/src/render/pass.rs:1182-1188`), but the keyboard path feeds the raw editing offset to
`visual_step` / `get_cursor_position` on the DISPLAY paragraph and writes the resulting target back as an editing offset
(`keyboard.rs:66-74`, `:119`, `:125`).

Repro: `PasswordTransformation` with `"ab"` (displayed as two bullets, 3 bytes each). Caret 0, press Right: `visual_step`
returns 3, `apply_ime_edit` floors it to `min(2)` = 2, so one key press jumps to the end. Up/Down column memory is wrong
the same way. The same entry point serves RTL visual navigation, so the impact is wider than password fields.

### H4. `shape()` is a no-op and the Filled variant rounds all four corners

Build resolves the shape and stores it in `TextFieldVisual` (`field.rs:1123-1125`), but the painter parameter is `_shape`
(`winia/src/render/text_field.rs:17`) and it always draws `RRect::new_rect_xy(rect, 4.0, 4.0)` (`:31`, `:62`, `:65`).
A caller-supplied shape therefore has no effect. M3's filled text field rounds only the TOP corners; the current code
rounds all four and the comment still says "top corners".

`TextFieldDefaults::shape()` (`winia/src/text/field.rs:21-24`) is also a single shape for both variants, while M3 has a
filled shape (top corners) and an outlined shape (all corners).

## 2. Medium-severity bugs

### M1. `replace_range` and `end_composition` skip the clamp/char-boundary defense

`TextChange::Deleted` and preedit insertion clamp and floor to char boundaries (`value.rs:115-124`, `field.rs:1545-1548`),
but these paths do not:

- Ctrl+X / Ctrl+V: `field.rs:682`, `:710`
- Backspace/Delete (plain and Ctrl+word): `field.rs:755`, `:760`, `:776`, `:781`, `:813`, `:829`, `:842`, `:857`
- `end_composition` deletes `composing_range` before any clamp (`value.rs:204`), although its comment says otherwise
- `TextChange::Inserted` calls `insert_str(min(index))` without a boundary or length clamp (`value.rs:111-113`), while
  `TextFieldValue` fields are `pub`, so a controlled parent can legitimately hand in `selection.end > text.len()`

Consequence: a stale selection panics inside `String::replace_range`/`insert_str` instead of degrading. A shared
clamped-range helper would remove the whole class.

### M2. A replaced callback can be skipped and the old closure keeps running

`ctx.changed` declares flags and numbers (`field.rs:281-296`); `on_value_change` and `on_search` are neither declared nor
part of the container group's comparison signature, and `kb_handler` is attached to that group's modifier
(`field.rs:1263-1270`). When a caller swaps only the closure and nothing else changes, the group Skips and the stale
closure stays active. Compose recomposes on a new lambda instance, so this is a behavioral deviation.

### M3. Home/End use `\n` instead of the laid-out line

`field.rs:926`, `:938` call `line_start`/`line_end`, which only look for `\n` (`edit.rs:48-67`). In soft-wrapped text
Compose's LINE_START/LINE_END are visual lines; here Home/End jump to the paragraph boundary.

### M4. Keyboard navigation degrades on a read-only field

The visual-navigation entry requires `display_focused && ime_edit_callback.is_some()` (`keyboard.rs:46-52`), but a
read-only field registers no IME callback (`field.rs:1586`). Its arrows therefore fall back to logical grapheme steps
(wrong direction in RTL) and its Up/Down use the `\n` approximation without column memory. Read-only fields should
navigate exactly like editable ones.

### M5. A disabled field still registers a registrar (needs Compose confirmation)

`disabled` gates the keyboard and IME (`field.rs:1245`, `:1503`, `:1586`), but `ctx.set_current_node_registrar(...)` is
unconditional (`field.rs:1493`), so the drag-selection path can still select a disabled field's text. Whether Compose
allows selection on a disabled TextField must be checked before changing this.

## 3. Compose gaps

`docs/text-field.md` (Differences from Compose) already lists some of these; the table marks which ones the review re-confirmed.

| Compose capability | Current state | Notes |
| --- | --- | --- |
| `keyboardOptions` (keyboardType / capitalization / autoCorrect) | absent | Cannot request numeric/email keyboards or control casing/correction |
| `keyboardActions` / `imeAction` | only `on_search` on Enter in a single-line field | No Done/Next/Go/Send/Previous |
| `inputTransformation` | absent | Edits are written directly to the `State`; no way to reject input inside the pipeline |
| `scrollState` / caret-follow scrolling | absent | See H1 |
| `contentPadding` (`TextFieldDefaults.contentPadding*`) and `decorationBox` | hard-coded padding; no decoration box | No dense layout, no custom container |
| full `textStyle` | only `font_size` | Weight, letter spacing, line height, colour not settable |
| `onTextLayout` | `on_text_layout` / `on_text_layout_shared` / `on_text_layout_with_layout` (2026-12-09) | The snapshot is the input paragraph's box; per-line queries come from the borrowed `TextLayout` |
| `selectionColors`, per-state text/container colours | per-state roles `text`/`focused_text`/`disabled_text`/`error_text` and `container`/`focused_container`/`disabled_container`/`error_container` (2026-12-09) | Resolved for text/container; `selectionColors` is the theme's `LOCAL_TEXT_SELECTION_COLORS`. The container fill is static, not animated (recorded deviation) |
| `supportingText` | `String` | Compose takes composable content |
| `TextFieldValue` offsets | UTF-8 bytes | Compose uses character indices; ported code needs conversion, and the docs should state it |
| BasicTextField2 / M3 1.4 state surface | absent | `TextFieldState`, `lineLimits`, `outputTransformation`, `decorator` have no counterpart |
| password semantics | masked text reported as `editableText` | No `contentType=Password`; Compose moved this to `BasicSecureTextField` |
| `cursorBrush`; full `interactionSource` | `Color` only; the source emits focus only | No gradient caret; no Press/Hover/Drag emission |
| line-limit validation | none | `max_lines(0)` and `min_lines > max_lines` are accepted |

## 4. Authoring-guide conformance

Conformant: module split with `tests.rs` beside the module; builder shape and `Option<FnOnce>` slots; explicit
`ctx.key(role)`; multi-pass measure with one direction resolution and a final mirror (`layout.rs:461-467`); hoisted
value/interaction source; `remember_coroutine_scope` instead of a bare spawn; role + `merge_descendants` declared
before the caller's modifier; colours derived from the theme.

Violations, highest first:

1. **§6.1 MUST — styling trio missing.** `TextFieldColors` exists (`winia/src/text/field.rs:41`), but there is no
   `TextFieldStylingScope`, no `TextFieldStyling`, and no `text_field_colors_with_styles`; build calls
   `filled_from_theme`/`outlined_from_theme` directly (`field.rs:322-327`). `component-authoring.md` lines 593-602 and
   checklist item at 1030 make this mandatory for every component with an `XColors` set.
2. **§2.2 — defaults bypassed.** `TextFieldDefaults` exists (`winia/src/text/field.rs:18-35`) but build derives the
   colours itself, creating a second token source; both variants also share one shape although M3 has two.
3. **§3.2 — callbacks not declared** (see M2).
4. **§2.4 — non-comparable dynamic parameter.** `offset_mapping` compares by `Arc::ptr_eq` (`winia/src/modifier/param_eq.rs:648-652`)
   while `filter()` allocates a new `Arc` every build, so a field with a visual transformation never Skips. `text-field.md`
   line 278 already records this as known.
5. **§2.4 — measure-time `peek` does not register a layout dependency.** `layout.rs:86-87` claims it does, but `peek` is
   `peek_untracked` (`winia/src/runtime/state.rs:643-645`). It currently works only because the progress is also read at
   compose time.
6. **§10 — `TEST_SERIAL` coverage.** 59 tests, 5 locks, while build pushes animations unconditionally.
7. **§11 — prelude registration.** `winia/src/lib.rs:217` exports only `TextField` and `TextFieldValue`;
   `TextFieldDefaults`, `TextFieldColors`, `TextFieldVariant`, `TextChange` are missing.
8. **§12 — documentation shape.** `docs/text-field.md` has no Sources (reference paths), no variants table, and no
   standalone Tests section; its line 273 ("no layout query API") is outdated.
9. Minor: component-specific types live in `winia/src/text/field.rs` rather than the component file, and the fields are
   `pub(crate)` rather than private.

## 5. Suggested fix order

1. Single line: set `soft_wrap = false` first, then add the horizontal offset and caret-into-view (H1).
2. Selection anchor: add anchor/head to `TextFieldValue` (or infer the shrinking end inside `MoveVisual`) and fix the
   four min/max sites in `field.rs` (H2).
3. Map offsets before and after the paragraph query in `keyboard.rs` (H3).
4. Use the shape in the painter and give Filled top-only/default and Outlined all-corner defaults (H4).
5. Add one `clamped_range` helper and use it for every `replace_range` and `end_composition` (M1).
6. Make callbacks comparable or declared (M2); route Home/End through the laid-out line range (M3); relax the
   read-only navigation entry condition (M4).

## 6. Fix log (2026-12-03)

| Finding | Commit | Regression test |
| --- | --- | --- |
| H1 single line wraps, clips, loses the caret | `d3ed0f0` nowrap + `661d7f1` horizontal window | `single_line_keeps_a_caret_position_for_long_text`, `a_long_single_line_scrolls_its_caret_into_view` |
| H2 Shift+Arrow cannot shrink | `53c71f7` | `shift_arrows_shrink_a_selection_in_a_text_field` |
| H3 editing vs display offsets | `fdb95a5` | `a_password_field_steps_one_character_at_a_time` |
| H4 `shape()` ignored, Filled rounds all corners | `9f41377` | `the_painter_honours_the_container_shape` |
| M1 unclamped `replace_range` / `end_composition` | `6efd043` | `an_out_of_range_selection_does_not_panic` |
| M3 Home/End on `\n` | `2a29d90` | `home_lands_on_the_visual_line_start` |
| M4 read-only navigation | `6187f92` | `a_read_only_field_moves_the_caret_but_refuses_edits`, `a_read_only_field_refuses_an_accessibility_set_text` |
| M2 stale closure on Skip | `25eb421` | `adding_on_search_re_enters_the_group` (see the correction below) |
| §4.1 styling trio + §4.7 prelude exports | `2492947` | `a_text_field_styling_reaches_the_container`, `the_build_resolves_its_colours_through_the_styling` |
| §4.6 TEST_SERIAL, §4.8 doc structure, §4.2 shape source | `81919b8` | the text_field suite still holds; the guard sits in the shared compose helpers |

Corrections to the review, from implementing the fixes:

- **M2 was overstated.** A container group Skips only when its slot is Clean, and every harness
  reachable from a test leaves the field's slot Dirty, so the stale-closure scenario could not be
  reproduced end to end. `on_search`'s presence is still worth declaring (it selects between
  "fire" and "only swallow" for a single-line Enter, and section 3.2 of the guide requires
  flag-shaped branch controls to be declared), but the commit records it as preventive.
- **H1 needed two changes, not one.** Nowrap alone keeps every offset addressable; the caret only
  becomes visible once the paint origin slides, so the horizontal window is part of the fix.
- **M4 reversed an earlier decision, deliberately.** A read-only field now registers the commit
  channel (movement only). The earlier "read-only registers no IME callback at all" rule existed
  because the channel was the only way to edit; the callback now refuses every edit, and
  `set_text_node_by_id` walks to the container's visual to refuse a programmatic SetText.

Still open: the Compose API gaps in section 3 (keyboardOptions/actions beyond `on_search`,
decorationBox, full textStyle, the remaining per-state affix/icon roles, composable
supportingText, BasicTextField2 surface, password semantics, cursorBrush), and the §4.2 point that
`build` still derives its defaults rather than going through `TextFieldDefaults` (the styling helper
now owns the derivation, so only the indirection is left). Everything else in section 4 is done.

## 7. Verification status

- Code-verified by line reading: H1, H2, H3, H4, M1, M2, M3, M4, and all §4 violations.
- Confirmed by running tests: `text_field` 71 at `661d7f1`; every fix above has a test that fails
  with the change reverted (recorded per commit).
- Needs a Compose-source check before changing behavior: M5 (selection on a disabled field), error semantics with no
  supporting text (`field.rs:1074-1078`), and the default value of M3's `errorTextColor`.
- Not reproduced end-to-end by a test during the review (mechanism is unambiguous in the cited code): H1, H3.