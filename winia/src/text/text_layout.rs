use crate::text::Paragraph;
use skia_safe::Rect;
use skia_safe::textlayout::TextDirection;
use std::ops::Range;

/// The smallest rectangle covering every measured box, or `None` when there are none.
fn union_of(boxes: &[skia_safe::textlayout::TextBox]) -> Option<Rect> {
    let first = boxes.first()?;
    let mut rect = first.rect;
    for b in &boxes[1..] {
        rect = Rect::new(
            rect.left.min(b.rect.left),
            rect.top.min(b.rect.top),
            rect.right.max(b.rect.right),
            rect.bottom.max(b.rect.bottom),
        );
    }
    Some(rect)
}

/// Caret and hit-test geometry over a laid-out [`Paragraph`].
///
/// The paragraph is the only source of truth: it knows how many content bytes it maps, so there is
/// no caller-supplied length to disagree with. It used to take one — `render` passed
/// `content.len()`, the pointer and IME paths passed `0` and the IME path passed a map-entry count —
/// and a `0` turned every caret query into "the first cluster", silently parking the caret at the
/// start of a non-empty field (measured: a 3-byte "abc" reported x=0.0 for indices 0, 1, 2 and 3,
/// where the correct positions were 0.0 / 8.14 / 17.55 / 24.94).
pub struct TextLayout<'a> {
    paragraph: &'a Paragraph,
}

impl<'a> TextLayout<'a> {
    pub(crate) fn new(paragraph: &'a Paragraph) -> TextLayout<'a> {
        TextLayout { paragraph }
    }

    /// get the cursor position and height of the line at the index
    /// * return (x,y,height)
    pub fn get_cursor_position(&self, index: usize) -> Option<(f32, f32, f32)> {
        // An empty paragraph has no cluster to measure, so the caret sits at the origin with one
        // line of height. This is the ONLY case that answers without a cluster — a non-empty
        // paragraph answers for the index it was asked about.
        if self.paragraph.text_len() == 0 {
            return Some(self.empty_caret());
        }
        // Clamp like Compose: an offset past the end (a field that just shrank) parks the caret at
        // the end, and one that landed mid-character parks it at that character's start.
        //
        // The bound is the CONTENT length and the offset goes through `display_offset` first: the
        // paragraph holds the truncated DISPLAY text under start/middle ellipsis, so asking it about
        // a content offset directly parked every offset below `tail_start_byte` on the marker
        // (measured: content 0..14 all answered caret x=0.0, and 15..20 all answered x=51.3).
        let index = index.min(self.paragraph.content_len());
        let index = self.paragraph.display_offset(index);
        let paragraph_index = self.paragraph.paragraph_byte_for_real_index(index);
        let glyph_index = self
            .paragraph
            .byte_to_glyph_indices
            .get_by_left(&paragraph_index)?;
        // The FIRST CLUSTER, not "index 0": an offset clamped into the first character has the
        // same caret as that character's start, and the previous-cluster branch below would ask for
        // glyph index -1 and give up (this is what made a mid-character caret return None).
        if paragraph_index == 0 || {
            let prev_byte_index = self.paragraph.prev_glyph_byte_index(index);
            if let Some(prev_byte_index) = prev_byte_index {
                self.paragraph.is_line_break(prev_byte_index..index)
            } else {
                false
            }
        } {
            if let Some(gc) = self
                .paragraph
                .inner_paragraph()
                .get_glyph_cluster_at(paragraph_index)
            {
                if gc.position == TextDirection::LTR {
                    Some((gc.bounds.left, gc.bounds.top, gc.bounds.height()))
                } else {
                    Some((gc.bounds.right, gc.bounds.top, gc.bounds.height()))
                }
            } else {
                None
            }
        } else {
            let prev_glyph_index = glyph_index.checked_sub(1)?;
            let prev_byte_index = self
                .paragraph
                .byte_to_glyph_indices
                .get_by_right(&prev_glyph_index)?;

            if let Some(gc) = self
                .paragraph
                .inner_paragraph()
                .get_glyph_cluster_at(*prev_byte_index)
            {
                if gc.position == TextDirection::LTR {
                    Some((gc.bounds.right, gc.bounds.top, gc.bounds.height()))
                } else {
                    Some((gc.bounds.left, gc.bounds.top, gc.bounds.height()))
                }
            } else {
                None
            }
        }
    }

    /// The caret height and origin for an empty paragraph: origin, one line tall.
    ///
    /// Skia reports no line metrics for a paragraph with no text, so the height falls back to the
    /// alphabetic baseline (ascent + descent for a single empty line), which is what the one-line
    /// case reports too.
    fn empty_caret(&self) -> (f32, f32, f32) {
        let height = self
            .paragraph
            .get_line_metrics()
            .first()
            .map(|m| m.height as f32)
            .unwrap_or_else(|| self.paragraph.alphabetic_baseline());
        (0.0, 0.0, height)
    }

    /// The real (content) byte offset of the grapheme cluster nearest to `point`.
    ///
    /// Named after Compose's `getOffsetForPosition` neighbour rather than the old
    /// `…cluster_cluster_at`, which doubled the word.
    pub fn get_closest_grapheme_cluster_at(&self, point: impl Into<skia_safe::Point>) -> usize {
        let point = point.into();
        let point_clone = point;
        let glyph_info = self
            .paragraph
            .inner_paragraph()
            .get_closest_glyph_cluster_at(point);
        if let Some(glyph_info) = glyph_info {
            let bounds = glyph_info.bounds;
            let center_x = (bounds.left + bounds.right) / 2.0;
            if self.paragraph.is_line_break(glyph_info.text_range.clone()) {
                return glyph_info.text_range.start;
            }

            let start = {
                let mut start = glyph_info.text_range.start;
                while !self.paragraph.byte_to_glyph_indices.contains_left(&start) {
                    if start == 0 {
                        break;
                    }
                    start -= 1;
                }
                start
            };
            let end = {
                let mut end = glyph_info.text_range.end;
                // Bound the walk by the PARAGRAPH's own byte space (what Skia's ranges are in),
                // not by a caller-supplied length that used to be 0 at every hit-test call site.
                let limit = self.paragraph.paragraph_byte_len();
                while !self.paragraph.byte_to_glyph_indices.contains_left(&end) && end < limit {
                    end += 1;
                }
                end
            };

            // Clamped, not unwrapped: a cluster boundary can fall inside a placeholder span that
            // has no exact key (see `Paragraph::real_index_for_paragraph_byte`).
            let start = self.paragraph.real_index_for_paragraph_byte(start);
            let end = self.paragraph.real_index_for_paragraph_byte(end);

            return if point_clone.x < center_x {
                if glyph_info.position == TextDirection::LTR {
                    start
                } else {
                    end
                }
            } else if glyph_info.position == TextDirection::LTR {
                end
            } else {
                start
            };
        }
        0
    }

    /// Which line a CONTENT byte offset lands on (Compose's `getLineForOffset`).
    ///
    /// Offsets clamp exactly like the caret: past the end parks on the last line, mid-character
    /// parks on that character's line.
    /// The line whose laid-out range CONTAINS `offset` (or the last line for a trailing offset).
    ///
    /// Skia's `get_line_number_at` answers 0 for an offset at the very end of a wrapped run, so
    /// Home/End and the caret line need this scan instead: the line ranges are the authority.
    pub fn line_index_for_offset(&self, offset: usize) -> Option<usize> {
        let mut last = None;
        for line in 0.. {
            let Some(range) = self.get_line_range(line) else {
                break;
            };
            if offset < range.end || range.start == range.end {
                return Some(line);
            }
            last = Some(line);
        }
        last
    }

    pub fn get_line_for_offset(&self, offset: usize) -> usize {
        let display = self
            .paragraph
            .display_offset(offset.min(self.paragraph.content_len()));
        let line = self
            .paragraph
            .inner_paragraph()
            .get_line_number_at(self.paragraph.paragraph_byte_for_real_index(display));
        // Skia has no line AT the paragraph's end offset, and answering line 0 there made
        // ArrowDown at the end of the text jump up a line while ArrowUp did nothing. The
        // end-of-text caret sits on the LAST line (Compose's `getLineForOffset(length)`).
        line.unwrap_or_else(|| self.line_count().saturating_sub(1))
    }

    /// The CONTENT offsets a line starts and ends at (Compose's `getLineStart` / `getLineEnd`).
    ///
    /// Skia reports line ranges in the paragraph's own space; both ends go through the display
    /// mapping, so a truncated run reports the content offsets it actually shows.
    pub fn get_line_range(&self, line: usize) -> Option<Range<usize>> {
        // `Paragraph::get_line_metrics_at` ALREADY converts Skia's UTF-16 line bounds into real
        // (display) bytes through `get_index`. Mapping them a second time through
        // `real_index_for_paragraph_byte` treats a real byte as a paragraph byte, which is only the
        // identity when the two spaces coincide — measured with an inline placeholder, line 0
        // answered `0..9` where the content is `0..8`, and line 1 `10..11` where it is `9..11`.
        let metrics = self.paragraph.get_line_metrics_at(line)?;
        let start = self.paragraph.content_offset(metrics.start_index);
        let end = self.paragraph.content_offset(metrics.end_index);
        Some(start..end.max(start))
    }

    /// The line the CARET is drawn on.
    ///
    /// At a soft wrap the next line's start offset is also the previous line's end, and Skia
    /// draws the caret there at the END of the previous line. Vertical movement starts from that
    /// rect (Compose does the same), so Down from a wrapped line's end must not skip a line.
    pub fn visual_line_for_offset(&self, offset: usize) -> usize {
        let line = self.get_line_for_offset(offset);
        if line == 0 || self.get_line_range(line).map(|range| range.start) != Some(offset) {
            return line;
        }
        match self.get_line_range(line - 1) {
            Some(previous) if previous.end == offset && previous.start < previous.end => line - 1,
            _ => line,
        }
    }

    /// The vertical CENTER of a laid-out line, in paragraph coordinates.
    ///
    /// Arrow and page movement aim here instead of at the target line's start offset: Skia
    /// reports a soft-wrapped line's start at the END of the previous line (measured: line 1's
    /// start answered the caret y of line 0), so anchoring on it hit-tested one line up and the
    /// clamp then dropped the wanted column.
    pub fn line_center_y(&self, line: usize) -> Option<f32> {
        let metrics = self.paragraph.get_line_metrics_at(line)?;
        // `LineMetrics::ascent` is the POSITIVE rise above the baseline (Skia paragraph API),
        // so the line top is baseline - ascent.
        Some((metrics.baseline - metrics.ascent + metrics.height / 2.0) as f32)
    }

    /// How many laid-out lines the paragraph has (Compose's `lineCount`).
    ///
    /// The paragraph exposes no count, so this walks the metrics until one is missing; page
    /// navigation needs the LAST line to clamp against and the walk is bounded by the paragraph.
    pub fn line_count(&self) -> usize {
        let mut count = 0;
        while self.get_line_range(count).is_some() {
            count += 1;
        }
        count
    }

    /// The content offset one VISUAL step left or right of `offset` — what ArrowLeft/ArrowRight mean
    /// in a bidi layout, where a logical step and a visual step disagree inside an RTL run.
    ///
    /// It probes along the caret's own line and asks the paragraph's hit test, which is direction
    /// aware (the same path a pointer click uses). When the caret sits at the line's LOGICAL start
    /// (left) or end (right), it wraps to the previous/next line the way Compose's move commands do;
    /// `None` means there is nowhere to go (a document edge), and the caller should consume the key
    /// without moving (a logical fallback would step the wrong way in an RTL run).
    pub fn visual_step(&self, offset: usize, left: bool) -> Option<usize> {
        let (x, y, height) = self.get_cursor_position(offset)?;
        let y = y + height / 2.0;
        let direction = if left { -1.0 } else { 1.0 };
        let mut probe = x;
        for _ in 0..512 {
            probe += direction;
            if (probe - x).abs() > 400.0 {
                break;
            }
            let candidate = self.get_offset_for_position((probe, y));
            if candidate == offset {
                continue;
            }
            // The hit test answers in the paragraph's direction: in an RTL run, moving the point
            // LEFT lands on a HIGHER logical index. Accept a candidate only when its caret really
            // sits on the side we are walking toward (a cluster boundary can report the same
            // offset at the edge).
            if let Some((cx, _, _)) = self.get_cursor_position(candidate) {
                if (left && cx < x - 0.01) || (!left && cx > x + 0.01) {
                    return Some(candidate);
                }
            }
        }
        // No visual neighbour on this line: cross the line's logical edge.
        //
        // A soft wrap breaks at an offset whose caret Skia draws at the END of the previous
        // line (the same place as the offset before it). The strict caret-x test above cannot
        // see that neighbour, so a caret just after the first cluster (or at the line start)
        // would be stuck and the key consumed without moving. Step one cluster instead.
        // The branches below are logical (forward/backward); visual-left is logical-backward
        // in LTR and logical-forward in RTL, so the paragraph direction picks the branch.
        let line = self.get_line_for_offset(offset);
        let range = self.get_line_range(line)?;
        // Direction read off the line itself: in an RTL line the caret for the line start sits
        // RIGHT of the caret for the line end. Read it on the line the caret is DRAWN on
        // (`visual_line_for_offset`): a soft-wrap boundary offset belongs logically to the
        // next line but is drawn at the previous line's end. (The skia bindings do not expose
        // the paragraph style's direction here, and the run's visual direction is what the
        // step needs.)
        let rtl = match self.get_line_range(self.visual_line_for_offset(offset)) {
            Some(visual_range) => match (
                self.get_cursor_position(visual_range.start),
                self.get_cursor_position(visual_range.end),
            ) {
                (Some((sx, _, _)), Some((ex, _, _))) => sx > ex + 0.01,
                _ => false,
            },
            None => false,
        };
        let logical_back = if left { !rtl } else { rtl };
        if logical_back {
            if let Some(previous) = self.previous_cluster_start(offset)
                && previous <= range.start
            {
                return Some(previous);
            }
            // A hard line break is not a cluster the caret can stand before: wrap to the
            // previous line's end.
            if offset == range.start && line > 0 {
                return self.get_line_range(line - 1).map(|previous| previous.end);
            }
        } else if offset == range.end
            && let Some(next) = self.get_line_range(line + 1).map(|next| next.start)
        {
            // A hard line break: the caret at the line end steps to the next line's start.
            return Some(next);
        } else if self.visual_line_for_offset(offset) + 1 == line {
            // A soft wrap, seen from the next line's start offset: Skia draws that caret at
            // the END of the previous line, so the probe finds no right neighbour and Right
            // would be a no-op. Step into this line's first cluster.
            return self.next_cluster_start(offset);
        }
        None
    }

    /// The visual box of a CONTENT range (Compose's `getBoundingBox`).
    pub fn get_bounding_box(&self, range: Range<usize>) -> Option<Rect> {
        let rects = self.paragraph.get_rects_for_range(
            self.paragraph.display_offset(range.start)..self.paragraph.display_offset(range.end),
            skia_safe::textlayout::RectHeightStyle::Max,
            skia_safe::textlayout::RectWidthStyle::Tight,
        );
        union_of(&rects)
    }

    /// The CONTENT offset where the cluster immediately before `offset` starts.
    fn previous_cluster_start(&self, offset: usize) -> Option<usize> {
        let index = offset.min(self.paragraph.content_len());
        let display = self.paragraph.display_offset(index);
        let paragraph_byte = self.paragraph.paragraph_byte_for_real_index(display);
        let keys = self.paragraph.byte_to_glyph_indices.left_keys();
        let index = keys.partition_point(|key| *key < paragraph_byte);
        let byte = index.checked_sub(1).and_then(|index| keys.get(index))?;
        Some(self.paragraph.content_offset(*byte))
    }

    /// The CONTENT offset where the cluster immediately after `offset` starts.
    fn next_cluster_start(&self, offset: usize) -> Option<usize> {
        let index = offset.min(self.paragraph.content_len());
        let display = self.paragraph.display_offset(index);
        let paragraph_byte = self.paragraph.paragraph_byte_for_real_index(display);
        let keys = self.paragraph.byte_to_glyph_indices.left_keys();
        let index = keys.partition_point(|key| *key <= paragraph_byte);
        let byte = keys.get(index)?;
        Some(self.paragraph.content_offset(*byte))
    }

    /// The caret box at a CONTENT offset (Compose's `getCursorRect`).
    pub fn get_cursor_rect(&self, offset: usize) -> Option<Rect> {
        let (x, y, height) = self.get_cursor_position(offset)?;
        Some(Rect::new(x, y, x, y + height))
    }

    /// The CONTENT offset nearest a point (Compose's `getOffsetForPosition`).
    pub fn get_offset_for_position(&self, point: impl Into<skia_safe::Point>) -> usize {
        let display = self.get_closest_grapheme_cluster_at(point);
        self.paragraph.content_offset(display)
    }

    /// The word around a CONTENT offset (Compose's `getWordBoundary`), in content bytes.
    ///
    /// An offset inside the bytes a start/middle ellipsis dropped has no word in the paragraph —
    /// that text is not laid out — so the answer is the empty range at the first visible byte
    /// rather than a range spanning the ellipsis (measured before: `word_boundary(1)` on a
    /// start-ellipsized run answered `14..14`, an empty range pinned to the marker).
    pub fn get_word_boundary(&self, offset: usize) -> Range<usize> {
        let content = offset.min(self.paragraph.content_len());
        if let Some(span) = self.paragraph.display_span()
            && content < span.tail_start_byte
            && content >= span.head_bytes
        {
            return content..content;
        }
        let display = self.paragraph.display_offset(content);
        let word = self.paragraph.get_word_boundary(display);
        self.paragraph.content_offset(word.start)..self.paragraph.content_offset(word.end)
    }
    pub fn inner_paragraph(&self) -> &Paragraph {
        self.paragraph
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::Color;
    /// Four line/box queries on a placeholder paragraph. `Paragraph::get_line_metrics_at` ALREADY
    /// reports real bytes; mapping its result again as if it were a paragraph byte only works when
    /// the two spaces coincide. Measured before this fix, with an inline drawable standing in for
    /// four characters: line 0 answered `0..9` where the content is `0..8`, line 1 `10..11` where
    /// it is `9..11`.
    #[test]
    fn a_line_range_is_reported_in_content_bytes() {
        use skia_safe::textlayout::{PlaceholderAlignment, TextBaseline};
        use std::sync::Arc;
        struct Box_(f32, f32);
        impl crate::text::InlineDrawable for Box_ {
            fn draw(&self, _c: &skia_safe::Canvas, _x: f32, _y: f32) {}
            fn size(&self) -> (f32, f32) {
                (self.0, self.1)
            }
        }
        let style = skia_safe::textlayout::ParagraphStyle::new();
        let fc = crate::text::font::get_font_collection();
        let mut b = crate::text::ParagraphBuilder::new(&style, &fc);
        b.add_text("ab");
        b.add_placeholder(
            "WXYZ",
            Arc::new(Box_(20.0, 20.0)) as Arc<dyn crate::text::InlineDrawable>,
            &Some((PlaceholderAlignment::Bottom, TextBaseline::Alphabetic, 0.0)),
        );
        b.add_text("cd\nef");
        let mut p = b.build();
        p.layout(400.0);
        // "ab" + 4 placeholder chars + "cd" = 8 content bytes, then the newline and "ef".
        assert_eq!(
            p.text_len(),
            11,
            "the paragraph maps the placeholder's whole span"
        );
        let layout = TextLayout::new(&p);
        assert_eq!(
            layout.get_line_range(0),
            Some(0..8),
            "line 0 is the whole first line"
        );
        assert_eq!(
            layout.get_line_range(1),
            Some(9..11),
            "line 1 starts after the newline"
        );
    }

    #[test]
    fn arrow_steps_cross_a_cjk_soft_wrap() {
        let text = "移动光标时要充值其闪烁计时器，让其立即显示".repeat(2);
        let mut paragraph = crate::text::build_plain_paragraph(&text, 16.0, Color::BLACK, 200.0);
        paragraph.layout(200.0);
        let layout = TextLayout::new(&paragraph);
        let boundary = layout.get_line_range(1).expect("a second line").start;
        // One CJK character is three UTF-8 bytes: the position just after the line's first
        // character. Before the fix the strict caret-x test rejected the boundary (its caret
        // is drawn at the previous line's end), trapping the caret inside the line.
        let after_first = boundary + 3;
        assert_eq!(
            layout.visual_step(after_first, true),
            Some(boundary),
            "Left after the first character reaches the soft-wrap start"
        );
        assert_eq!(
            layout.visual_step(boundary, false),
            Some(after_first),
            "Right at the wrap start steps into the next line"
        );
    }

    #[test]
    fn arrow_steps_cross_an_rtl_soft_wrap() {
        use skia_safe::textlayout::{ParagraphStyle, TextDirection};
        let text = "\u{5d0}".repeat(120);
        let mut style = ParagraphStyle::default();
        style.set_text_direction(TextDirection::RTL);
        let fc = crate::text::font::get_font_collection();
        let mut b = crate::text::ParagraphBuilder::new(&style, &fc);
        b.add_text(&text);
        let mut p = b.build();
        p.layout(200.0);
        let layout = TextLayout::new(&p);
        let boundary = layout.get_line_range(1).expect("a second line").start;
        // One Hebrew letter is two UTF-8 bytes. At the boundary the caret is drawn at the
        // previous line's left end: Left (logical next in RTL) must step INTO the next line
        // and Right (logical previous) back across it — the fallback used to step logical-
        // backward for Left regardless of direction and trap the caret.
        assert_eq!(
            layout.visual_step(boundary, true),
            Some(boundary + 2),
            "Left at the RTL wrap boundary steps into the next line"
        );
        assert_eq!(
            layout.visual_step(boundary, false),
            Some(boundary - 2),
            "Right at the RTL wrap boundary steps to the previous char"
        );
        // After the first char of line 2 the caret sits between char 0 (right) and char 1
        // (left): visual-Left's neighbour is the offset after char 1, found by the probe.
        assert_eq!(
            layout.visual_step(boundary + 2, true),
            Some(boundary + 4),
            "Left after the first RTL char steps to the next visual neighbour"
        );
    }

    #[test]
    fn a_soft_wrap_boundary_belongs_to_the_previous_line() {
        use skia_safe::textlayout::ParagraphStyle;
        let style = ParagraphStyle::new();
        let fc = crate::text::font::get_font_collection();
        let mut b = crate::text::ParagraphBuilder::new(&style, &fc);
        let text = "a".repeat(120);
        b.add_text(&text);
        let mut p = b.build();
        p.layout(200.0);
        let layout = TextLayout::new(&p);
        let boundary = layout.get_line_range(1).expect("a second line").start;
        assert_eq!(
            layout.visual_line_for_offset(boundary),
            0,
            "the wrap caret is drawn at the end of the previous line"
        );
        assert_eq!(
            layout.visual_line_for_offset(boundary + 1),
            1,
            "one byte into the line is line 1"
        );
    }

    /// A truncated paragraph answers in CONTENT space, and a caret on the first visible tail byte
    /// sits AFTER the ellipsis rather than on it. Measured before: content 14 of a run truncated to
    /// `"…cdefghij"` reported caret x=0.0 (the marker) because `display_offset` treated
    /// `content == tail_start_byte` as dropped; every offset from 15 on shared one x.
    #[test]
    fn a_truncated_run_answers_in_content_space() {
        use skia_safe::textlayout::ParagraphStyle;
        let style = ParagraphStyle::new();
        let fc = crate::text::font::get_font_collection();
        let mut b = crate::text::ParagraphBuilder::new(&style, &fc);
        // "012" (head, content 0..3) + a marker + "defghij" (tail, content 14..20). Content 3..14,
        // eleven bytes, is what the truncation dropped.
        b.add_text("012\u{2026}defghij");
        let mut p = b.build();
        p.layout(400.0);
        p.set_display_span(Some(crate::text::DisplaySpan {
            head_bytes: 3,
            tail_start_byte: 14,
            marker_bytes: 3,
        }));
        // Head 3 + marker 3 + tail 7 ("defghij") = 13 bytes displayed; the content is
        // 3 + 11 dropped + 7 = 21.
        assert_eq!(
            p.content_len(),
            21,
            "the content length comes back out of the span"
        );
        let layout = TextLayout::new(&p);
        // One line covers the whole display text: the kept head (content 0..13) plus the kept tail
        // (content 14..20), so the content range runs to 20 even though one byte was dropped inside it.
        assert_eq!(
            layout.get_line_range(0),
            Some(0..21),
            "the line, in content bytes"
        );
        let marker = layout
            .get_cursor_rect(14)
            .expect("a caret for the first visible byte");
        let after = layout.get_cursor_rect(15).expect("a caret for the second");
        assert!(
            after.left > marker.left + 1.0,
            "the first visible byte sits past the marker, not on it: {} then {}",
            marker.left,
            after.left
        );
        let dropped = layout.get_word_boundary(5);
        assert_eq!(dropped, 5..5, "a dropped offset has no word: {dropped:?}");
        let visible = layout.get_word_boundary(16);
        assert!(
            visible.start >= 14 && visible.end <= 21,
            "the live word stays inside the tail: {visible:?}"
        );
    }
    /// The caret steps VISUALLY, not logically: inside an RTL run ArrowLeft moves to a HIGHER
    /// logical index, which is what the paragraph's direction-aware hit test answers.
    #[test]
    fn visual_steps_follow_the_paragraph_direction() {
        let mut ltr = crate::text::build_plain_paragraph("abc", 16.0, Color::BLACK, 400.0);
        ltr.layout(400.0);
        let tl = TextLayout::new(&ltr);
        assert_eq!(
            tl.visual_step(1, true),
            Some(0),
            "ArrowLeft in LTR goes back one cluster"
        );
        assert_eq!(tl.visual_step(1, false), Some(2), "ArrowRight goes forward");
        assert_eq!(
            tl.visual_step(0, true),
            None,
            "a document edge has nowhere to go"
        );

        let mut rtl = crate::layout::node::build_plain_paragraph(
            "مرحبا",
            16.0,
            &Color::BLACK,
            crate::text::FontWeight::NORMAL,
            crate::text::FontSlant::Upright,
            usize::MAX,
            crate::text::TextAlign::Right,
            crate::text::TextOverflow::Clip,
            true,
            0.0,
            None,
            false,
            false,
            None,
            None,
            400.0,
            crate::layout::LayoutDirection::Rtl,
        );
        rtl.layout(400.0);
        let tl = TextLayout::new(&rtl);
        assert_eq!(
            tl.visual_step(0, true),
            Some(2),
            "ArrowLeft at the RTL start moves INTO the text"
        );
        assert_eq!(
            tl.visual_step(0, false),
            None,
            "nothing is visually right of the RTL start"
        );
        assert_eq!(
            tl.visual_step(2, false),
            Some(0),
            "ArrowRight steps back out"
        );
        assert_eq!(
            tl.visual_step(2, true),
            Some(4),
            "ArrowLeft continues into the run"
        );
    }

    /// The FIRST kept tail byte is not the marker. `display_offset` used `content <= tail_start_byte`
    /// for "dropped", which put that byte on the elision marker — measured on a start-ellipsized
    /// run: content 14 (the first visible byte) reported caret x=0.0, the marker's own x.
    #[test]
    fn the_first_kept_byte_is_not_collapsed_onto_the_marker() {
        let span = crate::text::DisplaySpan {
            head_bytes: 0,
            tail_start_byte: 14,
            marker_bytes: 3,
        };
        // 20 content bytes, 9 displayed (marker + 6 tail).
        let mut p =
            crate::text::build_plain_paragraph("\u{2026}defghij", 16.0, Color::BLACK, 400.0);
        p.layout(400.0);
        p.set_display_span(Some(span));
        // Dropped: everything before the tail collapses onto the marker (display 0).
        assert_eq!(
            p.display_offset(0),
            0,
            "the dropped head collapses onto the marker"
        );
        assert_eq!(p.display_offset(13), 0, "still dropped");
        // Kept: the first visible byte sits AFTER the marker.
        assert_eq!(
            p.display_offset(14),
            3,
            "the first kept byte is past the marker"
        );
        assert_eq!(p.display_offset(15), 4);
        assert_eq!(p.display_offset(19), 8);
    }

    fn paragraph(text: &str) -> Paragraph {
        let mut p = crate::text::build_plain_paragraph(text, 16.0, Color::BLACK, 400.0);
        p.layout(400.0);
        p
    }

    /// Every index of a non-empty paragraph must report ITS OWN caret.
    ///
    /// The old constructor took a `length` and every caller that passed 0 (all three hit-test and
    /// IME sites) made this method answer with cluster 0 for every index — measured on "abc":
    /// x=0.0 for indices 0, 1, 2 and 3, where the positions are 0.0 / 8.14 / 17.55 / 24.94.
    #[test]
    fn a_caret_position_belongs_to_the_index_that_was_asked_for() {
        let p = paragraph("abc");
        assert_eq!(p.text_len(), 3, "three ASCII bytes");
        let layout = TextLayout::new(&p);
        let xs: Vec<f32> = (0..=3)
            .map(|i| {
                layout
                    .get_cursor_position(i)
                    .expect("a caret for every index")
                    .0
            })
            .collect();
        assert!(
            xs.windows(2).all(|w| w[1] > w[0] + 1.0),
            "each index must advance the caret: {xs:?}"
        );
        assert!(
            xs[3] > 20.0,
            "the end caret sits past the two glyphs: {xs:?}"
        );
    }

    /// An offset past the end (a field that just shrank) parks at the end, like Compose.
    #[test]
    fn a_caret_past_the_end_parks_at_the_end() {
        let p = paragraph("abc");
        let layout = TextLayout::new(&p);
        let end = layout.get_cursor_position(3).unwrap();
        assert_eq!(layout.get_cursor_position(99), Some(end));
    }

    /// An offset that lands inside a multi-byte character parks at that character's start.
    #[test]
    fn a_caret_mid_character_parks_at_the_character_start() {
        // "\u{4e2d}a": the first character is 3 bytes, so indices 1 and 2 are inside it.
        let p = paragraph("\u{4e2d}a");
        assert_eq!(p.text_len(), 4);
        let layout = TextLayout::new(&p);
        let start = layout.get_cursor_position(0).unwrap();
        assert_eq!(layout.get_cursor_position(1), Some(start));
        assert_eq!(layout.get_cursor_position(2), Some(start));
        assert!(layout.get_cursor_position(3).unwrap().0 > start.0);
    }

    /// An empty paragraph answers with the origin and one line of height, and does so for any index.
    #[test]
    fn an_empty_paragraph_puts_the_caret_at_the_origin() {
        let p = paragraph("");
        assert_eq!(p.text_len(), 0);
        let layout = TextLayout::new(&p);
        let caret = layout
            .get_cursor_position(0)
            .expect("an empty field still has a caret");
        assert_eq!((caret.0, caret.1), (0.0, 0.0));
        assert!(caret.2 > 0.0, "the caret needs a line height: {caret:?}");
    }

    /// Hit-testing never leaves the text, for any x.

    #[test]
    fn a_hit_test_stays_inside_the_text() {
        let p = paragraph("abc");
        let layout = TextLayout::new(&p);
        for x in 0..80 {
            let hit = layout.get_closest_grapheme_cluster_at(skia_safe::Point::new(x as f32, 8.0));
            assert!(hit <= p.text_len(), "hit {hit} out of range at x={x}");
        }
    }
}
