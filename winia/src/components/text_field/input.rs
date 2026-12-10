//! Input transformations — Compose's `InputTransformation` and `TextFieldBuffer`.
//!
//! The reference hands the transformation a mutable `TextFieldBuffer` (text, selection,
//! `originalValue`, `replace`/`insert`/`delete`, `setSelection`, `revertAllChanges`). winia models
//! that subset: mutate the buffer to rewrite the edit, call `revert_all_changes()` to reject it.
//! A preedit (composing text) is NOT transformed: rewriting the composing run would desynchronise
//! the IME, so only committed edits, keyboard edits and pasted text run the filter.

use super::*;

/// The buffer an [`InputTransformation`] edits: the edit's candidate value plus the value before
/// the edit (Compose's `TextFieldBuffer` / `originalValue`).
pub struct TextFieldBuffer {
    original: TextFieldValue,
    value: TextFieldValue,
}

impl TextFieldBuffer {
    pub(crate) fn new(original: TextFieldValue, value: TextFieldValue) -> Self {
        Self { original, value }
    }

    pub(crate) fn into_value(self) -> TextFieldValue {
        self.value
    }

    /// The text before the edit (Compose's `originalValue`).
    pub fn original_text(&self) -> &str {
        &self.original.text
    }

    /// The text the edit proposes (after any change already made to this buffer).
    pub fn text(&self) -> &str {
        &self.value.text
    }

    /// The candidate selection, in editing byte offsets.
    pub fn selection(&self) -> Range<usize> {
        self.value.selection.clone()
    }

    /// Whether the buffer differs from the value before the edit.
    pub fn has_changes(&self) -> bool {
        self.value != self.original
    }

    /// Set the candidate selection (an out-of-range or mid-character edge is clamped).
    /// `start` is the anchor, `end` the active end (ordered, like Compose's TextSelection).
    pub fn set_selection(&mut self, start: usize, end: usize) {
        self.value.selection = clamped_selection(&self.value.text, &(start..end));
    }

    /// Replace `range` with `text`, keeping the selection right of the edit in step with the
    /// length change; a selection inside the range collapses to the edit's end (Compose's buffer
    /// behaves the same way).
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let range = clamped_range(&self.value.text, range.start, range.end);
        let removed = range.len();
        self.value.text.replace_range(range.clone(), text);
        let inserted = text.len();
        let adjust = |position: usize| {
            if position <= range.start {
                position
            } else if position >= range.end {
                position + inserted - removed
            } else {
                range.start + inserted
            }
        };
        let start = adjust(self.value.selection.start);
        let end = adjust(self.value.selection.end);
        self.value.selection = start..end;
    }

    /// Insert `text` at `index`.
    pub fn insert(&mut self, index: usize, text: &str) {
        self.replace(index..index, text);
    }

    /// Delete `range`.
    pub fn delete(&mut self, range: Range<usize>) {
        self.replace(range, "");
    }

    /// Discard every change: Compose's `revertAllChanges()`, i.e. rejecting the edit.
    pub fn revert_all_changes(&mut self) {
        self.value = self.original.clone();
    }
}

/// Compose's `InputTransformation`: rewrites (or rejects) the user edit about to be committed.
///
/// Wrap a closure with [`InputTransformation::new`]; the buffer is mutated in place and
/// `revert_all_changes()` rejects the edit:
///
/// ```ignore
/// TextField::new(value).input_transformation(InputTransformation::new(|buffer| {
///     if buffer.text().chars().count() > 8 {
///         buffer.revert_all_changes();
///     }
/// }))
/// ```
#[derive(Clone)]
pub struct InputTransformation {
    filter: std::sync::Arc<dyn for<'a> Fn(&'a mut TextFieldBuffer) + Send + Sync>,
}

impl InputTransformation {
    /// Wrap a buffer filter as an input transformation (Compose's fun interface).
    pub fn new(filter: impl Fn(&mut TextFieldBuffer) + Send + Sync + 'static) -> Self {
        Self {
            filter: std::sync::Arc::new(filter),
        }
    }

    pub(crate) fn transform_input(&self, buffer: &mut TextFieldBuffer) {
        (self.filter)(buffer);
    }
}

/// Compose `InputTransformation.maxLengthReject()`: reject an edit that would exceed `max_chars`.
pub fn max_length_reject(max_chars: usize) -> InputTransformation {
    InputTransformation::new(move |buffer: &mut TextFieldBuffer| {
        if buffer.text().chars().count() > max_chars {
            buffer.revert_all_changes();
        }
    })
}

/// Compose `InputTransformation.maxLengthTrim()`: truncate an over-long edit to `max_chars`.
pub fn max_length_trim(max_chars: usize) -> InputTransformation {
    InputTransformation::new(move |buffer: &mut TextFieldBuffer| {
        if buffer.text().chars().count() > max_chars {
            let end = buffer
                .text()
                .char_indices()
                .nth(max_chars)
                .map(|(index, _)| index)
                .unwrap_or(buffer.text().len());
            let kept = buffer.text()[..end].to_owned();
            let len = buffer.text().len();
            buffer.replace(0..len, &kept);
        }
    })
}

/// Compose `InputTransformation.allCaps()`: upper-case the edit.
pub fn all_caps() -> InputTransformation {
    InputTransformation::new(move |buffer: &mut TextFieldBuffer| {
        let upper = buffer.text().to_uppercase();
        if upper != buffer.text() {
            let len = buffer.text().len();
            buffer.replace(0..len, &upper);
        }
    })
}
