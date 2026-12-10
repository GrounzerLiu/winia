use crate::runtime::state::{Backchannel, State};
use crate::scroll::overscroll::Orientation;

/// Hoisted scroll state for a text field — Compose's `TextFieldScrollState`
/// (`androidx.compose.foundation.text.TextFieldScrollState`).
///
/// The field reads [`offset`](Self::offset) every frame and reconciles it so the caret
/// stays visible; callers scroll programmatically with [`scroll_by`](Self::scroll_by) /
/// [`scroll_to`](Self::scroll_to) and observe the offset,
/// [`max_offset`](Self::max_offset) and [`viewport_size`](Self::viewport_size).
///
/// Orientation must match the field (Compose's rule): `Horizontal` for single-line
/// non-wrapping fields, `Vertical` otherwise. Only the horizontal case is wired in
/// winia today: multiline overflow scrolls through the ancestor scroll container
/// instead of the field itself (recorded deviation, docs/text-field.md row 11), so a
/// vertical state attached to a field has no rendering effect.
#[derive(Debug, Clone)]
pub struct TextFieldScrollState {
    /// Which direction the field scrolls in (Compose's `orientation`).
    pub orientation: Orientation,
    /// The scroll offset in pixels (positive = content scrolled toward the end).
    pub offset: State<f32>,
    /// Whether a scroll is in progress. Synchronous scrolls toggle it around the
    /// write; it exists for API parity with Compose's `ScrollableState`.
    pub is_scroll_in_progress: State<bool>,
    /// Maximum offset, written back by the render pass as `content width - viewport
    /// width` (a Backchannel: a State write during layout/render would notify there).
    /// `f32::MAX` while unknown, mirroring `ScrollState::max_value`.
    max_offset: Backchannel<f32>,
    /// The visible size in the scroll direction, written back by the render pass.
    viewport_size: Backchannel<f32>,
}

impl TextFieldScrollState {
    /// A state at offset 0 (Compose's `TextFieldScrollState(orientation)`).
    pub fn new(orientation: Orientation) -> Self {
        Self::with_initial(orientation, 0.0)
    }

    /// A state starting at `initial` pixels (clamped to be non-negative).
    pub fn with_initial(orientation: Orientation, initial: f32) -> Self {
        TextFieldScrollState {
            orientation,
            offset: State::new(initial.max(0.0)),
            is_scroll_in_progress: State::new(false),
            max_offset: Backchannel::new(f32::MAX),
            viewport_size: Backchannel::new(0.0),
        }
    }

    /// The maximum scroll offset in pixels — Compose's `maxOffset`. `f32::MAX`
    /// while the field has not measured yet (a peek, not a subscription).
    pub fn max_offset(&self) -> f32 {
        let limit = self.max_offset.peek();
        if limit.is_finite() && limit >= 0.0 {
            limit
        } else {
            f32::MAX
        }
    }

    /// The visible size in the scroll direction in pixels — Compose's `viewportSize`.
    pub fn viewport_size(&self) -> f32 {
        self.viewport_size.peek()
    }

    /// Whether anything is left to scroll toward the end / toward the start.
    pub fn can_scroll_forward(&self) -> bool {
        self.offset.peek() < self.max_offset() - 0.5
    }

    pub fn can_scroll_backward(&self) -> bool {
        self.offset.peek() > 0.5
    }

    /// Scroll by `delta` pixels (positive = toward the end) and return how much was
    /// actually consumed, clamped to `[0, max_offset]` — Compose's
    /// `ScrollableState.scrollBy`.
    pub fn scroll_by(&self, delta: f32) -> f32 {
        if !delta.is_finite() || delta == 0.0 {
            return 0.0;
        }
        let current = self.offset.peek();
        let next = (current + delta).clamp(0.0, self.max_offset());
        if next == current {
            return 0.0;
        }
        self.is_scroll_in_progress.set(true);
        self.offset.set(next);
        self.is_scroll_in_progress.set(false);
        next - current
    }

    /// Jump to `value` pixels, clamped to `[0, max_offset]`.
    pub fn scroll_to(&self, value: f32) {
        if !value.is_finite() {
            return;
        }
        let next = value.clamp(0.0, self.max_offset());
        if next != self.offset.peek() {
            self.offset.set(next);
        }
    }

    /// Record the measured limits (render write-back; Backchannel so the write does
    /// not notify mid-frame).
    pub(crate) fn write_back_limits(&self, max_offset: f32, viewport_size: f32) {
        if self.max_offset.peek() != max_offset {
            self.max_offset.set(max_offset);
        }
        if self.viewport_size.peek() != viewport_size {
            self.viewport_size.set(viewport_size);
        }
    }

    /// The offset to paint this frame: the stored offset clamped to `[0, max_offset]`,
    /// moved only when the caret (at `caret_x`, when the field is focused) falls outside
    /// the window — the same keep-the-caret-visible rule the derived single-line window
    /// uses (`render::horizontal_window_offset`), plus the symmetric left-edge case a
    /// stored offset needs.
    pub(crate) fn reconcile_offset(
        &self,
        caret_x: Option<f32>,
        content_w: f32,
        max_offset: f32,
    ) -> f32 {
        let mut off = self.offset.peek().clamp(0.0, max_offset);
        if let Some(cx) = caret_x {
            if cx > off + content_w - 1.5 {
                off = (cx + 1.5 - content_w).max(0.0);
            } else if cx < off {
                off = cx.max(0.0);
            }
        }
        off.clamp(0.0, max_offset)
    }

    /// Vertical mirror of `reconcile_offset`: keep the caret's `[top, bottom]` span inside
    /// the window `[off, off + viewport_h]`, clamped to `[0, max_offset]`.
    pub(crate) fn reconcile_vertical(
        &self,
        caret_top: f32,
        caret_bottom: f32,
        viewport_h: f32,
        max_offset: f32,
    ) -> f32 {
        let mut off = self.offset.peek().clamp(0.0, max_offset);
        if caret_bottom > off + viewport_h {
            off = caret_bottom - viewport_h;
        } else if caret_top < off {
            off = caret_top;
        }
        off.clamp(0.0, max_offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_by_clamps_to_the_written_back_max_and_reports_consumed() {
        let state = TextFieldScrollState::new(Orientation::Horizontal);
        state.write_back_limits(100.0, 50.0);
        assert_eq!(state.scroll_by(150.0), 100.0, "consumed up to the max");
        assert_eq!(state.offset.peek(), 100.0);
        assert!(!state.can_scroll_forward(), "at the end");
        assert!(state.can_scroll_backward(), "can go back");
        assert_eq!(state.scroll_by(-250.0), -100.0, "consumed back to zero");
        assert_eq!(state.offset.peek(), 0.0);
        assert!(!state.can_scroll_backward(), "at the start");
    }

    #[test]
    fn an_unmeasured_max_is_unbounded_for_scroll_by() {
        let state = TextFieldScrollState::new(Orientation::Horizontal);
        assert_eq!(
            state.max_offset(),
            f32::MAX,
            "sentinel before first measure"
        );
        assert_eq!(state.scroll_by(30.0), 30.0);
        assert_eq!(state.offset.peek(), 30.0);
    }

    #[test]
    fn reconcile_moves_the_window_only_for_an_out_of_view_caret() {
        let state = TextFieldScrollState::with_initial(Orientation::Horizontal, 0.0);
        let fwd = state.reconcile_offset(Some(250.0), 100.0, 500.0);
        assert_eq!(fwd, 151.5, "caret-driven forward scroll");
        state.scroll_to(200.0);
        let back = state.reconcile_offset(Some(10.0), 100.0, 500.0);
        assert_eq!(back, 10.0, "caret-driven backward scroll");
        let inside = state.reconcile_offset(Some(240.0), 100.0, 500.0);
        assert_eq!(inside, 200.0, "visible caret leaves the offset alone");
        let clamped = state.reconcile_offset(None, 100.0, 120.0);
        assert_eq!(clamped, 120.0, "stored offset clamps to the measured max");
    }

    #[test]
    fn limits_peek_back_what_the_render_wrote() {
        let state = TextFieldScrollState::new(Orientation::Horizontal);
        assert_eq!(state.viewport_size(), 0.0, "unknown before first measure");
        state.write_back_limits(340.0, 220.0);
        assert_eq!(state.max_offset(), 340.0);
        assert_eq!(state.viewport_size(), 220.0);
    }
}
