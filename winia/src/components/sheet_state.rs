//! `sheet_state` — BottomSheet state (models Compose Material3 `SheetState`).
//!
//! Three states: `Hidden` (hidden) / `PartiallyExpanded` (half-expanded, showing half the viewport or the content height) /
//! `Expanded` (fully expanded, content reaching the top). Underneath it uses [`AnchoredDraggableState`]
//! to manage drag offsets and anchors; the consumer computes anchors at layout time from `full_height` (viewport height) and
//! `sheet_height` (panel content height) via [`SheetState::update_anchors`]:
//! - `Hidden at full_height`
//! - `PartiallyExpanded at full_height - min(full_height/2, sheet_height)`
//! - `Expanded at max(0, full_height - sheet_height)`
//!
//! Provides programmatic control: `show`/`hide`/`expand`/`partial_expand`; drag deltas are fed in via
//! `drag_delta`, and the end settles via `settle`/`settle_with_velocity`.

use crate::overlay::anchored_draggable::{AnchoredDraggableState, DraggableAnchors};
use crate::runtime::state::State;

/// Sheet value (models Compose `SheetValue`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SheetValue {
    /// Hidden (the sheet has fully slid out of the viewport)
    Hidden,
    /// Partially expanded (half the viewport or the content's own height, whichever is smaller)
    PartiallyExpanded,
    /// Fully expanded (content reaches the top of the viewport)
    Expanded,
}

impl PartialOrd for SheetValue {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for SheetValue {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Position order: Hidden(large) < Partial(medium) < Expanded(small), matching decreasing offsets
        // Keeps DraggableAnchors' BTree closest to the physical ordering by position, avoiding a nearest-anchor misjudgment when Hidden is the minimum
        let order = |v: &SheetValue| match v {
            SheetValue::Hidden => 0,
            SheetValue::PartiallyExpanded => 1,
            SheetValue::Expanded => 2,
        };
        order(self).cmp(&order(other))
    }
}

/// Compose's `BottomSheetDefaults.PositionalThreshold` (`SheetDefaults.kt:404`) — how far a sheet must
/// travel towards the next anchor before a slow release commits to it. Both sheets use it; winia used
/// `AnchoredDraggable`'s generic "half the gap between anchors".
pub const SHEET_POSITIONAL_THRESHOLD_DP: f32 = 56.0;

/// Which state a sheet falls back to when the state it is in loses its anchor. Compose's two components
/// differ here, and both orders are in the sources:
/// - the MODAL sheet falls from `Expanded` straight to `Hidden` (`ModalBottomSheet.kt:320-324`:
///   `Expanded -> if (newAnchors.hasAnchorFor(Expanded)) Expanded else Hidden`), with no partial step;
/// - the SCAFFOLD falls `Expanded -> PartiallyExpanded -> Hidden` (`BottomSheetScaffold.kt:292-300`), which
///   is right for a docked sheet because it always has a peek to land on.
/// They agree that `PartiallyExpanded` tries `Expanded` next, and that `Hidden` keeps its value (the modal's
/// `Hidden at fullHeight` anchor always exists, so the question does not arise there).
#[derive(Clone, Copy)]
enum Fallback {
    Modal,
    Scaffold,
}

/// BottomSheet state machine (models Compose `SheetState`).
pub struct SheetState {
    /// Underlying anchored drag state
    anchored: AnchoredDraggableState<SheetValue>,
    /// Skip half-expanded (the sheet has only Hidden/Expanded states) — a State so clones share it
    skip_partially_expanded: State<bool>,
    /// Compose's `SheetState(skipHiddenState)` (`SheetDefaults.kt:…`): the DOCKED sheet skips it by default
    /// (`rememberStandardBottomSheetState(skipHiddenState = true)`, `BottomSheetScaffold.kt:207-215`) — a
    /// standard sheet cannot be swiped off the screen, which is why its drag handle collapses it instead of
    /// hiding it. The modal sheet keeps `false` (`rememberModalBottomSheetState`).
    skip_hidden_state: State<bool>,
    /// Whether the half-expanded anchor is enabled (sheet height > half the viewport)
    has_partially_expanded: State<bool>,
    /// Whether an Expanded anchor exists
    has_expanded: State<bool>,
}

impl SheetState {
    /// Creates (the initial value is usually `Hidden`)
    pub fn new(initial_value: SheetValue) -> Self {
        Self {
            anchored: AnchoredDraggableState::new(initial_value),
            skip_partially_expanded: State::new(false),
            skip_hidden_state: State::new(false),
            has_partially_expanded: State::new(false),
            has_expanded: State::new(true),
        }
    }

    /// Whether to skip half-expanded (shared after Clone; a change takes effect at the next update_anchors)
    pub fn set_skip_partially_expanded(&self, v: bool) {
        self.skip_partially_expanded.set(v);
    }

    /// Skip the `Hidden` anchor (Compose's `skipHiddenState`). The scaffold's default state sets it; a
    /// caller-provided state decides for itself, exactly as the two `remember…SheetState` helpers do.
    pub fn set_skip_hidden_state(&self, v: bool) {
        self.skip_hidden_state.set(v);
    }

    pub fn skip_hidden_state(&self) -> bool {
        self.skip_hidden_state.get()
    }

    /// Sets the value-change confirmation callback (rolls back on veto)
    pub fn set_confirm_value_change(
        &mut self,
        f: impl Fn(SheetValue) -> bool + Send + Sync + 'static,
    ) {
        self.anchored
            .set_confirm_value_change(move |v: &SheetValue| f(*v));
    }

    /// Updates anchors at layout time (`full_height` = viewport height, `sheet_height` = panel content height).
    /// Models Compose BottomSheet's `draggableAnchors` computation. `&self` —
    /// callable from an on_size_changed callback (Fn closure).
    /// Compose's `newTarget` resolution inside a `draggableAnchors` block: the sheet keeps the state it is
    /// in while that state still has an anchor, and otherwise falls back in the order that component's own
    /// state machine allows (see `Fallback`). `Hidden` keeps its value only while `Hidden` itself has an
    /// anchor. `None` means "no anchor to move to": leave the sheet where it is.
    fn resolved_target(
        &self,
        anchors: &DraggableAnchors<SheetValue>,
        fallback: Fallback,
    ) -> Option<SheetValue> {
        let has = |v: SheetValue| !anchors.position_of(&v).is_nan();
        match self.anchored.target_value() {
            SheetValue::Hidden => has(SheetValue::Hidden).then_some(SheetValue::Hidden),
            SheetValue::PartiallyExpanded => [
                SheetValue::PartiallyExpanded,
                SheetValue::Expanded,
                SheetValue::Hidden,
            ]
            .into_iter()
            .find(|v| has(*v)),
            SheetValue::Expanded => {
                let order: &[SheetValue] = match fallback {
                    Fallback::Modal => &[SheetValue::Expanded, SheetValue::Hidden],
                    Fallback::Scaffold => &[
                        SheetValue::Expanded,
                        SheetValue::PartiallyExpanded,
                        SheetValue::Hidden,
                    ],
                };
                order.iter().copied().find(|v| has(*v))
            }
        }
    }

    /// The three anchor positions in one snapshot, for comparing two anchor sets.
    fn positions(&self) -> [(SheetValue, f32); 3] {
        [
            (
                SheetValue::Hidden,
                self.anchored.position_of(&SheetValue::Hidden),
            ),
            (
                SheetValue::PartiallyExpanded,
                self.anchored.position_of(&SheetValue::PartiallyExpanded),
            ),
            (
                SheetValue::Expanded,
                self.anchored.position_of(&SheetValue::Expanded),
            ),
        ]
    }

    /// Whether a geometry change actually moved an anchor. NaN (an absent anchor) counts as equal to NaN.
    fn anchors_moved(
        before: &[(SheetValue, f32); 3],
        after: &DraggableAnchors<SheetValue>,
    ) -> bool {
        let same = |a: f32, b: f32| (a.is_nan() && b.is_nan()) || (a - b).abs() < 0.01;
        before
            .iter()
            .any(|(value, position)| !same(*position, after.position_of(value)))
    }

    /// Move a settled sheet onto `value`'s new position, if it is not already there. Called after the
    /// anchors changed.
    fn settle_onto(&self, value: Option<SheetValue>) {
        let Some(value) = value else { return };
        // A live gesture owns the offset. Compose's `draggableAnchors` block re-targets only when the
        // LAYOUT changed, never while a finger is down; without this gate the sheet followed a drag and was
        // animated straight back to the anchor it started from (measured on the demo: a downward drag moved
        // the offset 40 px, `update_anchors` then animated it to the Expanded anchor at 64, so the sheet
        // never followed the finger while a release still settled and collapsed it).
        if self.anchored.is_dragging() {
            return;
        }
        if self.anchored.is_animation_running() {
            // A motion already in flight is heading for the same value; only its end position moved.
            return;
        }
        let wanted = self.anchored.position_of(&value);
        if !wanted.is_nan()
            && (self.anchored.target_value() != value
                || (self.anchored.offset() - wanted).abs() > 0.5)
        {
            self.anchored.animate_to(value);
        }
    }

    pub fn update_anchors(&self, full_height: f32, sheet_height: f32) {
        let mut pairs = vec![(SheetValue::Hidden, full_height)];
        // Half-expanded anchor: enabled (or forced) only when sheet height > half the viewport
        let partially_available =
            !self.skip_partially_expanded.get() && sheet_height > full_height / 2.0;
        if partially_available {
            let visible = full_height / 2.0; // or the smaller of sheet_height (prevents lifting off the bottom)
            pairs.push((
                SheetValue::PartiallyExpanded,
                full_height - visible.min(sheet_height),
            ));
        }
        if sheet_height != 0.0 {
            pairs.push((SheetValue::Expanded, (full_height - sheet_height).max(0.0)));
        }
        self.has_partially_expanded.set(partially_available);
        self.has_expanded.set(sheet_height != 0.0);
        let old_anchors = [self.positions()];
        let new_anchors = DraggableAnchors::new(pairs.clone());
        let resolved = self.resolved_target(&new_anchors, Fallback::Modal);
        let moved = Self::anchors_moved(&old_anchors[0], &new_anchors);
        let was_uninit = self.anchored.offset().is_nan();
        if was_uninit {
            // Uninitialised but already show() (current != Hidden): first snap to Hidden(fullH), then animate to correct(Partial/Expanded),
            // avoiding problems where a direct animate_to makes the Hidden→Expanded dedup skip notification or the animation not drive
            let should_slide = self.anchored.current_value() != SheetValue::Hidden;
            if should_slide {
                self.anchored.offset_state().set(full_height);
            }
            self.anchored.update_anchors(new_anchors);
            if should_slide {
                let correct = if self.has_partially_expanded.get() {
                    SheetValue::PartiallyExpanded
                } else {
                    SheetValue::Expanded
                };
                self.anchored.animate_to(correct);
            }
            return;
        }
        let min = new_anchors.min_position();
        let max = new_anchors.max_position();
        self.anchored.update_anchors(new_anchors);
        let off = self.anchored.offset();
        if !off.is_nan() && !min.is_nan() && !max.is_nan() {
            let lo = min.min(max);
            let hi = min.max(max);
            let clamped = off.clamp(lo, hi);
            if (clamped - off).abs() > 0.5 {
                self.anchored.offset_state().set(clamped);
            }
        }
        // Compose's `draggableAnchors` block returns the new anchors AND the new target together
        // (`ModalBottomSheet.kt:299-325`): the sheet keeps the state it is in across a GEOMETRY change and
        // travels to that state's NEW position — `PartiallyExpanded -> PartiallyExpanded` while that anchor
        // exists, `Expanded -> Expanded`, `Hidden -> Hidden`, with the fallback `resolved_target` applies
        // when the anchor is gone. Clamping alone does not do that: after the window grows, a partially
        // expanded sheet's old offset is still inside the offset range, so it stayed at the old half instead
        // of the new one (measured through the demo: 280 -> 280 where half of the taller window is 380).
        // Only a REAL anchor change moves anything (see `settle_onto`).
        if moved {
            self.settle_onto(resolved);
        }
    }

    /// Scaffold-specific anchors (models Compose `BottomSheetScaffold`'s `calculateAnchors`).
    /// `layout_height` = the host's available height (window height or Scaffold minus topBar),
    /// `peek_height` = the px value of `sheetPeekHeight` (how much peeks when collapsed),
    /// `sheet_height` = the measured sheet height.
    /// Anchors:
    /// - `PartiallyExpanded/Collapsed at layoutH - peek`
    /// - `Expanded at layoutH - sheetH`
    /// - `Hidden at layoutH` (usable for hiding)
    pub fn update_anchors_scaffold(&self, layout_height: f32, peek_height: f32, sheet_height: f32) {
        let mut pairs = vec![];
        // Partial / Collapsed are always decided by peek (independent of sheet height, aligned with Compose)
        if !self.skip_partially_expanded.get() && peek_height > 0.0 {
            pairs.push((SheetValue::PartiallyExpanded, layout_height - peek_height));
        }
        let expanded_pos = if sheet_height != 0.0 {
            (layout_height - sheet_height).max(0.0)
        } else {
            f32::NAN
        };
        let has_expanded_pos = !expanded_pos.is_nan();
        if has_expanded_pos {
            // Pushed even when it coincides with the partial anchor (which happens as soon as the content is
            // no taller than the peek, and `min_height(peek)` makes that the normal case for short content):
            // the anchors are then the same position, and keeping the `Expanded` VALUE is what stops
            // `expand()` from silently doing nothing. Compose does not face that choice — with
            // `sheetHeight == peekHeightPx` it never adds the `Expanded` anchor at all
            // (`BottomSheetScaffold.kt:282`, `if (sheetHeight != peekHeightPx)`), and where two of its anchors
            // do share an offset its `closestAnchor` resolves the tie towards the LAST one
            // (`foundation/AnchoredDraggable.kt:571-575`, `distance <= minDistance` at `:1620-1631`) — so this
            // anchor is a deliberate winia addition, not something Compose's lookup produces. Measured: with
            // `update_anchors_scaffold(720, 56, 56)` both anchors sit at 664 and the value stays
            // `PartiallyExpanded`.
            pairs.push((SheetValue::Expanded, expanded_pos));
        }
        // Hidden is kept only when it is not skipped (Compose's scaffold skips it by default — see
        // `skip_hidden_state`).
        if !self.skip_hidden_state.get() {
            pairs.push((SheetValue::Hidden, layout_height));
        }
        self.has_partially_expanded.set(
            pairs
                .iter()
                .any(|(v, _)| *v == SheetValue::PartiallyExpanded),
        );
        // Expanded stays usable when positions coincide (expand() must be reachable); uses has_expanded_pos rather than the deduped pairs
        self.has_expanded.set(has_expanded_pos);
        let old_anchors = [self.positions()];
        let new_anchors = DraggableAnchors::new(pairs);
        let resolved = self.resolved_target(&new_anchors, Fallback::Scaffold);
        let moved = Self::anchors_moved(&old_anchors[0], &new_anchors);
        // The Scaffold's first frame snaps straight to the initial value (usually Partial), with no first Hidden→Partial slide-in
        // The Modal keeps its first-slide-in logic; only the Scaffold uses silent initialisation
        let was_uninit = self.anchored.offset().is_nan();
        self.anchored.update_anchors(new_anchors);
        if was_uninit {
            return;
        }
        // The same re-target the modal path does: a geometry change moves the sheet to the NEW position of
        // the state it is in (Compose's `calculateAnchors` returns the anchors and the target together,
        // `BottomSheetScaffold.kt:272-306`), where keeping the old offset would leave a docked sheet at the
        // old peek line after the window resizes. Only a REAL anchor change moves anything — a live drag
        // owns the offset (`settle_onto`).
        if moved {
            self.settle_onto(resolved);
        }
    }

    // ── State reads ──

    pub fn current_value(&self) -> SheetValue {
        self.anchored.current_value()
    }

    /// The state the sheet's POSITION is closest to, which is what Compose's `currentValue` holds while an
    /// animation runs: `AnchoredDraggableState.updateIfNeeded` sets it from `anchors.closestAnchor(offset)`
    /// every frame (foundation `AnchoredDraggable.kt:1105-1130`), so it flips when the sheet crosses the
    /// midpoint between two anchors — not when the animation is requested. winia's `current_value` flips at
    /// the request (`animate_to` writes it before pushing the tween), which is what made the scaffold's
    /// snackbar jump to the window's bottom edge while the panel was still where it started, and what made the
    /// drag handle reverse a running animation instead of ignoring the click.
    pub fn value_for_offset(&self) -> SheetValue {
        let offset = self.anchored.offset();
        if offset.is_nan() {
            return self.current_value();
        }
        // The order below is winia's own and decides the tie: `PartiallyExpanded` first, so a short sheet (whose
        // partial and expanded anchors coincide) reports the partial state. That is a RECORDED DEVIATION rather
        // than a copy of Compose, and the earlier comment here claimed the opposite: Compose's own rule for two
        // candidates at one offset prefers the LATER one — "this will be the last anchor of the candidates at
        // this offset" (`foundation/AnchoredDraggable.kt:571-575`, implemented with `distance <= minDistance` at
        // `:1620-1631`) — and for the coinciding case Compose never gets that far, because its scaffold does not
        // add the `Expanded` anchor when `sheetHeight == peekHeightPx` (`BottomSheetScaffold.kt:282`). winia adds
        // it on purpose (see `update_anchors_scaffold`) so `expand()` has a target.
        [
            SheetValue::PartiallyExpanded,
            SheetValue::Expanded,
            SheetValue::Hidden,
        ]
        .into_iter()
        .filter(|v| !self.anchored.position_of(v).is_nan())
        .min_by(|a, b| {
            let da = (self.anchored.position_of(a) - offset).abs();
            let db = (self.anchored.position_of(b) - offset).abs();
            da.total_cmp(&db)
        })
        .unwrap_or_else(|| self.current_value())
    }

    pub fn settled_value(&self) -> SheetValue {
        self.anchored.settled_value()
    }

    pub fn target_value(&self) -> SheetValue {
        self.anchored.target_value()
    }

    /// Whether visible (target is not Hidden)
    pub fn is_visible(&self) -> bool {
        self.target_value() != SheetValue::Hidden
    }

    /// Current offset (drag/animation displacement in px)
    pub fn offset(&self) -> f32 {
        self.anchored.offset()
    }

    /// State reference to the offset (for `Modifier::offset_y(state)` layout following —
    /// layout position matches rendering, so hit_test lands correctly)
    pub fn offset_state(&self) -> crate::runtime::state::State<f32> {
        self.anchored.offset_state()
    }

    pub fn require_offset(&self) -> f32 {
        self.anchored.require_offset()
    }

    /// from→to animation progress (0..1)
    pub fn progress(&self, from: SheetValue, to: SheetValue) -> f32 {
        self.anchored.progress(&from, &to)
    }

    /// Whether a half-expanded anchor exists
    pub fn has_partially_expanded_state(&self) -> bool {
        self.has_partially_expanded.get()
    }

    /// [`Self::has_partially_expanded_state`] without registering a dependency — the render-time read (a
    /// value that is PAINTED must not mark a slot dirty; see `AnchoredDraggableState::peek_progress`).
    pub fn peek_has_partially_expanded_state(&self) -> bool {
        self.has_partially_expanded.peek()
    }

    pub fn has_expanded_state(&self) -> bool {
        self.has_expanded.get()
    }

    /// Underlying anchored drag state (for drag events)
    pub fn anchored_draggable(&self) -> &AnchoredDraggableState<SheetValue> {
        &self.anchored
    }

    // ── Programmatic control ──

    /// Shows (animates to Expanded, or partially expanded if one exists)
    pub fn show(&self) {
        let target = if self.has_partially_expanded.get() {
            SheetValue::PartiallyExpanded
        } else {
            SheetValue::Expanded
        };
        self.anchored.animate_to(target);
    }

    /// Hides (animates to Hidden)
    pub fn hide(&self) {
        self.anchored.animate_to(SheetValue::Hidden);
    }

    /// Fully expands
    pub fn expand(&self) {
        self.anchored.animate_to(SheetValue::Expanded);
    }

    /// Partially expands
    pub fn partial_expand(&self) {
        self.anchored.animate_to(SheetValue::PartiallyExpanded);
    }

    /// Drag delta (from the on_drag callback)
    pub fn drag_delta(&self, delta: f32) {
        self.anchored.drag_delta(delta);
    }

    /// Settles on drag end (to the positionally nearest anchor)
    pub fn settle(&self) -> SheetValue {
        // A release with (almost) no velocity still commits by the same positional threshold.
        self.settle_with_velocity(0.0)
    }

    /// Settles on drag end with velocity
    /// The positional commit threshold is `BottomSheetDefaults.PositionalThreshold = 56.dp`
    /// (`SheetDefaults.kt:404`, applied at `:331` and `:349`), NOT the generic "half the distance between the
    /// anchors" that `AnchoredDraggable` defaults to (foundation `AnchoredDraggable.kt:1523-1524`): a sheet
    /// commits after 56 px of travel towards the next anchor, where winia used to need half of a 200 px gap
    /// (measured: a 60 px slow drag from Expanded stayed Expanded, and only 300 px committed).
    pub fn settle_with_velocity(&self, velocity: f32) -> SheetValue {
        self.anchored
            .settle_with_velocity(velocity, Some(SHEET_POSITIONAL_THRESHOLD_DP))
    }

    /// Whether an animation is running
    pub fn is_animation_running(&self) -> bool {
        self.anchored.is_animation_running()
    }

    /// Last velocity
    pub fn last_velocity(&self) -> f32 {
        self.anchored.last_velocity()
    }
}

impl Clone for SheetState {
    fn clone(&self) -> Self {
        Self {
            anchored: self.anchored.clone(),
            skip_partially_expanded: self.skip_partially_expanded.clone(),
            skip_hidden_state: self.skip_hidden_state.clone(),
            has_partially_expanded: self.has_partially_expanded.clone(),
            has_expanded: self.has_expanded.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_state() -> SheetState {
        let mut s = SheetState::new(SheetValue::Hidden);
        s.update_anchors(800.0, 400.0); // viewport 800, content 400
        s
    }

    /// The two components fall back DIFFERENTLY when the expanded anchor disappears: the modal jumps to
    /// `Hidden` (`ModalBottomSheet.kt:320-324`) while the docked sheet lands on its peek
    /// (`BottomSheetScaffold.kt:292-300`). A shared helper takes which order to use, so this pins both.
    #[test]
    fn the_expanded_fallback_differs_between_the_two_components() {
        let anchors = DraggableAnchors::new(vec![
            (SheetValue::Hidden, 800.0),
            (SheetValue::PartiallyExpanded, 400.0),
        ]);
        let s = SheetState::new(SheetValue::Expanded);
        assert_eq!(
            s.resolved_target(&anchors, Fallback::Modal),
            Some(SheetValue::Hidden),
            "the modal drops straight to Hidden"
        );
        assert_eq!(
            s.resolved_target(&anchors, Fallback::Scaffold),
            Some(SheetValue::PartiallyExpanded),
            "the docked sheet lands on its peek instead"
        );

        // Both agree when there is no partial anchor to land on.
        let hidden_only = DraggableAnchors::new(vec![(SheetValue::Hidden, 800.0)]);
        assert_eq!(
            s.resolved_target(&hidden_only, Fallback::Scaffold),
            Some(SheetValue::Hidden)
        );
    }

    #[test]
    fn anchors_computed_correctly() {
        let s = make_state();
        // Hidden=800, Expanded=400 (800-400), Partial not enabled (400 is not taller than 400)
        assert_eq!(s.anchored.position_of(&SheetValue::Hidden), 800.0);
        assert_eq!(s.anchored.position_of(&SheetValue::Expanded), 400.0);
        assert!(!s.has_partially_expanded_state());
        assert_eq!(s.current_value(), SheetValue::Hidden);
    }

    #[test]
    fn partial_anchor_when_sheet_tall() {
        let mut s = SheetState::new(SheetValue::Hidden);
        s.update_anchors(800.0, 600.0); // content 600 > 400 (half viewport)
        assert!(s.has_partially_expanded_state());
        assert_eq!(
            s.anchored.position_of(&SheetValue::PartiallyExpanded),
            400.0
        );
        assert_eq!(s.anchored.position_of(&SheetValue::Expanded), 200.0);
    }

    /// A geometry change moves the sheet to the NEW position of the state it is in, the way Compose's
    /// `draggableAnchors` block returns the anchors and the target together (`ModalBottomSheet.kt:299-325`).
    /// Clamping alone left the old offset in place: measured here, a partially expanded sheet whose window
    /// grew from 800 to 1000 stayed at 400 where half the taller window is 500.
    /// Drive the engine until the sheet stops moving, the way a frame loop would.
    fn settle(state: &SheetState) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while crate::animation::update_animations() {
            std::thread::sleep(std::time::Duration::from_millis(8));
            assert!(
                std::time::Instant::now() < deadline,
                "the sheet never settled"
            );
        }
    }

    #[test]
    fn a_taller_window_moves_the_modal_sheet_to_the_new_anchor() {
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let mut s = SheetState::new(SheetValue::Hidden);
        s.update_anchors(800.0, 600.0);
        s.show();
        settle(&s);
        // Land it on the partially expanded anchor, as a real settle would.
        s.anchored.offset_state().set(400.0);
        assert_eq!(s.offset(), 400.0);
        s.update_anchors(1000.0, 600.0);
        assert_eq!(
            s.anchored.position_of(&SheetValue::PartiallyExpanded),
            500.0,
            "the anchor follows the window"
        );
        assert_eq!(
            s.target_value(),
            SheetValue::PartiallyExpanded,
            "the state is kept"
        );
        settle(&s);
        assert_eq!(
            s.offset(),
            500.0,
            "the sheet travels to the new position of that state"
        );
    }

    /// When the anchor the sheet sits on DISAPPEARS, it falls back to the next state its own state machine
    /// allows — Compose's `newTarget` (`BottomSheetScaffold.kt:280-300`). Switching the partially expanded
    /// state off while the sheet is on the peek line removes that anchor: without the fallback the sheet
    /// stayed where it was, floating at a position no anchor described any more.
    #[test]
    fn a_vanished_anchor_falls_back_to_the_next_state() {
        // This test drives a real tween, so it holds the animation lock and clears the registry like every
        // other test that pushes an animation (a test that skipped this was cleared by a parallel test's
        // `clear_all_animations()` and failed whenever the crate's tests ran in parallel).
        let _serial = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let s = SheetState::new(SheetValue::PartiallyExpanded);
        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        s.anchored.offset_state().set(704.0);
        assert_eq!(s.offset(), 704.0, "on the peek line");
        s.set_skip_partially_expanded(true);
        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        assert!(
            s.anchored
                .position_of(&SheetValue::PartiallyExpanded)
                .is_nan(),
            "the anchor is gone"
        );
        assert_eq!(
            s.target_value(),
            SheetValue::Expanded,
            "the sheet falls back to Expanded"
        );
        // The move itself is a timed animation, so drive frames until it arrives.
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(600) {
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(8));
            if (s.offset() - 200.0).abs() < 0.5 {
                break;
            }
        }
        assert!(
            (s.offset() - 200.0).abs() < 0.5,
            "and travels to that anchor (800 - 600), got {}",
            s.offset()
        );
        crate::animation::clear_all_animations();
    }

    /// The scaffold's own state skips `Hidden` (`rememberStandardBottomSheetState(skipHiddenState = true)`):
    /// a standard sheet cannot be swiped off the screen, so its anchors stop at the peek. A caller-provided
    /// state keeps whatever it was told.
    #[test]
    fn a_docked_sheet_can_skip_the_hidden_anchor() {
        let s = SheetState::new(SheetValue::PartiallyExpanded);
        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        assert!(
            !s.anchored.position_of(&SheetValue::Hidden).is_nan(),
            "by default the docked sheet can still be hidden"
        );
        s.set_skip_hidden_state(true);
        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        assert!(
            s.anchored.position_of(&SheetValue::Hidden).is_nan(),
            "with the flag set there is no anchor to hide at"
        );
        assert_eq!(
            s.anchored.position_of(&SheetValue::PartiallyExpanded),
            704.0
        );
        assert_eq!(s.anchored.position_of(&SheetValue::Expanded), 200.0);
    }

    /// `value_for_offset` is the state the sheet's POSITION is closest to, so it lags a requested animation
    /// until the sheet crosses the midpoint between two anchors — which is what Compose's `currentValue` does
    /// (`AnchoredDraggableState.updateIfNeeded`) and what the scaffold's snackbar rule and drag handle read.
    #[test]
    fn the_value_for_the_offset_lags_the_requested_target() {
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let s = SheetState::new(SheetValue::PartiallyExpanded);
        s.set_skip_hidden_state(true);
        s.update_anchors_scaffold(720.0, 96.0, 600.0);
        assert_eq!(
            s.anchored.position_of(&SheetValue::PartiallyExpanded),
            624.0
        );
        assert_eq!(s.anchored.position_of(&SheetValue::Expanded), 120.0);
        s.anchored.offset_state().set(624.0);
        assert_eq!(s.value_for_offset(), SheetValue::PartiallyExpanded);

        s.expand();
        assert_eq!(
            s.current_value(),
            SheetValue::Expanded,
            "the request flips this one immediately"
        );
        assert_eq!(
            s.value_for_offset(),
            SheetValue::PartiallyExpanded,
            "but the sheet itself has not moved yet"
        );

        // Past the midpoint of 624 and 120 the position agrees with the request.
        s.anchored.offset_state().set(300.0);
        assert_eq!(s.value_for_offset(), SheetValue::Expanded);
        crate::animation::clear_all_animations();
    }

    /// Compose's two sheets commit a slow release after `BottomSheetDefaults.PositionalThreshold = 56.dp`
    /// of travel towards the next anchor (`SheetDefaults.kt:404`, applied at `:331`/`:349`) — not after half
    /// the gap between anchors, which is what `AnchoredDraggable` defaults to. Measured with an
    /// Expanded/Partial pair 200 px apart: a 60 px drag towards Partial used to snap back to Expanded (the
    /// old threshold was 100), and it now commits.
    #[test]
    fn a_slow_release_commits_after_the_positional_threshold() {
        // It pushes a settle animation, so it takes the same lock every other animation-driving test does.
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let s = SheetState::new(SheetValue::Expanded);
        // Anchors 200 px apart: Expanded at 200, PartiallyExpanded at 400, Hidden at 800.
        s.anchored.update_anchors(DraggableAnchors::new(vec![
            (SheetValue::Expanded, 200.0),
            (SheetValue::PartiallyExpanded, 400.0),
            (SheetValue::Hidden, 800.0),
        ]));
        s.anchored.offset_state().set(200.0);
        s.anchored.drag_delta(60.0);
        assert_eq!(
            s.offset(),
            260.0,
            "the finger moved the sheet 60 px towards the peek"
        );
        // A release must be MOVING for the positional rule to apply at all — both Compose and winia
        // short-circuit a dead-stop release to the nearest anchor (`computeTarget`'s `if (!isMoving)`), so
        // this is a slow-but-moving release, well under the 125 dp/s fling gate.
        let target = s.settle_with_velocity(10.0);
        assert_eq!(
            target,
            SheetValue::PartiallyExpanded,
            "60 px is past the 56 px threshold, so the sheet commits to the peek (the generic half-gap \
             threshold of 100 px would have sent it back to Expanded)"
        );
        crate::animation::clear_all_animations();
    }

    /// A live gesture owns the offset: an anchor update that runs mid-drag — the scaffold recomputes its
    /// anchors whenever the window, the peek or the sheet's size changes — must not animate the sheet back.
    /// Measured on the demo: a downward drag moved the offset 40 px and `update_anchors` then animated it
    /// straight to the Expanded anchor, so the sheet never followed the finger while a release still settled
    /// and collapsed it.
    #[test]
    fn an_anchor_update_does_not_fight_a_drag() {
        let s = SheetState::new(SheetValue::PartiallyExpanded);
        s.set_skip_hidden_state(true);
        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        s.anchored.offset_state().set(704.0);
        s.drag_delta(-40.0);
        let dragged = s.offset();
        assert_eq!(dragged, 664.0, "the finger moved the sheet");
        assert!(s.anchored_draggable().is_dragging(), "the drag is live");

        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        assert_eq!(
            s.offset(),
            dragged,
            "unchanged anchors leave the drag alone"
        );
        assert!(!s.is_animation_running(), "and start no motion");

        // Even a REAL geometry change waits for the finger to lift.
        s.update_anchors_scaffold(1000.0, 96.0, 600.0);
        assert_eq!(
            s.offset(),
            dragged,
            "a resize mid-drag does not snap the sheet either"
        );
        assert!(!s.is_animation_running(), "still no motion behind the drag");
    }

    /// The same for the docked sheet: its anchors come from the layout height and the peek, so a resize has
    /// to move the collapsed sheet to the new peek line (`BottomSheetScaffold.kt:272-306`).
    #[test]
    fn a_taller_window_moves_the_docked_sheet_to_the_new_peek_line() {
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let s = SheetState::new(SheetValue::PartiallyExpanded);
        s.update_anchors_scaffold(800.0, 96.0, 600.0);
        assert_eq!(
            s.anchored.position_of(&SheetValue::PartiallyExpanded),
            704.0
        );
        s.anchored.offset_state().set(704.0);
        s.update_anchors_scaffold(1000.0, 96.0, 600.0);
        assert_eq!(
            s.anchored.position_of(&SheetValue::PartiallyExpanded),
            904.0,
            "the peek line follows the layout height"
        );
        settle(&s);
        assert_eq!(s.offset(), 904.0, "the docked sheet travels with it");
    }

    #[test]
    fn show_animates_to_expanded() {
        let s = make_state();
        s.show();
        assert_eq!(s.target_value(), SheetValue::Expanded);
        assert!(s.is_visible());
    }

    #[test]
    fn hide_animates_to_hidden() {
        let s = make_state();
        s.show();
        s.hide();
        assert_eq!(s.target_value(), SheetValue::Hidden);
        assert!(!s.is_visible());
    }

    #[test]
    fn drag_and_settle() {
        let mut s = make_state();
        s.update_anchors(800.0, 400.0);
        // Initial offset = Hidden position 800
        assert_eq!(s.require_offset(), 800.0);
        // Drag up (negative delta) to 700
        s.drag_delta(-100.0);
        assert_eq!(s.require_offset(), 700.0);
        // settle: is 700 nearest to Expanded(400) or Hidden(800)? Distances 300/100 → Hidden
        let t = s.settle();
        assert_eq!(t, SheetValue::Hidden);
    }

    #[test]
    fn drag_down_to_expanded() {
        let mut s = make_state();
        s.update_anchors(800.0, 400.0);
        s.drag_delta(-100.0); // 700
        s.drag_delta(-200.0); // 500 — nearest Expanded(400) at distance 100 vs Hidden(800) 300
        let t = s.settle();
        assert_eq!(t, SheetValue::Expanded);
    }

    /// Drag to the bottom → settles to Hidden (close semantics)
    #[test]
    fn drag_to_bottom_settles_hidden() {
        let mut s = make_state();
        s.update_anchors(800.0, 400.0);
        // After Expanded, drag down (positive dy = offset grows → the panel moves down)
        s.show();
        s.drag_delta(200.0); // 400 + 200 = 600
        s.drag_delta(200.0); // 800 — at the bottom (Hidden anchor)
        let t = s.settle();
        assert_eq!(t, SheetValue::Hidden);
        assert!(!s.is_visible());
    }

    /// High velocity upward (negative velocity) → the next anchor along the direction = Expanded
    #[test]
    fn settle_with_velocity_goes_expanded() {
        let mut s = make_state();
        s.update_anchors(800.0, 400.0);
        s.drag_delta(-50.0); // 750, positionally nearest Hidden(800)
        // Fling up fast (negative velocity, abs > 125 px/s threshold) → next along the direction (upward = Expanded)
        let t = s.settle_with_velocity(-400.0);
        assert_eq!(t, SheetValue::Expanded);
    }

    /// Low velocity → position threshold (default distance/2)
    #[test]
    fn settle_low_velocity_uses_positional_threshold() {
        let mut s = make_state();
        s.update_anchors(800.0, 400.0);
        s.drag_delta(-50.0); // 750 — 50 from Hidden(800), 350 from Expanded(400)
        // Low velocity (<125) → position threshold: still nearer Hidden → Hidden
        let t = s.settle_with_velocity(50.0);
        assert_eq!(t, SheetValue::Hidden);
    }
}
