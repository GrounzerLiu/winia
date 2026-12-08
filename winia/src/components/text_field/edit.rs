// ═══════════════════════════════════════════════════════════
// Word boundaries (aligned with Compose TextFieldPreparedSelection's getWordStart/
// getWordEnd semantics — a word char = letterOrDigit, not UAX#29 word rules:
// the latter treats "a.b" as one word, while Compose breaks at punctuation)
// ═══════════════════════════════════════════════════════════

/// Word char (matches Compose `Character.isLetterOrDigit`)
pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// Byte offset where the previous word starts (Compose getWordStart:
/// first skip non-word chars before `pos`, then skip word chars back to the word start)
pub(crate) fn word_prev(text: &str, pos: usize) -> usize {
    let ci: Vec<(usize, char)> = text.char_indices().collect();
    let pos = pos.min(text.len());
    // First char whose byte offset >= pos (pos may fall inside a char — start from that char)
    let mut idx = ci.partition_point(|(b, _)| *b < pos);
    // Skip non-word chars at the word end
    while idx > 0 && !is_word_char(ci[idx - 1].1) {
        idx -= 1;
    }
    // Skip word chars back to the word start
    while idx > 0 && is_word_char(ci[idx - 1].1) {
        idx -= 1;
    }
    ci.get(idx).map(|(b, _)| *b).unwrap_or(0)
}

/// Byte offset where the next word starts (Compose getWordEnd:
/// first skip the current word's chars to its end, then skip whitespace to the next word start)
pub(crate) fn word_next(text: &str, pos: usize) -> usize {
    let ci: Vec<(usize, char)> = text.char_indices().collect();
    let pos = pos.min(text.len());
    let mut idx = ci.partition_point(|(b, _)| *b < pos);
    // Skip the current word's word chars (pos mid-word → word end)
    while idx < ci.len() && is_word_char(ci[idx].1) {
        idx += 1;
    }
    // Skip whitespace/punctuation (to the next word start)
    while idx < ci.len() && !is_word_char(ci[idx].1) {
        idx += 1;
    }
    ci.get(idx).map(|(b, _)| *b).unwrap_or(text.len())
}

/// Line start (`\n` approximation — used when no layout info is available; same semantics as caret_prev_line)
pub(crate) fn line_start(text: &str, pos: usize) -> usize {
    let bytes = text.as_bytes();
    let pos = pos.min(bytes.len());
    bytes[..pos]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0)
}

/// Line end (excluding the newline; pos sits before the line's newline — aligned with Compose LINE_END semantics)
pub(crate) fn line_end(text: &str, pos: usize) -> usize {
    let bytes = text.as_bytes();
    let pos = pos.min(bytes.len());
    bytes[pos..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| pos + i)
        .unwrap_or(bytes.len())
}

/// Compose `moveCursorPrevByParagraph`: the paragraph's start, or the previous paragraph's start
/// when the caret already sits on one. Paragraphs are separated by `\n` (`findParagraphStart`);
/// the fallback path has no layout query, so a soft-wrapped line is not its own paragraph here.
pub(crate) fn paragraph_prev(text: &str, pos: usize) -> usize {
    let start = line_start(text, pos);
    if start == pos && start != 0 {
        line_start(text, start - 1)
    } else {
        start
    }
}

/// Compose `moveCursorNextByParagraph`: the paragraph's end, or the next paragraph's end when the
/// caret already sits on one (`findParagraphEnd`).
pub(crate) fn paragraph_next(text: &str, pos: usize) -> usize {
    let end = line_end(text, pos);
    if end == pos && end != text.len() {
        line_end(text, end + 1)
    } else {
        end
    }
}

/// Whether `c` extends an emoji sequence backwards (Compose consults EmojiCompat for this).
fn is_emoji_sequence_extension(c: char) -> bool {
    matches!(
        c as u32,
        0xFE0E | 0xFE0F               // variation selectors
            | 0x1F3FB..=0x1F3FF        // skin tones
            | 0x20E3                   // combining enclosing keycap
            | 0xE0020..=0xE007F        // tag characters
            | 0x200D                   // zero-width joiner
    )
}

/// A regional indicator (one half of a flag emoji).
fn is_regional_indicator(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

/// The start of the code point or emoji sequence before `pos` (Compose's
/// `findCodePointOrEmojiStartBefore`).
///
/// Compose asks EmojiCompat for the start of an emoji the caret sits inside and falls back to the
/// code point before `pos`. winia has no emoji table; the same boundary comes from extending one
/// code point backwards over the sequence parts: variation selectors, skin tones, keycaps, tag
/// characters, a regional-indicator pair and the ZWJ chain around it. A combining mark that is not
/// part of such a sequence is a code point of its own, which is exactly the difference to grapheme
/// deletion (Compose deletes it alone; a grapheme step would take its base with it).
pub(crate) fn prev_code_point_or_emoji(text: &str, pos: usize) -> usize {
    let mut start = text[..pos]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0);
    loop {
        let Some(current) = text[start..].chars().next() else {
            break;
        };
        let Some((previous_start, previous)) = text[..start].char_indices().next_back() else {
            break;
        };
        let joined = is_emoji_sequence_extension(current)
            || (is_regional_indicator(current) && is_regional_indicator(previous))
            // A ZWJ belongs to the emoji before it; the next round then takes that emoji itself.
            || previous == '\u{200D}';
        if !joined {
            break;
        }
        start = previous_start;
    }
    start
}

// Clipboard reads and writes live in `crate::clipboard`.
