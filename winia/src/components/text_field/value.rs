use super::*;

// ═══════════════════════════════════════════════════════════
// TextFieldValue — text input state
// ═══════════════════════════════════════════════════════════

/// Text input state (aligned with Compose TextFieldValue)
#[derive(Clone, PartialEq)]
pub struct TextFieldValue {
    pub text: String,
    /// Cursor/selection range (start == end means no selection, caret only). The range is
    /// stored ORDERED: `start` is the anchor, `end` is the active (caret) end — a reversed
    /// selection (`end < start`, Compose `TextRange.reversed`) keeps its direction instead
    /// of being normalized away. Readers that need the covered span normalize with min/max.
    pub selection: Range<usize>,
    /// IME composing range (byte range of the preedit text within `text`, None means no composition)
    pub composing_range: Option<Range<usize>>,
}

impl TextFieldValue {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let len = text.len();
        Self {
            text,
            selection: len..len,
            composing_range: None,
        }
    }

    /// The selection's anchor (fixed) end — `selection.start` in stored order.
    pub fn selection_anchor(&self) -> usize {
        self.selection.start
    }

    /// The selection's active (caret) end — `selection.end` in stored order.
    pub fn selection_active(&self) -> usize {
        self.selection.end
    }

    /// Whether the selection reads forward (active end at or after the anchor). A collapsed
    /// caret is forward by convention.
    pub fn selection_is_forward(&self) -> bool {
        self.selection.end >= self.selection.start
    }

    /// Apply a committed IME edit. The caller removes any active preedit first; this method only
    /// changes committed text and the selection.
    pub(crate) fn apply_ime_edit(&mut self, edit: &crate::layout::node::ImeEdit) {
        let len = self.text.len();
        let selection_start = self.selection.start.min(self.selection.end).min(len);
        let selection_end = self.selection.start.max(self.selection.end).min(len);

        match edit {
            crate::layout::node::ImeEdit::Commit(text) => {
                self.text
                    .replace_range(selection_start..selection_end, text);
                let caret = selection_start + text.len();
                self.selection = caret..caret;
            }
            crate::layout::node::ImeEdit::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => {
                let start = self
                    .text
                    .floor_char_boundary(selection_start.saturating_sub(*before_bytes));
                let end = self
                    .text
                    .floor_char_boundary((selection_end + *after_bytes).min(len));
                if start < end {
                    self.text.replace_range(start..end, "");
                }
                self.selection = start..start;
            }
            crate::layout::node::ImeEdit::Replace(text) => {
                self.text = text.clone();
                let end = self.text.len();
                self.selection = end..end;
            }
            crate::layout::node::ImeEdit::SetSelection { start, end } => {
                // Ordered: `start` is the anchor, `end` the active end (Compose's
                // TextSelection), so a reversed selection keeps its direction.
                let start = self.text.floor_char_boundary((*start).min(len));
                let end = self.text.floor_char_boundary((*end).min(len));
                self.selection = start..end;
            }
            crate::layout::node::ImeEdit::MoveVisual {
                target,
                extend,
                backward,
            } => {
                let target = self.text.floor_char_boundary((*target).min(len));
                self.selection = if *extend {
                    extend_toward(&self.selection, target)
                } else {
                    target..target
                };
                let _ = backward;
            }
        }
        self.composing_range = None;
    }
}

/// Extend the selection by moving its ACTIVE end to `target`, keeping the anchor fixed.
/// The stored range is ordered (start = anchor, end = active), so the result is simply
/// `anchor..target` — reversed when the active end sits before the anchor. Moving inward
/// shrinks the selection; a collapsed caret (anchor == active) starts an extension in
/// whichever direction `target` lies. Callers compute `target` by stepping from the active
/// end (`selection.end` in stored order).
pub(crate) fn extend_toward(
    selection: &std::ops::Range<usize>,
    target: usize,
) -> std::ops::Range<usize> {
    selection.start..target
}

/// Description of a text change
#[derive(Clone)]
pub enum TextChange {
    Inserted { index: usize, text: String },
    Deleted { range: Range<usize> },
}

impl TextChange {
    pub fn apply_to(&self, value: &mut TextFieldValue) {
        match self {
            TextChange::Inserted { index, text } => {
                // With a selection: delete the selection first, then insert (replacement semantics — the legacy v1
                // Ime::Commit did Deleted then Inserted; typing into selected text
                // must replace the selection instead of keeping it)
                let selection =
                    clamped_range(&value.text, value.selection.start, value.selection.end);
                if selection.start != selection.end {
                    value.text.replace_range(selection.clone(), "");
                    value.selection = selection.start..selection.start;
                } else {
                    value.selection = selection.start..selection.start;
                }
                // Insert position = the caret after deleting the selection (the index argument is the original selection.start —
                // with a reversed selection it exceeds the post-delete length, so the post-delete caret wins); the insert point must also fall on a character boundary.
                let pos = value
                    .text
                    .floor_char_boundary(value.selection.start.min(*index));
                value.text.insert_str(pos, text);
                value.selection = (pos + text.len())..(pos + text.len());
            }
            TextChange::Deleted { range } => {
                // Defensive clamp (§5.4): a stale selection/IME/registrar range may be out of bounds
                // or land inside a multibyte character — align to char boundaries and clamp to the text length before draining,
                // otherwise the string boundary panics
                let len = value.text.len();
                let s = value.text.floor_char_boundary(range.start.min(len));
                let e = value.text.floor_char_boundary(range.end.min(len).max(s));
                if s < e {
                    value.text.drain(s..e);
                }
                value.selection = s..s;
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════
// UndoManager — undo/redo (aligned with a simplified Compose UndoManager)
// ═══════════════════════════════════════════════════════════

/// The kind of edit a typing run consists of. Compose merges only same-type edits; deletions also
/// have a direction (Backspace deletes backward, Delete forward).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UndoRunKind {
    Insert,
    DeleteBackward,
    DeleteForward,
}

/// Compose `SNAPSHOTS_INTERVAL_MILLIS`: edits further apart than this start a new undo entry.
const UNDO_MERGE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// Undo/redo (aligned with Compose UndoManager core semantics, implemented as a dual stack:
/// - `push` records the pre-edit state; for identical text it only updates the selection (cursor moves merge)
/// - `push_typing` also merges a contiguous run of one kind of typing edit into the run's first
///   snapshot (Compose's staging `TextUndoOperation::merge`: same kind and direction, caret still at
///   the previous edit's edge, no newline insertion, within `UNDO_MERGE_INTERVAL`)
/// - A new edit clears the redo stack (typing after undo discards the redo branch)
/// - undo/redo requires the caller to pass in the "current state" (the current state lives in the caller, not in the stacks —
///   the dual stack lets redo return exactly to the pre-undo state)
/// - Capped at 100 entries, oldest dropped beyond that)
#[derive(Default)]
pub(crate) struct UndoManager {
    pub(crate) undo_stack: Vec<(String, Range<usize>, Option<Range<usize>>)>,
    pub(crate) redo_stack: Vec<(String, Range<usize>, Option<Range<usize>>)>,
    /// The open typing run and the time of its last edit.
    run: Option<(UndoRunKind, std::time::Instant)>,
}

pub(crate) const UNDO_MAX_SNAPSHOTS: usize = 100;

impl UndoManager {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Call before an edit that must not merge (paste, cut, IME completion, a menu command):
    /// records a (text, selection, composing_range) snapshot and closes any open typing run.
    pub(crate) fn push(
        &mut self,
        text: &str,
        selection: &Range<usize>,
        composing: Option<Range<usize>>,
    ) {
        self.push_snapshot(text, selection, composing);
        self.run = None;
    }

    /// Call before a typing edit (character insert, Backspace, Delete). A run of the same kind
    /// that continues the previous edit merges into the run's first snapshot; anything else
    /// records a new entry.
    pub(crate) fn push_typing(
        &mut self,
        text: &str,
        selection: &Range<usize>,
        composing: Option<Range<usize>>,
        kind: UndoRunKind,
    ) {
        self.push_typing_at(text, selection, composing, kind, std::time::Instant::now());
    }

    /// `push_typing` with an injectable clock, so a test can prove the interval boundary.
    pub(crate) fn push_typing_at(
        &mut self,
        text: &str,
        selection: &Range<usize>,
        composing: Option<Range<usize>>,
        kind: UndoRunKind,
        now: std::time::Instant,
    ) {
        let merges = match (self.run, self.undo_stack.last()) {
            (Some((run_kind, at)), Some(last)) => {
                run_kind == kind
                    && now.saturating_duration_since(at) < UNDO_MERGE_INTERVAL
                    && continues_last_edit(last, text, selection, kind)
            }
            _ => false,
        };
        if merges {
            self.run = Some((kind, now));
        } else {
            self.push_snapshot(text, selection, composing);
            self.run = Some((kind, now));
        }
    }

    fn push_snapshot(
        &mut self,
        text: &str,
        selection: &Range<usize>,
        composing: Option<Range<usize>>,
    ) {
        if let Some(last) = self.undo_stack.last_mut()
            && last.0 == text
        {
            // Same text: only update selection and composing (cursor moves / composition changes do not create a new entry)
            last.1 = selection.clone();
            last.2 = composing;
            return;
        }
        self.undo_stack
            .push((text.to_string(), selection.clone(), composing));
        self.redo_stack.clear();
        if self.undo_stack.len() > UNDO_MAX_SNAPSHOTS {
            self.undo_stack.remove(0);
        }
    }

    /// Undo: pushes the current state onto the redo stack and returns the previous snapshot
    pub(crate) fn undo(
        &mut self,
        current: (String, Range<usize>, Option<Range<usize>>),
    ) -> Option<(String, Range<usize>, Option<Range<usize>>)> {
        self.run = None;
        let s = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(s)
    }

    /// Redo: pushes the current state onto the undo stack and returns the redo snapshot
    pub(crate) fn redo(
        &mut self,
        current: (String, Range<usize>, Option<Range<usize>>),
    ) -> Option<(String, Range<usize>, Option<Range<usize>>)> {
        self.run = None;
        let s = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        Some(s)
    }
}

/// Whether `text` is the last snapshot's text plus this run's previous edit, i.e. the edit
/// continues contiguously (Compose: an insertion must continue from the insertion end; a deletion
/// must keep its direction and boundary).
fn continues_last_edit(
    last: &(String, Range<usize>, Option<Range<usize>>),
    text: &str,
    selection: &Range<usize>,
    kind: UndoRunKind,
) -> bool {
    let previous = &last.0;
    // A replace (the edit deletes a selection) is never mergeable, and a run starts from a caret.
    if last.1.start != last.1.end || selection.start != selection.end {
        return false;
    }
    let caret = last.1.start;
    let Some(prefix) = previous.get(..caret) else {
        return false;
    };
    match kind {
        UndoRunKind::Insert => {
            if text.len() <= previous.len() {
                return false;
            }
            let inserted = text.len() - previous.len();
            let Some(added) = text.get(caret..caret + inserted) else {
                return false;
            };
            // Compose never merges a hard line break into a typing run.
            if added.contains('\n') {
                return false;
            }
            selection.start == caret + inserted
                && text.starts_with(prefix)
                && text.get(caret + inserted..) == previous.get(caret..)
        }
        UndoRunKind::DeleteBackward => {
            if text.len() >= previous.len() {
                return false;
            }
            let removed = previous.len() - text.len();
            let Some(boundary) = caret.checked_sub(removed) else {
                return false;
            };
            let (Some(before), Some(after)) = (previous.get(..boundary), previous.get(caret..))
            else {
                return false;
            };
            selection.start == boundary && text == format!("{before}{after}")
        }
        UndoRunKind::DeleteForward => {
            if text.len() >= previous.len() {
                return false;
            }
            let removed = previous.len() - text.len();
            let Some(boundary) = caret.checked_add(removed) else {
                return false;
            };
            let (Some(before), Some(after)) = (previous.get(..caret), previous.get(boundary..))
            else {
                return false;
            };
            selection.start == caret && text == format!("{before}{after}")
        }
    }
}

/// Ends the composition (deletes the composing text and collapses the selection — aligned with Compose
/// `FinishComposingTextCommand`: remove the composing text before keyboard edits, otherwise
/// pinyin Commit leaves preedit text behind in the body). The clamp guards against out-of-bounds deletion after the composition.
pub(crate) fn end_composition(val: &mut TextFieldValue) {
    if let Some(comp) = val.composing_range.clone() {
        // A controlled parent can rewrite the text on every `on_value_change` (preedit notifies
        // each update), so the stored range may already be stale: clamp and align BEFORE deleting.
        let comp = clamped_range(&val.text, comp.start, comp.end);
        let len = comp.len();
        val.text.replace_range(comp.clone(), "");
        let lo = val.selection.start.min(val.selection.end);
        let shift = len.min(lo.saturating_sub(comp.start));
        val.selection =
            (val.selection.start - shift)..(val.selection.end - shift.min(val.selection.end));
        val.composing_range = None;
        let text_len = val.text.len();
        val.selection = clamped_selection(&val.text, &val.selection);
        debug_assert!(val.selection.end <= text_len);
    }
}

/// One byte range inside `text`, on character boundaries, ordered and clamped.
///
/// `String::replace_range`/`drain` panic on an out-of-range or mid-character index, and a text
/// field's ranges come from several sources (a stale selection, the registrar, IME composition, a
/// controlled parent's rewrite). Every mutation goes through this shape so a stale range degrades
/// to an edit instead of a crash.
pub(crate) fn clamped_range(text: &str, start: usize, end: usize) -> Range<usize> {
    let len = text.len();
    // A selection may be REVERSED (anchor after caret); normalise before clamping, or a reversed
    // range would collapse to the empty range at its end.
    let (start, end) = (start.min(end), start.max(end));
    let a = text.floor_char_boundary(start.min(len));
    let b = text.floor_char_boundary(end.min(len));
    a..b.max(a)
}

/// Like [`clamped_range`] but order-preserving: a reversed selection (anchor after active)
/// stays reversed, so clamping a stored selection does not lose its direction. Mutation
/// sites that operate on the covered span keep using `clamped_range`.
pub(crate) fn clamped_selection(text: &str, selection: &Range<usize>) -> Range<usize> {
    let clamped = clamped_range(text, selection.start, selection.end);
    if selection.start > selection.end {
        clamped.end..clamped.start
    } else {
        clamped
    }
}

/// Delete the selection, or one code point or emoji sequence before the caret.
///
/// Compose's `DELETE_PREV_CHAR` steps to `findCodePointOrEmojiStartBefore`; winia extends one code
/// point over the emoji sequence parts because it has no emoji table (see
/// `prev_code_point_or_emoji`).
pub(crate) fn delete_prev_char(val: &mut TextFieldValue) {
    let selection = clamped_range(&val.text, val.selection.start, val.selection.end);
    if selection.start != selection.end {
        val.text.replace_range(selection.clone(), "");
        val.selection = selection.start..selection.start;
        return;
    }
    let caret = selection.start;
    if caret == 0 {
        return;
    }
    let prev = prev_code_point_or_emoji(&val.text, caret);
    val.text.replace_range(prev..caret, "");
    val.selection = prev..prev;
}

/// Delete the selection, or one grapheme after the caret (Compose `DELETE_NEXT_CHAR`).
pub(crate) fn delete_next_char(val: &mut TextFieldValue) {
    let selection = clamped_range(&val.text, val.selection.start, val.selection.end);
    if selection.start != selection.end {
        val.text.replace_range(selection.clone(), "");
        val.selection = selection.start..selection.start;
        return;
    }
    let caret = selection.start;
    if caret >= val.text.len() {
        return;
    }
    let next = val.text[caret..]
        .grapheme_indices(true)
        .map(|(index, _)| caret + index)
        .nth(1)
        .unwrap_or(val.text.len());
    val.text.replace_range(caret..next, "");
    val.selection = caret..caret;
}

/// Delete the selection, or everything from the caret to the end of its `\n` line.
///
/// Compose's `DELETE_TO_LINE_END` uses the laid-out line; this fallback path has no layout, so a
/// soft-wrapped line is deleted to its paragraph end (the same approximation as Home/End here).
pub(crate) fn delete_to_line_end(val: &mut TextFieldValue) {
    let selection = clamped_range(&val.text, val.selection.start, val.selection.end);
    if selection.start != selection.end {
        val.text.replace_range(selection.clone(), "");
        val.selection = selection.start..selection.start;
        return;
    }
    let end = line_end(&val.text, selection.start);
    if end > selection.start {
        val.text.replace_range(selection.start..end, "");
        val.selection = selection.start..selection.start;
    }
}

#[cfg(test)]
mod ime_edit_tests {
    use super::*;
    use crate::layout::node::ImeEdit;

    #[test]
    fn replace_replaces_the_whole_text_and_puts_the_caret_at_the_end() {
        let mut value = TextFieldValue::new("hello");
        value.selection = 1..3;
        value.composing_range = Some(1..2);
        value.apply_ime_edit(&ImeEdit::Replace("world!".to_owned()));
        assert_eq!(value.text, "world!");
        assert_eq!(value.selection, 6..6);
        assert!(
            value.composing_range.is_none(),
            "a full replace ends the composition"
        );
    }

    #[test]
    fn commit_replaces_the_selection() {
        let mut value = TextFieldValue::new("hello world");
        value.selection = 6..11;
        value.apply_ime_edit(&ImeEdit::Commit("there".to_owned()));
        assert_eq!(value.text, "hello there");
        assert_eq!(value.selection, 11..11);
    }

    #[test]
    fn an_empty_commit_deletes_the_selection() {
        let mut value = TextFieldValue::new("hello world");
        value.selection = 5..11;
        value.apply_ime_edit(&ImeEdit::Commit(String::new()));
        assert_eq!(value.text, "hello");
        assert_eq!(value.selection, 5..5);
    }

    #[test]
    fn delete_surrounding_deletes_around_the_caret() {
        let mut value = TextFieldValue::new("hello world");
        value.selection = 5..5;
        value.apply_ime_edit(&ImeEdit::DeleteSurrounding {
            before_bytes: 2,
            after_bytes: 2,
        });
        assert_eq!(value.text, "helorld");
        assert_eq!(value.selection, 3..3);
    }

    #[test]
    fn delete_surrounding_clamps_at_the_edges() {
        let mut value = TextFieldValue::new("hello");
        value.selection = 5..5;
        value.apply_ime_edit(&ImeEdit::DeleteSurrounding {
            before_bytes: 99,
            after_bytes: 0,
        });
        assert_eq!(value.text, "");

        let mut value = TextFieldValue::new("hello");
        value.selection = 0..0;
        value.apply_ime_edit(&ImeEdit::DeleteSurrounding {
            before_bytes: 0,
            after_bytes: 99,
        });
        assert_eq!(value.text, "");
    }

    #[test]
    fn delete_surrounding_does_not_split_a_multibyte_character() {
        let mut value = TextFieldValue::new("año");
        value.selection = 3..3;
        value.apply_ime_edit(&ImeEdit::DeleteSurrounding {
            before_bytes: 1,
            after_bytes: 0,
        });
        assert_eq!(value.text, "ao");
        assert_eq!(value.selection, 1..1);
    }
}
