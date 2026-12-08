use super::*;

// ═══════════════════════════════════════════════════════════
// TextFieldValue — text input state
// ═══════════════════════════════════════════════════════════

/// Text input state (aligned with Compose TextFieldValue)
#[derive(Clone, PartialEq)]
pub struct TextFieldValue {
    pub text: String,
    /// Cursor/selection range (start == end means no selection, caret only)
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
                let start = self.text.floor_char_boundary((*start).min(len));
                let end = self.text.floor_char_boundary((*end).min(len));
                self.selection = start.min(end)..start.max(end);
            }
            crate::layout::node::ImeEdit::MoveVisual {
                target,
                extend,
                backward,
            } => {
                let target = self.text.floor_char_boundary((*target).min(len));
                self.selection = if *extend {
                    extend_toward(&self.selection, target, *backward)
                } else {
                    target..target
                };
            }
        }
        self.composing_range = None;
    }
}

/// Move one selection edge toward `target` and keep the opposite edge.
///
/// `backward` is the move's direction (Left/Up vs Right/Down), not a property of the range: a
/// backward move carries the range's END and a forward move carries its START, so moving INWARD
/// shrinks the selection instead of `min..max` leaving it unchanged. The two edges coincide for a
/// collapsed caret, which is how a fresh Shift press starts an extension.
pub(crate) fn extend_toward(
    selection: &std::ops::Range<usize>,
    target: usize,
    backward: bool,
) -> std::ops::Range<usize> {
    let start = selection.start.min(selection.end);
    let end = selection.start.max(selection.end);
    if backward {
        if target <= start {
            target..end
        } else {
            start..target
        }
    } else if target >= end {
        start..target
    } else {
        target..end
    }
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

/// Undo/redo (aligned with Compose UndoManager core semantics, implemented as a dual stack:
/// - `push` records the pre-edit state; for identical text it only updates the selection (cursor moves merge)
/// - A new edit clears the redo stack (typing after undo discards the redo branch)
/// - undo/redo requires the caller to pass in the "current state" (the current state lives in the caller, not in the stacks —
///   the dual stack lets redo return exactly to the pre-undo state)
/// - Capped at 100 entries, oldest dropped beyond that)
#[derive(Default)]
pub(crate) struct UndoManager {
    pub(crate) undo_stack: Vec<(String, Range<usize>, Option<Range<usize>>)>,
    pub(crate) redo_stack: Vec<(String, Range<usize>, Option<Range<usize>>)>,
}

pub(crate) const UNDO_MAX_SNAPSHOTS: usize = 100;

impl UndoManager {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Call before an edit: records a (text, selection, composing_range) snapshot; a new edit discards the redo branch
    pub(crate) fn push(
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
        let s = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(s)
    }

    /// Redo: pushes the current state onto the undo stack and returns the redo snapshot
    pub(crate) fn redo(
        &mut self,
        current: (String, Range<usize>, Option<Range<usize>>),
    ) -> Option<(String, Range<usize>, Option<Range<usize>>)> {
        let s = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        Some(s)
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
        let shift = len.min(val.selection.start.saturating_sub(comp.start));
        val.selection =
            (val.selection.start - shift)..(val.selection.end - shift.min(val.selection.end));
        val.composing_range = None;
        let text_len = val.text.len();
        val.selection = clamped_range(&val.text, val.selection.start, val.selection.end);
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
