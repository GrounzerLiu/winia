//! `anchored_draggable` — vertical/horizontal anchored dragging (mirrors Compose `AnchoredDraggable`).
//!
//! Mechanism (ported from androidx `AnchoredDraggable.kt`, trimmed down to winia infrastructure):
//! - **Anchors** (`DraggableAnchors<T>`): a set of `value → position (px)` mappings (e.g.
//!   a BottomSheet's `Hidden at 800f / Expanded at 0f`)
//! - **`AnchoredDraggableState<T>`**: holds `offset` (the current drag displacement) + `current_value`/
//!   `settled_value`/`target_value` + anchors. While dragging, `on_drag` updates offset incrementally
//!   (clamped to the min/max anchors); on drag end, `settle`/`settle_with_velocity` snap to the target anchor by
//!   **position threshold** (default 50%) or **velocity threshold**; `animate_to`/
//!   `snap_to` switch programmatically.
//! - **Usage**: `offset` is rendered by the consumer (e.g. graphics_layer translation / Modifier.offset);
//!   `on_drag`/`on_drag_end` are wired by the consumer to the node's drag events (see BottomSheet).
//!
//! Differences from Compose (winia downgrades):
//! - No suspend/coroutines — animations are driven by `push_animatable` (tween)/`push_fling_with_boundary`
//!   (decay), not by suspension
//! - No native velocity at drag end — `DragOnMove` provides deltas; internally the state estimates
//!   the release velocity from `(latest delta, timestamp)`; samples idle for over 100ms expire to 0
//!   (`last_velocity` hold-still expiry, mirroring the VelocityTracker sample horizon)
//! - `confirm_value_change` is a synchronous callback (no suspending confirmation)

use crate::runtime::state::{Backchannel, State};
use std::collections::BTreeMap;
use std::time::Instant;

/// Velocity sample horizon (ms): drag deltas older than this are treated as
/// hold-still (velocity 0) — cf. Compose VelocityTracker horizon (~100ms).
const VELOCITY_EXPIRY_MS: u128 = 100;

/// Default fling threshold in dp/s — Compose `AnchoredDraggableMinFlingVelocity`.
/// A component with its own token overrides it via
/// [`AnchoredDraggableState::set_velocity_threshold_dp`] (the navigation drawer
/// uses `DrawerVelocityThreshold` = 400.dp).
const DEFAULT_VELOCITY_THRESHOLD_DP: f32 = 125.0;

// ═══════════════ DraggableAnchors ═══════════════

/// Anchor set: a value → position (px) mapping. Stored keyed by **value**; queries find the nearest value by position.
/// Uses a BTreeMap to keep values ordered (deterministic closest lookups).
#[derive(Clone, Debug, PartialEq)]
pub struct DraggableAnchors<T: Clone + PartialEq + Eq + Ord> {
    /// Value → position (ordered — BTreeMap sorts by T)
    by_value: BTreeMap<T, f32>,
}

impl<T: Clone + PartialEq + Eq + Ord> DraggableAnchors<T> {
    /// Builds from a list of (value, position) pairs
    pub fn new(pairs: impl IntoIterator<Item = (T, f32)>) -> Self {
        let by_value: BTreeMap<T, f32> = pairs.into_iter().collect();
        Self { by_value }
    }

    /// Value → position; NaN if absent
    pub fn position_of(&self, value: &T) -> f32 {
        self.by_value.get(value).copied().unwrap_or(f32::NAN)
    }

    /// Whether an anchor exists for this value
    pub fn has_position_for(&self, value: &T) -> bool {
        self.by_value.contains_key(value)
    }

    /// Minimum anchor position (NaN if there are no anchors)
    pub fn min_position(&self) -> f32 {
        self.by_value.values().copied().fold(f32::NAN, f32::min)
    }

    /// Maximum anchor position (NaN if there are no anchors)
    pub fn max_position(&self) -> f32 {
        self.by_value.values().copied().fold(f32::NAN, f32::max)
    }

    /// Anchor value closest to `position`; None when empty
    pub fn closest_anchor(&self, position: f32) -> Option<T> {
        if self.by_value.is_empty() {
            return None;
        }
        self.by_value
            .iter()
            .min_by(|a, b| {
                (a.1 - position)
                    .abs()
                    .partial_cmp(&(b.1 - position).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(k, _)| k.clone())
    }

    /// Finds the closest anchor along a direction. `search_upwards=true` only considers anchors at or above
    /// `position` (position ≥ position); `false` only those below. Returns None if none.
    pub fn closest_anchor_directional(&self, position: f32, search_upwards: bool) -> Option<T> {
        let mut best: Option<(f32, T)> = None;
        for (k, &pos) in &self.by_value {
            let in_dir = if search_upwards {
                pos >= position
            } else {
                pos <= position
            };
            if !in_dir {
                continue;
            }
            let dist = (pos - position).abs();
            if best.as_ref().map(|(bd, _)| dist < *bd).unwrap_or(true) {
                best = Some((dist, k.clone()));
            }
        }
        best.map(|(_, k)| k)
    }

    /// Number of anchors
    pub fn len(&self) -> usize {
        self.by_value.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_value.is_empty()
    }

    /// All (value, position) pairs
    pub fn pairs(&self) -> impl Iterator<Item = (&T, &f32)> {
        self.by_value.iter()
    }
}

impl<T: Clone + PartialEq + Eq + Ord> Default for DraggableAnchors<T> {
    fn default() -> Self {
        Self::new(std::iter::empty())
    }
}

// ═══════════════ Progress computation ═══════════════

/// Shared `progress(from, to)` maths: where `offset` sits between the two anchor
/// positions, clamped to 0..1. Uninitialized geometry reports 1.0 (matches the
/// historical behaviour: callers gate on `previous.is_some()`-style conditions).
fn progress_impl<T: Clone + PartialEq + Eq + Ord>(
    anchors: &DraggableAnchors<T>,
    off: f32,
    from: &T,
    to: &T,
) -> f32 {
    let from_pos = anchors.position_of(from);
    let to_pos = anchors.position_of(to);
    if off.is_nan() || from_pos.is_nan() || to_pos.is_nan() {
        return 1.0;
    }
    let lo = from_pos.min(to_pos);
    let hi = from_pos.max(to_pos);
    let c = off.clamp(lo, hi);
    let frac = (c - from_pos) / (to_pos - from_pos);
    if frac < 1e-6 {
        0.0
    } else if frac > 1.0 - 1e-6 {
        1.0
    } else {
        frac.abs()
    }
}

// ═══════════════ AnchoredDraggableState ═══════════════

/// Anchored-drag state machine (mirrors Compose `AnchoredDraggableState`).
///
/// Holds the drag offset + anchors + value state. `offset` is rendered by the consumer; drag deltas are
/// fed in by the consumer via `drag_delta`; on end, `settle`/`settle_with_velocity` snap into place.
pub struct AnchoredDraggableState<T: Clone + PartialEq + Eq + Ord + 'static> {
    /// Current drag/animation displacement (px)
    offset: State<f32>,
    /// Closest anchor value most recently passed
    current_value: State<T>,
    /// Anchor value currently settled on (kept during animation/drag; only updated once settle completes)
    settled_value: State<T>,
    /// Target locked in during a drag (set in on_drag, cleared at the end) — target_value prefers it
    drag_target: State<Option<T>>,
    /// Anchors
    anchors: State<DraggableAnchors<T>>,
    /// Value-change confirmation (rolls back on veto) — Arc so it is shared across Clone (a Box would reset to |_|true on Clone, losing the veto)
    confirm_value_change: std::sync::Arc<dyn Fn(&T) -> bool + Send + Sync>,
    /// Latest velocity (px/s, for velocity tracking)
    last_velocity: State<f32>,
    /// (time, delta) of the latest drag — for velocity estimation (a State so drag_delta can take &self)
    last_drag: State<Option<(Instant, f32)>>,
    /// Fling threshold in dp/s above which `settle_with_velocity` snaps along the fling
    /// direction rather than by position. A plain field (not a `State`): it is a static
    /// configuration read during settle, so no reactive plumbing is needed.
    velocity_threshold_dp: f32,
    /// True from the first `drag_delta` until the gesture settles or a programmatic target
    /// takes over. A flag of its own rather than `drag_target.is_some()`: `animate_to` sets
    /// that too (for `target_value`'s sake) and it stays set after the tween ends, so the
    /// combination cannot tell a finger from a finished animation.
    /// A Backchannel, not a State: this flag is read by `is_dragging` for logic and by no
    /// composable, so a write must not notify anyone. The type says so at every call site —
    /// the flag was a `State` written through the deprecated `set_silent` shim.
    dragging: Backchannel<bool>,
}

impl<T: Clone + PartialEq + Eq + Ord + 'static> AnchoredDraggableState<T> {
    pub fn new(initial_value: T) -> Self {
        Self {
            offset: State::new(f32::NAN),
            current_value: State::new(initial_value.clone()),
            settled_value: State::new(initial_value),
            drag_target: State::new(None),
            anchors: State::new(DraggableAnchors::new(std::iter::empty())),
            confirm_value_change: std::sync::Arc::new(|_: &T| true),
            last_velocity: State::new(0.0),
            last_drag: State::new(None),
            velocity_threshold_dp: DEFAULT_VELOCITY_THRESHOLD_DP,
            dragging: Backchannel::new(false),
        }
    }

    /// Sets the anchors (called during layout — e.g. recomputed after the sheet height changes).
    /// If offset is still uninitialized, snap to the position of current_value.
    pub fn update_anchors(&self, anchors: DraggableAnchors<T>) {
        let prev = self.anchors.get();
        if prev == anchors {
            return;
        }
        self.anchors.set(anchors);
        // Initialize/re-align offset
        let off = self.offset.get();
        if off.is_nan() {
            let pos = self.anchors.get().position_of(&self.current_value.get());
            if !pos.is_nan() {
                self.offset.set(pos);
            }
        }
    }

    /// Current offset (may be NaN if uninitialized)
    pub fn offset(&self) -> f32 {
        self.offset.get()
    }

    /// State reference to offset (so the layout offset can follow it — layout position matches what is rendered)
    pub fn offset_state(&self) -> State<f32> {
        self.offset.clone()
    }

    /// Current offset (requires prior initialization)
    pub fn require_offset(&self) -> f32 {
        let o = self.offset.get();
        debug_assert!(!o.is_nan(), "offset 未初始化——先 update_anchors");
        o
    }

    /// Current value (most recently passed anchor)
    pub fn current_value(&self) -> T {
        self.current_value.get()
    }

    /// Settled value
    pub fn settled_value(&self) -> T {
        self.settled_value.get()
    }

    /// Target value (drag lock takes priority; otherwise the anchor closest to offset)
    pub fn target_value(&self) -> T {
        if let Some(t) = self.drag_target.get() {
            return t;
        }
        let off = self.offset.get();
        if !off.is_nan() {
            self.anchors
                .get()
                .closest_anchor(off)
                .unwrap_or_else(|| self.current_value.get())
        } else {
            self.current_value.get()
        }
    }

    /// Value → position
    pub fn position_of(&self, value: &T) -> f32 {
        self.anchors.get().position_of(value)
    }

    /// Animation progress from `from` to `to` (0..1)
    pub fn progress(&self, from: &T, to: &T) -> f32 {
        let off = self.offset.get();
        let anchors = self.anchors.get();
        progress_impl(&anchors, off, from, to)
    }

    /// [`Self::progress`] without registering a dependency — for render-time reads
    /// (a value that is *painted*, not composed, must not mark a slot dirty).
    pub fn peek_progress(&self, from: &T, to: &T) -> f32 {
        let off = self.offset.peek();
        let anchors = self.anchors.peek();
        progress_impl(&anchors, off, from, to)
    }

    /// Position of an anchor without registering a dependency (render-time reads).
    pub fn peek_position_of(&self, value: &T) -> f32 {
        self.anchors.peek().position_of(value)
    }

    /// Drag delta (the on_drag callback — the axis component of the positional delta).
    /// Updates offset (clamped to the min/max anchors); switches current_value once the midpoint is crossed.
    pub fn drag_delta(&self, delta: f32) {
        // The flag is set only when the delta can actually be applied. It used to be set first, so dragging
        // against an EMPTY anchor set (a sheet whose anchors have not been computed yet) left
        // `is_dragging()` true with nothing that would ever clear it — and every reader of the flag, which
        // includes `SheetState::settle_onto`'s re-target gate, then short-circuited forever.
        if self.anchors.get().is_empty() {
            return;
        }
        self.dragging.set(true);
        self.apply_delta(delta);
    }

    /// Apply a delta that is NOT this node's own gesture — a nested-scroll delta a child could not use
    /// (`SheetNested::consume`). The offset moves the same way, but `is_dragging` stays as it was: a list
    /// being scrolled inside a sheet must not look like a drag of the sheet, or the flag can be left set by a
    /// release that starts no fling (measured: after one wheel tick inside a docked sheet, a window resize no
    /// longer moved the sheet, because the re-target gate read `is_dragging == true` forever). Compose keeps
    /// the two apart as well: a nested connection calls `dispatchRawDelta`, which never takes the drag mutex.
    pub fn scroll_delta(&self, delta: f32) {
        self.apply_delta(delta);
    }

    fn apply_delta(&self, delta: f32) {
        if self.anchors.get().is_empty() {
            return;
        }
        let off = self.offset.get();
        let base = if off.is_nan() { 0.0 } else { off };
        let min = self.anchors.get().min_position();
        let max = self.anchors.get().max_position();
        let new_offset = if !min.is_nan() && !max.is_nan() {
            (base + delta).clamp(min, max)
        } else {
            base + delta
        };
        self.offset.set(new_offset);
        // Fix: query closest by new_offset directly, not via target_value() which is self-locked by drag_target
        let new_target = self
            .anchors
            .get()
            .closest_anchor(new_offset)
            .unwrap_or_else(|| self.current_value.get());
        self.drag_target.set(Some(new_target));
        // velocity tracking: use the current delta/dt, not the previous frame's d0 (the first frame has velocity too)
        let now = Instant::now();
        if let Some((t0, _)) = self.last_drag.get() {
            let dt = now.duration_since(t0).as_secs_f32().max(1e-4);
            let v = delta / dt;
            self.last_velocity.set(v.clamp(-8000.0, 8000.0));
        } else {
            // First frame estimated at 16ms
            let v = delta / 0.016;
            self.last_velocity.set(v.clamp(-8000.0, 8000.0));
        }
        self.last_drag.set(Some((now, delta)));
        // Midpoint-threshold update of current_value: switch only when the (cur+neighbor)/2 midpoint is crossed
        let cur = self.current_value.get();
        let cur_pos = self.anchors.get().position_of(&cur);
        if !cur_pos.is_nan() {
            let anchors = self.anchors.get();
            // Adjacent anchor (Compose AnchoredDraggable's findNeighbor), not the one closest to new_offset
            let neighbor = if new_offset >= cur_pos {
                anchors
                    .pairs()
                    .filter(|(_, p)| **p > cur_pos)
                    .min_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(k, _)| k.clone())
            } else {
                anchors
                    .pairs()
                    .filter(|(_, p)| **p < cur_pos)
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(k, _)| k.clone())
            };
            if let Some(n) = neighbor {
                let n_pos = anchors.position_of(&n);
                if !n_pos.is_nan() {
                    let mid = (cur_pos + n_pos) / 2.0;
                    let should_switch = if new_offset >= cur_pos {
                        new_offset >= mid
                    } else {
                        new_offset <= mid
                    };
                    if should_switch && n != cur && (self.confirm_value_change)(&n) {
                        self.current_value.set(n);
                    }
                }
            }
        }
    }

    /// Drag end: settles onto the positionally closest anchor (no-velocity variant — uses a 50% position threshold).
    /// Returns the target value.
    pub fn settle(&self) -> T {
        let off = self.require_offset();
        let target = self
            .anchors
            .get()
            .closest_anchor(off)
            .unwrap_or_else(|| self.current_value.get());
        self.settle_to(&target);
        target
    }

    /// Drag end: settle with velocity (mirrors Compose `settle(velocity)` —
    /// velocity ≥ threshold goes to the next anchor along the direction, otherwise the positional threshold applies).
    ///
    /// - `velocity_threshold`: default 125 px/s (Compose AnchoredDraggableMinFlingVelocity)
    /// - `positional_threshold`: default distance/2
    pub fn settle_with_velocity(&self, velocity: f32, positional_threshold: Option<f32>) -> T {
        let off = self.require_offset();
        let target = self.compute_target(off, velocity, positional_threshold);
        self.settle_to(&target);
        target
    }

    /// Computes the settle target (mirrors Compose `computeTarget`)
    fn compute_target(
        &self,
        current_offset: f32,
        velocity: f32,
        positional_threshold: Option<f32>,
    ) -> T {
        if self.anchors.get().is_empty() {
            return self.current_value.get();
        }
        let anchors = self.anchors.get();
        if anchors.len() <= 1 {
            return anchors
                .closest_anchor(current_offset)
                .unwrap_or_else(|| self.current_value.get());
        }
        let is_moving = velocity.abs() > 0.0;
        // The token is used as-is: velocities here are LOGICAL px/s — the drag deltas come
        // from scene positions, which are `to_logical`-converted before they reach us — and
        // one dp is one logical px. Multiplying by the density asked for a PHYSICAL px/s gate
        // and made every fling threshold `density` times too strict on a HiDPI display (a
        // flick that reads as fast to the user springs back instead). `app.rs`'s
        // minimum-fling gate uses its 50 dp/s constant the same way.
        let velocity_threshold = self.velocity_threshold_dp;
        if !is_moving {
            return anchors
                .closest_anchor(current_offset)
                .unwrap_or_else(|| self.current_value.get());
        }
        let is_moving_forward = velocity > 0.0;
        if velocity.abs() >= velocity_threshold {
            // High velocity: next anchor along the direction
            return anchors
                .closest_anchor_directional(current_offset, is_moving_forward)
                .unwrap_or_else(|| {
                    anchors
                        .closest_anchor(current_offset)
                        .unwrap_or_else(|| self.current_value.get())
                });
        }
        // Low velocity: decide by positional threshold (default distance/2)
        let left = anchors
            .closest_anchor_directional(current_offset, false)
            .unwrap_or_else(|| {
                anchors
                    .closest_anchor(current_offset)
                    .unwrap_or_else(|| self.current_value.get())
            });
        let right = anchors
            .closest_anchor_directional(current_offset, true)
            .unwrap_or_else(|| {
                anchors
                    .closest_anchor(current_offset)
                    .unwrap_or_else(|| self.current_value.get())
            });
        let left_pos = anchors.position_of(&left);
        let right_pos = anchors.position_of(&right);
        let distance = (left_pos - right_pos).abs();
        let threshold = positional_threshold.unwrap_or(distance / 2.0);
        // Position of the starting anchor in the movement direction
        let start_pos = if is_moving_forward {
            left_pos
        } else {
            right_pos
        };
        let rel_pos = (start_pos - current_offset).abs();
        if rel_pos >= threshold {
            if is_moving_forward { right } else { left }
        } else {
            if is_moving_forward { left } else { right }
        }
    }

    /// Settles onto the given target (animated tween — Compose SnapAnimationSpec)
    fn settle_to(&self, target: &T) {
        self.dragging.set(false);
        let pos = self.anchors.get().position_of(target);
        if pos.is_nan() {
            return;
        }
        // confirm: roll back to the currently settled value on veto
        if (self.confirm_value_change)(target) {
            self.animate_to_pos(pos);
            self.settled_value.set(target.clone());
            self.current_value.set(target.clone());
            self.drag_target.set(None);
        } else {
            // veto: roll back to the currently settled value (both current_value/settled_value are reset)
            let prev = self.settled_value.get();
            let prev_pos = self.anchors.get().position_of(&prev);
            if !prev_pos.is_nan() {
                self.animate_to_pos(prev_pos);
            }
            self.settled_value.set(prev.clone());
            self.current_value.set(prev);
            self.drag_target.set(None);
        }
    }

    /// Programmatically settles onto the target (animated)
    pub fn animate_to(&self, target: T) {
        self.dragging.set(false);
        let pos = self.anchors.get().position_of(&target);
        if pos.is_nan() {
            // No such anchor: update the values only (Compose semantics)
            self.settled_value.set(target.clone());
            self.current_value.set(target);
            return;
        }
        if (self.confirm_value_change)(&target) {
            // Set the drag target — target_value() returns it with priority (Compose animateTo sets
            // dragTarget via anchoredDrag(targetValue=...))
            self.drag_target.set(Some(target.clone()));
            self.animate_to_pos(pos);
            self.settled_value.set(target.clone());
            self.current_value.set(target);
        }
    }

    /// Programmatically snaps to the target (no animation)
    pub fn snap_to(&self, target: T) {
        self.dragging.set(false);
        let pos = self.anchors.get().position_of(&target);
        if pos.is_nan() {
            self.settled_value.set(target.clone());
            self.current_value.set(target);
            return;
        }
        if (self.confirm_value_change)(&target) {
            self.offset.set(pos);
            self.settled_value.set(target.clone());
            self.current_value.set(target);
        }
    }

    /// Animates offset to the given position (tween)
    fn animate_to_pos(&self, pos: f32) {
        let off = self.offset.peek();
        let from = if off.is_nan() { pos } else { off };
        if from == pos {
            return;
        }
        crate::animation::push_animatable(
            self.offset.clone(),
            pos,
            crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                std::time::Duration::from_millis(250),
                crate::animation::interpolator::EaseOutCubic::new(),
            )),
        );
    }

    /// Last fling velocity (px/s) with hold-still expiry: returns 0 when the finger
    /// has not moved for longer than [`VELOCITY_EXPIRY_MS`]. Without expiry a stale
    /// velocity (e.g. drag halfway, hold 1s, release) would fling the sheet to a far
    /// anchor on release — Compose's VelocityTracker drops old samples the same way.
    pub fn last_velocity(&self) -> f32 {
        match self.last_drag.peek() {
            Some((t, _)) if t.elapsed().as_millis() > VELOCITY_EXPIRY_MS => 0.0,
            _ => self.last_velocity.get(),
        }
    }

    /// Whether an animation is in flight (offset has an animation)
    pub fn is_animation_running(&self) -> bool {
        crate::animation::has_animation_for_state(self.offset.state_id())
    }

    /// True while a gesture — not a tween — owns the offset: set by the first
    /// [`Self::drag_delta`] after a down, cleared when the gesture settles
    /// (`settle`/`settle_with_velocity`) or a programmatic target takes over
    /// (`animate_to`/`snap_to`). Callers that re-align or clamp the offset need this:
    /// a finger's position must not be overwritten by bookkeeping, and a settle that has
    /// not finished is a tween (see [`Self::is_animation_running`]), not a drag.
    pub fn is_dragging(&self) -> bool {
        self.dragging.peek()
    }

    /// Sets the value-change confirmation callback (Arc-shared, still effective after Clone)
    pub fn set_confirm_value_change(&mut self, f: impl Fn(&T) -> bool + Send + Sync + 'static) {
        self.confirm_value_change = std::sync::Arc::new(f);
    }

    /// Fling threshold for [`Self::settle_with_velocity`], in dp/s (default 125 — Compose's
    /// `AnchoredDraggableMinFlingVelocity`). Above it a release snaps along the fling
    /// direction; below it the release snaps to the nearest anchor. Components with their
    /// own token raise it: the navigation drawer uses 400.dp (`DrawerVelocityThreshold`),
    /// so a lazy drag across half the drawer does not fling it open.
    pub fn set_velocity_threshold_dp(&mut self, dp: f32) {
        self.velocity_threshold_dp = dp;
    }
}

impl<T: Clone + PartialEq + Eq + Ord + 'static> Clone for AnchoredDraggableState<T> {
    fn clone(&self) -> Self {
        Self {
            offset: self.offset.clone(),
            current_value: self.current_value.clone(),
            settled_value: self.settled_value.clone(),
            drag_target: self.drag_target.clone(),
            anchors: self.anchors.clone(),
            confirm_value_change: std::sync::Arc::clone(&self.confirm_value_change),
            last_velocity: self.last_velocity.clone(),
            last_drag: self.last_drag.clone(),
            velocity_threshold_dp: self.velocity_threshold_dp,
            dragging: self.dragging.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
    enum V {
        A,
        B,
        C,
    }

    fn anchors() -> DraggableAnchors<V> {
        DraggableAnchors::new(vec![(V::A, 0.0), (V::B, 100.0), (V::C, 200.0)])
    }

    #[test]
    fn a_drag_against_no_anchors_does_not_mark_the_state_as_dragging() {
        // `drag_delta` used to set the flag BEFORE checking the anchor set, so a drag that could not be
        // applied (anchors not computed yet) left `is_dragging()` true forever — and `SheetState`'s re-target
        // gate reads exactly that flag.
        let s: AnchoredDraggableState<V> = AnchoredDraggableState::new(V::A);
        assert!(s.position_of(&V::A).is_nan(), "no anchors yet");
        s.drag_delta(40.0);
        assert!(
            !s.is_dragging(),
            "nothing was dragged, so nothing is being dragged"
        );
        // With anchors the flag does go up, and a settle clears it again.
        s.update_anchors(anchors());
        s.drag_delta(40.0);
        assert!(s.is_dragging());
        s.settle_with_velocity(0.0, None);
        assert!(!s.is_dragging());
    }

    #[test]
    fn closest_anchor_works() {
        let a = anchors();
        assert_eq!(a.closest_anchor(0.0), Some(V::A));
        assert_eq!(a.closest_anchor(49.0), Some(V::A));
        assert_eq!(a.closest_anchor(51.0), Some(V::B));
        assert_eq!(a.closest_anchor(150.0), Some(V::B));
        assert_eq!(a.closest_anchor(199.0), Some(V::C));
        // Directional queries
        assert_eq!(a.closest_anchor_directional(50.0, true), Some(V::B)); // above
        assert_eq!(a.closest_anchor_directional(50.0, false), Some(V::A)); // below
        assert_eq!(a.closest_anchor_directional(0.0, false), Some(V::A));
    }

    #[test]
    fn update_anchors_initializes_offset() {
        let s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        assert!(!s.offset().is_nan());
        assert_eq!(s.offset(), 0.0);
        assert_eq!(s.current_value(), V::A);
    }

    #[test]
    fn drag_updates_offset_and_current_value() {
        let mut s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        // Drag to 60 (past B's midpoint at 50) → current_value updates to B
        s.drag_delta(60.0);
        assert_eq!(s.offset(), 60.0);
        assert_eq!(s.current_value(), V::B);
        // Continue to 160 (past C's midpoint at 150) → C
        s.drag_delta(100.0);
        assert_eq!(s.offset(), 160.0);
        assert_eq!(s.current_value(), V::C);
    }

    #[test]
    fn drag_clamps_to_bounds() {
        let mut s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.drag_delta(-500.0);
        assert_eq!(s.offset(), 0.0); // clamped to min (A=0)
        s.drag_delta(10000.0);
        assert_eq!(s.offset(), 200.0); // clamped to max (C=200)
    }

    #[test]
    fn settle_uses_closest_anchor() {
        let mut s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.drag_delta(40.0); // 40 → closest A (dist 40) vs B (dist 60)
        let target = s.settle();
        assert_eq!(target, V::A);
        assert_eq!(s.settled_value(), V::A);
        // 60 → closest B
        s.drag_delta(60.0);
        let target = s.settle();
        assert_eq!(target, V::B);
    }

    #[test]
    fn settle_with_velocity_direction() {
        let mut s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.drag_delta(30.0); // at 30, closest is A
        // High velocity upward (negative velocity = forward) → should pick A (next along the direction = none below) → back to A
        let t = s.settle_with_velocity(-500.0, None);
        assert_eq!(t, V::A);
        // High velocity downward (positive velocity) → next along the direction = B
        s.drag_delta(0.0); // reset to 30
        let t2 = s.settle_with_velocity(500.0, None);
        assert_eq!(t2, V::B);
    }

    #[test]
    fn animate_to_sets_value_and_offset_target() {
        let s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.animate_to(V::C);
        assert_eq!(s.settled_value(), V::C);
        assert_eq!(s.current_value(), V::C);
        // offset animation in flight (target C=200)
        assert!(s.is_animation_running() || s.offset() == 200.0);
    }

    #[test]
    fn confirm_value_change_veto_rolls_back() {
        let mut s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.set_confirm_value_change(|v| *v != V::B); // veto B
        s.drag_delta(120.0); // at 120: closest is B(100), confirming target B
        let t = s.settle();
        // B was vetoed → settle_to rolls back to settled_value (A)
        assert_eq!(t, V::B); // the target computed by settle is B
        assert_eq!(s.settled_value(), V::A); // rolled back to A
        assert_eq!(s.current_value(), V::A);
    }

    #[test]
    fn stale_drag_velocity_expires_to_zero() {
        // Bug: drag halfway, hold still, release — the release must NOT fling on the
        // stale velocity. last_velocity() expires samples older than 100ms.
        let s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.drag_delta(60.0); // fast move → nonzero tracked velocity
        assert!(s.last_velocity().abs() > 0.0, "fresh drag has velocity");
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(
            s.last_velocity(),
            0.0,
            "velocity must expire after hold-still past the horizon"
        );
    }

    #[test]
    fn settle_after_hold_still_uses_position() {
        // End-to-end of the expiry: drag toward B, hold, release → positional settle
        // (closest anchor), NOT a velocity fling along the stale direction.
        let s = AnchoredDraggableState::new(V::A);
        s.update_anchors(anchors());
        s.drag_delta(40.0); // 40: closest A (dist 40 vs B dist 60)
        std::thread::sleep(std::time::Duration::from_millis(150));
        let t = s.settle_with_velocity(s.last_velocity(), None);
        assert_eq!(
            t,
            V::A,
            "expired velocity → positional settle to closest anchor"
        );
    }
}
