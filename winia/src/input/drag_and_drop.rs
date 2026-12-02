//! In-app drag and drop: a payload moving from a source to a target.
//!
//! Scope: the drag stays inside one window and the host draws no preview of its own — a target
//! decides how to show the hover, and the payload is opaque to the framework. OS-level drags
//! (dragging out of the window) are not implemented.
//!
//! A drag starts after the pointer moves past the touch slop from a node that declares
//! `drag_and_drop_source`; targets are resolved by the ordinary hit path, innermost first, and a
//! target that refuses the payload is skipped.

use std::any::Any;
use std::sync::Arc;

/// The payload a source hands to a target, plus a label for logs and accessibility.
#[derive(Clone)]
pub struct DragAndDropTransferData {
    payload: Arc<dyn Any + Send + Sync>,
    label: String,
    /// Called once when the drag ends, dropped or cancelled, so a source can clear the state it set
    /// when the drag started.
    ended: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl DragAndDropTransferData {
    pub fn new(label: impl Into<String>, payload: impl Any + Send + Sync) -> Self {
        Self {
            payload: Arc::new(payload),
            label: label.into(),
            ended: None,
        }
    }

    /// Run `ended` once when the drag finishes, whether it dropped or was cancelled.
    pub fn on_ended(mut self, ended: impl Fn() + Send + Sync + 'static) -> Self {
        self.ended = Some(Arc::new(ended));
        self
    }

    pub(crate) fn notify_ended(&self) {
        if let Some(ended) = &self.ended {
            ended();
        }
    }

    /// The payload as its concrete type, or `None` when the target expected something else.
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> {
        self.payload.downcast_ref::<T>()
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn payload(&self) -> &Arc<dyn Any + Send + Sync> {
        &self.payload
    }
}

impl std::fmt::Debug for DragAndDropTransferData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DragAndDropTransferData")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Where the pointer is, and what is being dragged.
#[derive(Clone, Debug)]
pub struct DragAndDropEvent {
    /// Pointer position in window coordinates.
    pub position: (f32, f32),
    /// Pointer position inside the target that received this callback (window minus target origin).
    /// For `on_exit` this is the position as it was when the target was last current.
    pub local_position: (f32, f32),
    /// The target's size, so a target can decide "upper or lower half" without knowing the layout.
    pub target_size: (f32, f32),
    pub data: DragAndDropTransferData,
}

impl DragAndDropEvent {
    fn at(
        position: (f32, f32),
        data: DragAndDropTransferData,
        bounds: (f32, f32, f32, f32),
    ) -> Self {
        Self {
            position,
            local_position: (position.0 - bounds.0, position.1 - bounds.1),
            target_size: (bounds.2, bounds.3),
            data,
        }
    }
}

/// What a drop target answers while a drag crosses it.
///
/// Every method has a sensible default: a target that only cares about the drop implements
/// `on_drop` and nothing else.
pub trait DragAndDropTarget: Send + Sync {
    /// Whether this target accepts `data`; a refusing target is skipped by the hit path.
    fn accept(&self, _data: &DragAndDropTransferData) -> bool {
        true
    }

    fn on_enter(&self, _event: &DragAndDropEvent) {}

    fn on_move(&self, _event: &DragAndDropEvent) {}

    fn on_exit(&self, _event: &DragAndDropEvent) {}

    /// The pointer was released over this target. Return `true` when the drop was handled.
    fn on_drop(&self, _event: &DragAndDropEvent) -> bool {
        false
    }
}

/// The decoration a drag paints under the pointer (Compose's `drawDragDecoration`).
#[derive(Clone)]
pub struct DragPreview {
    draw: Arc<dyn Fn(&skia_safe::Canvas, skia_safe::Rect) + Send + Sync>,
}

impl DragPreview {
    pub fn new(draw: impl Fn(&skia_safe::Canvas, skia_safe::Rect) + Send + Sync + 'static) -> Self {
        Self {
            draw: Arc::new(draw),
        }
    }

    /// Paint the decoration; the render pass calls this once per frame while a drag is in flight.
    pub fn paint(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        (self.draw)(canvas, rect);
    }
}

impl std::fmt::Debug for DragPreview {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("DragPreview")
    }
}

/// A target found under the pointer, innermost first.
pub(crate) struct TargetHit {
    pub(crate) id: u64,
    pub(crate) target: Arc<dyn DragAndDropTarget>,
    /// Window-space origin and size of the target node (x, y, width, height).
    pub(crate) bounds: (f32, f32, f32, f32),
}

struct Session {
    source: u64,
    data: DragAndDropTransferData,
    target: Option<(u64, Arc<dyn DragAndDropTarget>, (f32, f32, f32, f32))>,
    preview: Option<DragPreview>,
    size: (f32, f32),
    pointer: (f32, f32),
}

struct Candidate {
    source: u64,
    start: (f32, f32),
    data: DragAndDropTransferData,
    preview: Option<DragPreview>,
    size: (f32, f32),
}

/// The per-window drag state: a press that may become a drag, and the drag itself.
#[derive(Default)]
pub(crate) struct DragAndDropState {
    candidate: Option<Candidate>,
    session: Option<Session>,
}

impl DragAndDropState {
    /// A press landed on `source` (a node that declares a source); the drag starts once the pointer
    /// leaves the slop.
    pub(crate) fn press(
        &mut self,
        source: u64,
        position: (f32, f32),
        data: DragAndDropTransferData,
        preview: Option<DragPreview>,
        size: (f32, f32),
    ) {
        // A second press while a drag is in flight belongs to that drag, not to a new one.
        if self.session.is_some() {
            return;
        }
        self.candidate = Some(Candidate {
            source,
            start: position,
            data,
            preview,
            size,
        });
    }

    pub(crate) fn is_dragging(&self) -> bool {
        self.session.is_some()
    }

    pub(crate) fn has_candidate(&self) -> bool {
        self.candidate.is_some()
    }

    /// Feed a move. `targets` is the hit path, innermost first, already filtered by `accept`.
    ///
    /// Returns `true` once a drag is in progress: the pointer belongs to the drag, so the ordinary
    /// pointer dispatch must not also scroll or hover.
    pub(crate) fn move_to(&mut self, position: (f32, f32), targets: Vec<TargetHit>) -> bool {
        if let Some(candidate) = &self.candidate {
            let dx = position.0 - candidate.start.0;
            let dy = position.1 - candidate.start.1;
            if dx * dx + dy * dy >= crate::input::gesture::TOUCH_SLOP.powi(2) {
                let candidate = self.candidate.take().expect("checked above");
                self.session = Some(Session {
                    source: candidate.source,
                    data: candidate.data,
                    target: None,
                    preview: candidate.preview,
                    size: candidate.size,
                    pointer: position,
                });
            } else {
                return false;
            }
        }
        let Some(session) = &mut self.session else {
            return false;
        };
        session.pointer = position;
        // The caller supplies every target under the pointer; refusing one falls through to the
        // next, so a small drop zone inside a large one still wins.
        let next = targets
            .into_iter()
            .find(|hit| hit.target.accept(&session.data));
        let same = match (&next, &session.target) {
            (Some(next), Some((current, _, _))) => next.id == *current,
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some((_, target, bounds)) = session.target.take() {
                let event = DragAndDropEvent::at(position, session.data.clone(), bounds);
                target.on_exit(&event);
            }
            if let Some(next) = &next {
                let event = DragAndDropEvent::at(position, session.data.clone(), next.bounds);
                next.target.on_enter(&event);
            }
            session.target = next.map(|hit| (hit.id, hit.target, hit.bounds));
        } else if let Some((_, target, bounds)) = &session.target {
            let event = DragAndDropEvent::at(position, session.data.clone(), *bounds);
            target.on_move(&event);
        }
        true
    }

    /// The pointer was released. Drops onto the current target when it accepts; otherwise cancels.
    /// Returns `true` when the drag owned the event.
    pub(crate) fn release(&mut self, position: (f32, f32)) -> bool {
        self.candidate = None;
        let Some(session) = self.session.take() else {
            return false;
        };
        session.data.notify_ended();
        if let Some((_, target, bounds)) = session.target {
            let event = DragAndDropEvent::at(position, session.data, bounds);
            if target.accept(&event.data) {
                target.on_drop(&event);
            } else {
                target.on_exit(&event);
            }
        }
        true
    }

    /// The pointer was released without moving past the slop, so no drag started.
    pub(crate) fn release_without_drag(&mut self) {
        self.candidate = None;
    }

    /// Cancel a drag from anywhere (Escape, the window losing focus). Returns whether anything was
    /// cancelled, so the caller knows whether it should consume the event.
    pub(crate) fn cancel(&mut self) -> bool {
        let had_candidate = self.candidate.take().is_some();
        let Some(session) = self.session.take() else {
            return had_candidate;
        };
        session.data.notify_ended();
        if let Some((_, target, bounds)) = session.target {
            let event = DragAndDropEvent::at((f32::NAN, f32::NAN), session.data, bounds);
            target.on_exit(&event);
        }
        true
    }

    /// The preview to paint this frame, and where: centered on the pointer, sized like the source.
    pub(crate) fn preview_rect(&self) -> Option<(&DragPreview, skia_safe::Rect)> {
        let session = self.session.as_ref()?;
        let preview = session.preview.as_ref()?;
        let (width, height) = session.size;
        let rect = skia_safe::Rect::from_xywh(
            session.pointer.0 - width / 2.0,
            session.pointer.1 - height / 2.0,
            width,
            height,
        );
        Some((preview, rect))
    }

    #[allow(dead_code)]
    pub(crate) fn source(&self) -> Option<u64> {
        self.session.as_ref().map(|session| session.source)
    }
}

/// Whether a press of `kind` may start a drag.
///
/// Only the primary button of a mouse or a pen: a secondary press opens a context menu, and a touch
/// drag is a scroll until long-press-to-drag exists, so neither may steal the gesture.
pub(crate) fn starts_drag(kind: &crate::input::PointerKind) -> bool {
    match kind {
        crate::input::PointerKind::Mouse { button } => {
            matches!(button, crate::input::PointerButton::Primary)
        }
        crate::input::PointerKind::Pen { .. } => true,
        crate::input::PointerKind::Touch { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Clone)]
    struct Recorder {
        name: &'static str,
        accept: bool,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl DragAndDropTarget for Recorder {
        fn accept(&self, _data: &DragAndDropTransferData) -> bool {
            self.accept
        }
        fn on_enter(&self, _event: &DragAndDropEvent) {
            self.record("enter");
        }
        fn on_move(&self, _event: &DragAndDropEvent) {
            self.record("move");
        }
        fn on_exit(&self, _event: &DragAndDropEvent) {
            self.record("exit");
        }
        fn on_drop(&self, _event: &DragAndDropEvent) -> bool {
            self.record("drop");
            true
        }
    }

    impl Recorder {
        fn new(name: &'static str, accept: bool, log: &Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                name,
                accept,
                log: Arc::clone(log),
            }
        }

        fn record(&self, event: &str) {
            self.log
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(format!("{event}:{}", self.name));
        }

        fn hit(&self, id: u64) -> TargetHit {
            TargetHit {
                id,
                target: Arc::new(self.clone()),
                bounds: (0.0, 0.0, 100.0, 40.0),
            }
        }
    }

    fn data() -> DragAndDropTransferData {
        DragAndDropTransferData::new("item", 7u32)
    }

    fn events(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        log.lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    #[test]
    fn a_drag_starts_only_past_the_slop() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (10.0, 10.0), data(), None, (40.0, 20.0));

        assert!(!state.move_to((12.0, 12.0), vec![target.hit(2)]));
        assert!(!state.is_dragging());
        assert!(events(&log).is_empty());

        assert!(state.move_to((40.0, 10.0), vec![target.hit(2)]));
        assert!(state.is_dragging());
        assert_eq!(events(&log), vec!["enter:t"]);
    }

    #[test]
    fn entering_moving_and_dropping_report_once_each() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![target.hit(2)]);
        state.move_to((21.0, 0.0), vec![target.hit(2)]);
        assert!(state.release((22.0, 0.0)));
        assert_eq!(
            events(&log),
            vec!["enter:t", "move:t", "drop:t"],
            "same target: enter once, move on every later move, drop on release"
        );
        assert!(!state.is_dragging());
    }

    #[test]
    fn moving_between_targets_exits_then_enters() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let first = Recorder::new("a", true, &log);
        let second = Recorder::new("b", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![first.hit(2)]);
        state.move_to((60.0, 0.0), vec![second.hit(3)]);
        assert_eq!(events(&log), vec!["enter:a", "exit:a", "enter:b"]);
    }

    #[test]
    fn a_refusing_target_is_skipped() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let refusing = Recorder::new("inner", false, &log);
        let accepting = Recorder::new("outer", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![refusing.hit(2), accepting.hit(3)]);
        assert_eq!(events(&log), vec!["enter:outer"]);
    }

    #[test]
    fn releasing_without_moving_starts_nothing() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        assert!(
            !state.release((0.0, 0.0)),
            "no drag, so the release is an ordinary click"
        );
        assert!(events(&log).is_empty());
    }

    #[test]
    fn cancelling_exits_the_current_target_without_dropping() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![target.hit(2)]);
        state.cancel();
        assert_eq!(events(&log), vec!["enter:t", "exit:t"]);
    }

    /// The preview rect follows the pointer, keeps the source's size, and paints.
    #[test]
    fn the_preview_follows_the_pointer_and_paints() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &log);
        let mut state = DragAndDropState::default();
        let preview = DragPreview::new(|canvas, rect| {
            let mut paint = skia_safe::Paint::default();
            paint.set_color(skia_safe::Color::RED);
            canvas.draw_rect(rect, &paint);
        });
        state.press(1, (0.0, 0.0), data(), Some(preview), (40.0, 20.0));
        state.move_to((100.0, 50.0), vec![target.hit(2)]);

        let (preview, rect) = state.preview_rect().expect("a drag with a preview has one");
        assert_eq!((rect.width(), rect.height()), (40.0, 20.0));
        assert_eq!(
            (rect.left(), rect.top()),
            (80.0, 40.0),
            "centered on the pointer"
        );

        // Paint it onto a CPU surface and read the centre back: the decoration has to reach pixels.
        let mut surface = skia_safe::surfaces::raster_n32_premul((64, 64)).expect("surface");
        preview.paint(
            surface.canvas(),
            skia_safe::Rect::from_xywh(10.0, 10.0, 40.0, 20.0),
        );
        let pixmap = surface.peek_pixels().expect("pixmap");
        let pixels: &[[u8; 4]] = pixmap.pixels::<[u8; 4]>().expect("pixels");
        // BGRA order; the centre of the painted rect has to be the red the decoration set.
        let centre = pixels[20 * 64 + 30];
        assert!(
            centre[2] > 200 && centre[1] < 60,
            "the decoration painted red: {centre:?}"
        );

        assert!(state.release((100.0, 50.0)));
        assert!(state.preview_rect().is_none(), "no preview after the drop");
    }

    #[test]
    fn a_second_press_while_dragging_is_ignored() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &log);
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![target.hit(2)]);
        // A second press must not replace the payload in flight.
        state.press(
            3,
            (100.0, 100.0),
            DragAndDropTransferData::new("other", 9u32),
            None,
            (10.0, 10.0),
        );
        state.release((20.0, 0.0));
        assert_eq!(
            events(&log),
            vec!["enter:t", "drop:t"],
            "the first drag still owned the drop"
        );
    }

    #[test]
    fn only_a_primary_mouse_press_starts_a_drag() {
        use crate::input::{PenKind, PointerButton, PointerKind};
        let primary = PointerKind::Mouse {
            button: PointerButton::Primary,
        };
        let secondary = PointerKind::Mouse {
            button: PointerButton::Secondary,
        };
        let middle = PointerKind::Mouse {
            button: PointerButton::Middle,
        };
        let touch = PointerKind::Touch {
            finger_id: 1,
            force: None,
        };
        let pen = PointerKind::Pen {
            kind: PenKind::Stylus,
            pressure: None,
        };
        assert!(starts_drag(&primary));
        assert!(!starts_drag(&secondary), "a secondary press opens a menu");
        assert!(!starts_drag(&middle));
        assert!(
            !starts_drag(&touch),
            "touch scrolls until long-press-to-drag exists"
        );
        assert!(starts_drag(&pen));
    }

    #[test]
    #[test]
    fn ending_the_drag_notifies_the_source() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ended = Arc::new(AtomicUsize::new(0));
        let exits = Arc::new(Mutex::new(Vec::new()));
        let target = Recorder::new("t", true, &exits);

        let marker = Arc::clone(&ended);
        let payload = data().on_ended(move || {
            marker.fetch_add(1, Ordering::SeqCst);
        });
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), payload, None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![target.hit(2)]);
        state.release((20.0, 0.0));
        assert_eq!(ended.load(Ordering::SeqCst), 1, "a drop ends the drag once");

        let marker = Arc::clone(&ended);
        let payload = data().on_ended(move || {
            marker.fetch_add(1, Ordering::SeqCst);
        });
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), payload, None, (40.0, 20.0));
        state.move_to((20.0, 0.0), vec![target.hit(2)]);
        state.cancel();
        assert_eq!(ended.load(Ordering::SeqCst), 2, "a cancel ends it too");
    }
    fn cancelling_a_candidate_reports_that_it_cancelled() {
        let mut state = DragAndDropState::default();
        state.press(1, (0.0, 0.0), data(), None, (40.0, 20.0));
        assert!(
            state.cancel(),
            "a press that had not started a drag is still cancelled"
        );
        assert!(!state.cancel(), "nothing left to cancel");
        assert!(!state.has_candidate());
    }
}
