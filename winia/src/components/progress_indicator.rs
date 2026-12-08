//! Progress Indicator component — modeled after material3 `LinearProgressIndicator` / `CircularProgressIndicator`
//! (Compose material3 ProgressIndicator.kt + M3 token v0_7_0)
//!
//! M3 implementation notes (alignment items):
//! - **Two shapes**: Linear (240×4dp track + 4dp dot stop indicator) and Circular
//!   (40dp circle + 4dp arc), `TrackThickness = 4dp`, `TrackActiveSpace = 4dp`;
//! - **Two behaviors**: Determinate (`progress` 0..1, indicator segment + track segment + stop) and
//!   Indeterminate (infinitely repeating animation, no track-gap semantics) — Compose splits the two on the same API;
//! - **Colors**: active = Primary, track = SecondaryContainer (`ActiveIndicatorColor/
//!   TrackColor`); indeterminate circular has no track (Transparent);
//! - **Linear gap semantics**: with Round cap `adjustedGap = gap + strokeWidth` (the caps at both ends
//!   each take half the width, so the visual gap is larger); the track starts at `progress + min(progress, gapFraction)`
//!   (the gap shrinks at small progress to avoid overlap);
//! - **Linear stop indicator**: a 4dp dot at the end of the track (`StopSize`), `StopIndicatorTrailing
//!   Space = 6dp` as the limit, color = the active color;
//! - **Indeterminate animation** (modeled after the Compose infinite keyframes) — Linear: 4 lines (two
//!   head/tail pairs, 1750ms cycle, `EasingEmphasizedAccelerate(0.3,0,0.8,0.15)`);
//!   Circular: global rotation 1080°/6s linear + extra rotation in 90° steps (`EmphasizedDecelerate(0.05,
//!   0.7,0.1,1)`) + progress breathing 0.1↔0.87 (`Standard(0.2,0,0,1)`);
//! - **Stroke cap**: default Round (`LinearStrokeCap/CircularDeterminateStrokeCap`);
//!   falls back to Butt when `height > width` (Compose-compatible logic);
//! - **Circular geometry**: the arc insets by strokeWidth/2 so the stroke midpoint stays on the diameter;
//!   startAngle = 270° (12 o'clock); the gap is converted to a sweep angle via arc length / circumference.
//!
//! Architecture: same as Slider — custom Canvas drawing via `Modifier::draw()`; the indeterminate animation
//! uses `remember_infinite_transition` (frame driving lives in app.rs).

use crate::animation::{InfiniteRepeatableSpec, interpolator};
use crate::composable;
use crate::graphics::Color;
use crate::layout::BoxLayout;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::theme::{ThemeColors, WiniaTheme};
use std::sync::Arc;
use std::time::Duration;

/// Linear indicator default width (Compose `LinearIndicatorWidth = 240dp` — the spec defines no token)
pub const LINEAR_INDICATOR_WIDTH: f32 = 240.0;
/// Linear indicator default height (`LinearProgressIndicatorTokens.Height = 4dp`)
pub const LINEAR_INDICATOR_HEIGHT: f32 = 4.0;
/// Linear stop indicator diameter (`LinearProgressIndicatorTokens.StopSize = 4dp`)
pub const LINEAR_STOP_SIZE: f32 = 4.0;
/// Maximum offset of the stop indicator from the end (`StopIndicatorTrailingSpace = 6dp`)
pub const STOP_INDICATOR_TRAILING_SPACE: f32 = 6.0;
/// Circular indicator diameter (`CircularProgressIndicatorTokens.Size = 40dp`)
pub const CIRCULAR_INDICATOR_DIAMETER: f32 = 40.0;
/// Circular arc width (`CircularProgressIndicatorTokens.TrackThickness = 4dp`)
pub const CIRCULAR_STROKE_WIDTH: f32 = 4.0;
/// Gap between indicator and track (`Linear/CircularProgressIndicatorTokens.TrackActiveSpace = 4dp`)
pub const TRACK_ACTIVE_SPACE: f32 = 4.0;

/// Stroke endpoint shape (modeled after Compose `StrokeCap` — an enum used internally by the winia components)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressIndicatorStrokeCap {
    /// Flat (no extension)
    Butt,
    /// Round (extends by half the width at both ends)
    Round,
}

impl ProgressIndicatorStrokeCap {
    pub(crate) fn to_skia(self) -> skia_safe::paint::Cap {
        match self {
            Self::Butt => skia_safe::paint::Cap::Butt,
            Self::Round => skia_safe::paint::Cap::Round,
        }
    }
}

/// Default values (modeled after Compose `ProgressIndicatorDefaults`)
pub struct ProgressIndicatorDefaults;

impl ProgressIndicatorDefaults {
    /// Linear/Circular indicator color (`ProgressIndicatorTokens.ActiveIndicatorColor = Primary`)
    pub fn indicator_color(theme: &ThemeColors) -> Color {
        theme.primary
    }
    /// Linear/Circular (determinate) track color (`ProgressIndicatorTokens.TrackColor = SecondaryContainer`)
    pub fn track_color(theme: &ThemeColors) -> Color {
        theme.secondary_container
    }
    /// Linear default stroke cap (`LinearStrokeCap = Round`)
    pub fn linear_stroke_cap() -> ProgressIndicatorStrokeCap {
        ProgressIndicatorStrokeCap::Round
    }
    /// Circular default stroke cap (`CircularDeterminateStrokeCap = Round`)
    pub fn circular_stroke_cap() -> ProgressIndicatorStrokeCap {
        ProgressIndicatorStrokeCap::Round
    }
    /// Animation spec for determinate progress transitions (modeled after `ProgressIndicatorDefaults.ProgressAnimationSpec` —
    /// a Spring with no bouncing plus very low stiffness, threshold 1/1000)
    pub fn progress_animation_spec() -> crate::animation::AnimationSpec {
        crate::animation::AnimationSpec::Spring(crate::animation::SpringSpec {
            damping_ratio: crate::animation::SpringSpec::DAMPING_RATIO_NO_BOUNCY,
            stiffness: crate::animation::SpringSpec::STIFFNESS_VERY_LOW,
            mass: 1.0,
            threshold: 1.0 / 1000.0,
        })
    }
}

// ═══════════════════════════════════════════════════════
// Indeterminate animation specs (modeled after the Compose linear/circularIndeterminate*Spec)
// ═══════════════════════════════════════════════════════

/// M3 `MotionTokens.EasingEmphasizedAccelerateCubicBezier` — Linear line animation
fn emphasized_accelerate() -> Arc<dyn interpolator::Interpolator> {
    interpolator::CubicBezier::new(0.3, 0.0, 0.8, 0.15).into()
}

/// M3 `MotionTokens.EasingStandardCubicBezier` — Circular progress breathing
fn standard_easing() -> Arc<dyn interpolator::Interpolator> {
    interpolator::CubicBezier::new(0.2, 0.0, 0.0, 1.0).into()
}

/// Linear total cycle duration (`LinearAnimationDuration = 1750ms`)
const LINEAR_ANIMATION_DURATION_MS: u64 = 1750;

/// Builds the head/tail infinite animation spec for one line: after the delay it eases from 0 to 1 and holds until the end of the cycle
fn linear_line_spec(delay_ms: u64, duration_ms: u64) -> InfiniteRepeatableSpec {
    let total = LINEAR_ANIMATION_DURATION_MS as f32;
    let e = emphasized_accelerate();
    // keyframes: (progress within the cycle 0..1, value 0..1, interpolator between segments)
    // aligned with Compose `keyframes { durationMillis=1750; 0 at delay; 1 at delay+dur }`:
    // both the hold segment (0→0) and the rising segment (0→1) use EmphasizedAccelerate
    let frames = vec![
        (0.0, 0.0, e.clone()),
        (delay_ms as f32 / total, 0.0, e.clone()),
        ((delay_ms + duration_ms) as f32 / total, 1.0, e.clone()),
    ];
    InfiniteRepeatableSpec::restart_keyframes(
        Duration::from_millis(LINEAR_ANIMATION_DURATION_MS),
        frames,
    )
}

/// Linear first line head: starts at 0ms, reaches 1 over 1000ms
pub(crate) fn linear_first_line_head_spec() -> InfiniteRepeatableSpec {
    linear_line_spec(0, 1000)
}

/// Linear first line tail: starts at 250ms, reaches 1 over 1000ms
pub(crate) fn linear_first_line_tail_spec() -> InfiniteRepeatableSpec {
    linear_line_spec(250, 1000)
}

/// Linear second line head: starts at 650ms, reaches 1 over 850ms
pub(crate) fn linear_second_line_head_spec() -> InfiniteRepeatableSpec {
    linear_line_spec(650, 850)
}

/// Linear second line tail: starts at 900ms, reaches 1 over 850ms
pub(crate) fn linear_second_line_tail_spec() -> InfiniteRepeatableSpec {
    linear_line_spec(900, 850)
}

/// Circular global rotation: 0→1080° linear over 6000ms (`circularIndeterminateGlobalRotationAnimationSpec`)
pub(crate) fn circular_global_rotation_spec() -> InfiniteRepeatableSpec {
    InfiniteRepeatableSpec::restart_tween(
        Duration::from_millis(6000),
        crate::animation::TweenSpec::new(Duration::from_millis(6000), interpolator::Linear::new()),
    )
}

/// Circular extra rotation: 90° steps over 6000ms keyframes (`circularIndeterminateRotationAnimationSpec`)
///
/// ⚠ the easing assignment strictly matches Compose source semantics (verified against VectorizedKeyframesSpec):
/// `using E` applies to the interval starting at the segment's start keyframe, and timestamps implicitly fill in 0/durationMillis
/// (no explicit frame → LinearEasing). In Compose, the easing of `90f at 300 using Decelerate`
/// only lands on the hold segment [300, 1500] (value unchanged, zero visual effect) — **all animated segments are effectively linear**.
/// The 0→90° segment was once set to Decelerate by mistake (initial slope 0.7/0.05 = 14× the linear speed → it lunges forward,
/// and stutters in practice). winia takes the easing of the segment's end keyframe, so the mapping is all-Linear for the arrival frames.
pub(crate) fn circular_additional_rotation_spec() -> InfiniteRepeatableSpec {
    let linear: Arc<dyn interpolator::Interpolator> = Arc::new(interpolator::Linear::new());
    let total = 6000.0f32;
    let frames = vec![
        (0.0, 0.0, linear.clone()),
        (300.0 / total, 0.25, linear.clone()), // [0, 300ms] 0°→90°: Linear (Compose implicit 0ms frame)
        (1500.0 / total, 0.25, linear.clone()), // hold until 1500ms
        (1800.0 / total, 0.5, linear.clone()), // [1500, 1800ms] 90→180°: Linear
        (3000.0 / total, 0.5, linear.clone()), // hold until 3000ms
        (3300.0 / total, 0.75, linear.clone()), // [3000, 3300ms] 180→270°: Linear
        (4500.0 / total, 0.75, linear.clone()), // hold until 4500ms
        (4800.0 / total, 1.0, linear.clone()), // [4500, 4800ms] 270→360°: Linear
    ];
    InfiniteRepeatableSpec::restart_keyframes(Duration::from_millis(6000), frames)
}

/// Circular progress breathing: 0.1→0.87→0.1 (`circularIndeterminateProgressAnimationSpec`)
pub(crate) fn circular_progress_spec() -> InfiniteRepeatableSpec {
    let standard = standard_easing();
    let linear: Arc<dyn interpolator::Interpolator> = Arc::new(interpolator::Linear::new());
    // Compose source semantics: the segment [0, 3000ms] (0.1→0.87) starts from the implicit 0ms frame → Linear;
    // the segment [3000, 6000ms] (0.87→0.1) starts at `0.87 at 3000 using Standard` → Standard.
    // winia takes the easing of the segment's end keyframe: the rising segment's end frame 0.5 gets Linear, the falling segment's end frame 1.0 gets Standard
    let frames = vec![
        (0.0, 0.0, linear.clone()),
        (0.5, 1.0, linear.clone()),
        (1.0, 0.0, standard.clone()),
    ];
    InfiniteRepeatableSpec::restart_keyframes(Duration::from_millis(6000), frames)
}

// ═══════════════════════════════════════════════════════
// LinearProgressIndicator
// ═══════════════════════════════════════════════════════

/// Linear progress indicator (modeled after Compose `LinearProgressIndicator`)
///
/// determinate: `LinearProgressIndicator::new(progress)` (progress 0..1, clamped when out of range);
/// indeterminate: `LinearProgressIndicator::indeterminate()` (infinite line animation, ignores progress).
#[derive(Clone)]
pub struct LinearProgressIndicator {
    progress: f32,
    indeterminate: bool,
    modifier: Modifier,
    color: Option<Color>,
    track_color: Option<Color>,
    stroke_cap: ProgressIndicatorStrokeCap,
    gap_size: f32,
    draw_stop_indicator: bool,
}

impl LinearProgressIndicator {
    /// determinate constructor: progress 0..1 (clamped automatically when out of range)
    pub fn new(progress: f32) -> Self {
        Self {
            progress,
            indeterminate: false,
            modifier: Modifier::new(),
            color: None,
            track_color: None,
            stroke_cap: ProgressIndicatorDefaults::linear_stroke_cap(),
            gap_size: TRACK_ACTIVE_SPACE,
            draw_stop_indicator: true,
        }
    }

    /// indeterminate constructor: infinite animation (ignores progress)
    pub fn indeterminate() -> Self {
        Self::new(0.0).indeterminate_mode()
    }

    fn indeterminate_mode(mut self) -> Self {
        self.indeterminate = true;
        // indeterminate has no stop indicator (Compose draws the stop only in determinate)
        self.draw_stop_indicator = false;
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    /// Indicator color (default Primary)
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Track color (default SecondaryContainer)
    pub fn track_color(mut self, color: Color) -> Self {
        self.track_color = Some(color);
        self
    }

    /// Endpoint shape (default Round)
    pub fn stroke_cap(mut self, cap: ProgressIndicatorStrokeCap) -> Self {
        self.stroke_cap = cap;
        self
    }

    /// Gap between indicator and track (dp, default 4 — `TrackActiveSpace`)
    pub fn gap_size(mut self, gap: f32) -> Self {
        self.gap_size = gap.max(0.0);
        self
    }

    /// Whether to draw the trailing stop indicator (default true, only effective in determinate)
    pub fn draw_stop_indicator(mut self, draw: bool) -> Self {
        self.draw_stop_indicator = draw;
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.progress);
        ctx.changed(&self.indeterminate);
        ctx.changed(&self.color);
        ctx.changed(&self.track_color);
        ctx.changed(&self.stroke_cap);
        ctx.changed(&self.gap_size);
        ctx.changed(&self.draw_stop_indicator);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let color = self
            .color
            .unwrap_or_else(|| ProgressIndicatorDefaults::indicator_color(&theme));
        let track_color = self
            .track_color
            .unwrap_or_else(|| ProgressIndicatorDefaults::track_color(&theme));
        let cap = self.stroke_cap;
        let gap = self.gap_size;

        let m = if self.indeterminate {
            // Infinite animation: 4 lines (first/second × head/tail) — remember_infinite_transition
            // lifetime bound to the composition point (disposed automatically via on_remove)
            let mut inf = ctx.remember_infinite_transition();
            let fh = inf.animate_float(ctx, 0.0, 1.0, linear_first_line_head_spec());
            let ft = inf.animate_float(ctx, 0.0, 1.0, linear_first_line_tail_spec());
            let sh = inf.animate_float(ctx, 0.0, 1.0, linear_second_line_head_spec());
            let st = inf.animate_float(ctx, 0.0, 1.0, linear_second_line_tail_spec());
            Modifier::new()
                .size(LINEAR_INDICATOR_WIDTH, LINEAR_INDICATOR_HEIGHT)
                .draw_node(LinearIndeterminateNode {
                    color,
                    track_color,
                    cap,
                    gap,
                    fh: fh.clone(),
                    ft: ft.clone(),
                    sh: sh.clone(),
                    st: st.clone(),
                })
        } else {
            let progress = self.progress;
            let draw_stop = self.draw_stop_indicator;
            Modifier::new()
                .size(LINEAR_INDICATOR_WIDTH, LINEAR_INDICATOR_HEIGHT)
                .draw_node(LinearDeterminateNode {
                    color,
                    track_color,
                    cap,
                    gap,
                    progress,
                    draw_stop,
                })
        };

        // Accessibility: a progress bar that reports only its role tells a screen reader nothing —
        // the value is what the widget IS. Determinate bars report it (Compose's
        // `ProgressBarRangeInfo`); an indeterminate one has no value to report, which is not the same
        // as zero, so it stays silent about progress and announces itself as a progress bar only.
        let m = m.semantics(match self.indeterminate {
            true => crate::semantics::SemanticsConfig::new()
                .role(crate::semantics::SemanticsRole::ProgressBar),
            false => crate::semantics::SemanticsConfig::new()
                .role(crate::semantics::SemanticsRole::ProgressBar)
                .state(crate::semantics::SemanticsState::new().progress(self.progress, 0.0, 1.0)),
        });

        let m = m.then(self.modifier);
        match ctx.start_restartable_group(key, m, BoxLayout::new()) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {}
        }
        ctx.end_restartable_group();
    }
}

// ═══════════════════════════════════════════════════════
// Linear drawing (aligned with Compose drawLinearIndicator / determinate / indeterminate)
// ═══════════════════════════════════════════════════════

/// Draws a horizontal line (fraction is relative to the component width, y centered; modeled after Compose `drawLinearIndicator`)
fn draw_linear_indicator(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    start_fraction: f32,
    end_fraction: f32,
    color: Color,
    stroke_width: f32,
    cap: ProgressIndicatorStrokeCap,
) {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    // draw starting from the vertical center of the stroke
    let y_offset = rect.top + h / 2.0;
    let bar_start = rect.left + start_fraction * w;
    let bar_end = rect.left + end_fraction * w;

    let mut paint = skia_safe::Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(stroke_width);
    paint.set_color(skia_color(color));

    // falls back to Butt when there is not enough room to draw the cap (same as Compose)
    if cap == ProgressIndicatorStrokeCap::Butt || h > w {
        paint.set_stroke_cap(skia_safe::paint::Cap::Butt);
        canvas.draw_line(
            skia_safe::Point::new(bar_start, y_offset),
            skia_safe::Point::new(bar_end, y_offset),
            &paint,
        );
    } else {
        // Round cap needs to reserve room for the cap: the endpoint insets by strokeWidth/2
        let stroke_cap_offset = stroke_width / 2.0;
        let adjusted_start = bar_start.clamp(
            rect.left + stroke_cap_offset,
            rect.right - stroke_cap_offset,
        );
        let adjusted_end = bar_end.clamp(
            rect.left + stroke_cap_offset,
            rect.right - stroke_cap_offset,
        );
        if (end_fraction - start_fraction).abs() > 0.0 {
            paint.set_stroke_cap(skia_safe::paint::Cap::Round);
            canvas.draw_line(
                skia_safe::Point::new(adjusted_start, y_offset),
                skia_safe::Point::new(adjusted_end, y_offset),
                &paint,
            );
        }
    }
}

/// Draws the stop indicator at the end of the track (round or square depending on the cap; modeled after Compose `drawStopIndicator`)
fn draw_stop_indicator(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    stop_size: f32,
    color: Color,
    cap: ProgressIndicatorStrokeCap,
) {
    let h = rect.height();
    if h <= 0.0 {
        return;
    }
    // the stop must not exceed the track height
    let adjusted_stop_size = stop_size.min(h);
    // at large heights, limit the stop offset (StopIndicatorTrailingSpace = 6dp)
    let stop_offset = ((h - adjusted_stop_size) / 2.0).min(STOP_INDICATOR_TRAILING_SPACE);
    let cx = rect.right - adjusted_stop_size / 2.0 - stop_offset;
    let cy = rect.top + h / 2.0;
    let mut paint = skia_safe::Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia_color(color));
    if cap == ProgressIndicatorStrokeCap::Round {
        canvas.draw_circle(
            skia_safe::Point::new(cx, cy),
            adjusted_stop_size / 2.0,
            &paint,
        );
    } else {
        let r = skia_safe::Rect::from_xywh(
            cx - adjusted_stop_size / 2.0,
            cy - adjusted_stop_size / 2.0,
            adjusted_stop_size,
            adjusted_stop_size,
        );
        canvas.draw_rect(r, &paint);
    }
}

/// determinate linear progress (modeled after the Compose determinate branch)
pub(crate) fn draw_linear_determinate(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    color: Color,
    track_color: Color,
    cap: ProgressIndicatorStrokeCap,
    gap_size: f32,
    progress: f32,
    draw_stop: bool,
) {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let stroke_width = h;
    // with Round cap the visual gap = gap + the cap extension at both ends (same as Compose)
    let adjusted_gap_size = if cap == ProgressIndicatorStrokeCap::Butt || h > w {
        gap_size
    } else {
        gap_size + stroke_width
    };
    let gap_fraction = adjusted_gap_size / w;
    let p = progress.clamp(0.0, 1.0);

    // track: from progress + min(progress, gapFraction) to 1 (the gap shrinks at small progress to avoid overlap)
    let track_start = p + p.min(gap_fraction);
    if track_start <= 1.0 {
        draw_linear_indicator(
            canvas,
            rect,
            track_start,
            1.0,
            track_color,
            stroke_width,
            cap,
        );
    }
    // indicator: from 0 to progress
    draw_linear_indicator(canvas, rect, 0.0, p, color, stroke_width, cap);
    // stop: the dot at the end of the track
    if draw_stop {
        draw_stop_indicator(canvas, rect, LINEAR_STOP_SIZE, color, cap);
    }
}

/// Linear indeterminate draw node (exp/progress-node migration probe: the original `.draw` anonymous closure).
///
/// Mirrors the `SliderTrackNode` shape (`slider.rs`): a named struct + `DrawNode`, with `draw`
/// reusing the original drawing functions; `node_key` covers all static visual parameters. The 4 infinite animation values
/// (fh/ft/sh/st) are transient values peeked per frame and MUST NOT enter the key (if they did, it would Enter every frame;
/// redraw is driven per frame by the animation engine via `request_redraw`, unrelated to Skip — this probe verifies that convention).
#[derive(Debug)]
pub(crate) struct LinearIndeterminateNode {
    pub(crate) color: Color,
    pub(crate) track_color: Color,
    pub(crate) cap: ProgressIndicatorStrokeCap,
    pub(crate) gap: f32,
    /// Infinite animation progress of the 4 lines (peeked at render time, not part of the key)
    pub(crate) fh: crate::runtime::state::Visual<f32>,
    pub(crate) ft: crate::runtime::state::Visual<f32>,
    pub(crate) sh: crate::runtime::state::Visual<f32>,
    pub(crate) st: crate::runtime::state::Visual<f32>,
}

impl crate::modifier::DrawNode for LinearIndeterminateNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        draw_linear_indeterminate(
            canvas,
            rect,
            self.color,
            self.track_color,
            self.cap,
            self.gap,
            self.fh.peek(),
            self.ft.peek(),
            self.sh.peek(),
            self.st.peek(),
        );
    }
    fn node_key(&self) -> String {
        format!(
            "linear-indeterminate:{:?}:{:?}:{}:{}",
            self.color,
            self.track_color,
            self.cap as u8,
            self.gap.to_bits(),
        )
    }
}

/// Linear determinate draw node (static progress, no animation values — progress is part of the key).
#[derive(Debug)]
pub(crate) struct LinearDeterminateNode {
    pub(crate) color: Color,
    pub(crate) track_color: Color,
    pub(crate) cap: ProgressIndicatorStrokeCap,
    pub(crate) gap: f32,
    pub(crate) progress: f32,
    pub(crate) draw_stop: bool,
}

impl crate::modifier::DrawNode for LinearDeterminateNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        draw_linear_determinate(
            canvas,
            rect,
            self.color,
            self.track_color,
            self.cap,
            self.gap,
            self.progress,
            self.draw_stop,
        );
    }
    fn node_key(&self) -> String {
        format!(
            "linear-determinate:{:?}:{:?}:{}:{}:{}:{}",
            self.color,
            self.track_color,
            self.cap as u8,
            self.gap.to_bits(),
            self.progress.to_bits(),
            self.draw_stop,
        )
    }
}

/// indeterminate linear progress (modeled after the Compose indeterminate branch — two lines + three track segments)
pub(crate) fn draw_linear_indeterminate(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    color: Color,
    track_color: Color,
    cap: ProgressIndicatorStrokeCap,
    gap_size: f32,
    first_line_head: f32,
    first_line_tail: f32,
    second_line_head: f32,
    second_line_tail: f32,
) {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let stroke_width = h;
    let adjusted_gap_size = if cap == ProgressIndicatorStrokeCap::Butt || h > w {
        gap_size
    } else {
        gap_size + stroke_width
    };
    let gap_fraction = adjusted_gap_size / w;

    // track before Line 1 (exists until the line1 head reaches 1-gap)
    if first_line_head < 1.0 - gap_fraction {
        let start = if first_line_head > 0.0 {
            first_line_head + gap_fraction
        } else {
            0.0
        };
        draw_linear_indicator(canvas, rect, start, 1.0, track_color, stroke_width, cap);
    }

    // Line 1 (exists while head - tail > 0)
    if first_line_head - first_line_tail > 0.0 {
        draw_linear_indicator(
            canvas,
            rect,
            first_line_head,
            first_line_tail,
            color,
            stroke_width,
            cap,
        );
    }

    // track between Line 1 and Line 2
    if first_line_tail > gap_fraction {
        let start = if second_line_head > 0.0 {
            second_line_head + gap_fraction
        } else {
            0.0
        };
        let end = if first_line_tail < 1.0 {
            first_line_tail - gap_fraction
        } else {
            1.0
        };
        draw_linear_indicator(canvas, rect, start, end, track_color, stroke_width, cap);
    }

    // Line 2
    if second_line_head - second_line_tail > 0.0 {
        draw_linear_indicator(
            canvas,
            rect,
            second_line_head,
            second_line_tail,
            color,
            stroke_width,
            cap,
        );
    }

    // track after Line 2
    if second_line_tail > gap_fraction {
        let end = if second_line_tail < 1.0 {
            second_line_tail - gap_fraction
        } else {
            1.0
        };
        draw_linear_indicator(canvas, rect, 0.0, end, track_color, stroke_width, cap);
    }
}

fn skia_color(c: Color) -> skia_safe::Color {
    skia_safe::Color::from_argb(c.a, c.r, c.g, c.b)
}

// ═══════════════════════════════════════════════════════
// CircularProgressIndicator
// ═══════════════════════════════════════════════════════

/// Circular progress indicator (modeled after Compose `CircularProgressIndicator`)
///
/// determinate: `CircularProgressIndicator::new(progress)` (0..1, clockwise from the 12 o'clock position);
/// indeterminate: `CircularProgressIndicator::indeterminate()` (rotation + progress breathing animation,
/// no track — `circularIndeterminateTrackColor = Transparent`).
#[derive(Clone)]
pub struct CircularProgressIndicator {
    progress: f32,
    indeterminate: bool,
    modifier: Modifier,
    color: Option<Color>,
    track_color: Option<Color>,
    stroke_width: f32,
    stroke_cap: ProgressIndicatorStrokeCap,
    gap_size: f32,
}

impl CircularProgressIndicator {
    /// determinate constructor: progress 0..1 (clamped automatically when out of range)
    pub fn new(progress: f32) -> Self {
        Self {
            progress,
            indeterminate: false,
            modifier: Modifier::new(),
            color: None,
            track_color: None,
            stroke_width: CIRCULAR_STROKE_WIDTH,
            stroke_cap: ProgressIndicatorDefaults::circular_stroke_cap(),
            gap_size: TRACK_ACTIVE_SPACE,
        }
    }

    /// indeterminate constructor: infinite rotation animation
    pub fn indeterminate() -> Self {
        Self::new(0.0).indeterminate_mode()
    }

    fn indeterminate_mode(mut self) -> Self {
        self.indeterminate = true;
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    /// Indicator color (default Primary)
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Track color (default SecondaryContainer; indeterminate has no track)
    pub fn track_color(mut self, color: Color) -> Self {
        self.track_color = Some(color);
        self
    }

    /// Arc width (dp, default 4 — `TrackThickness`)
    pub fn stroke_width(mut self, width: f32) -> Self {
        self.stroke_width = width.max(0.0);
        self
    }

    /// Endpoint shape (default Round)
    pub fn stroke_cap(mut self, cap: ProgressIndicatorStrokeCap) -> Self {
        self.stroke_cap = cap;
        self
    }

    /// Gap between indicator and track (dp, default 4 — `TrackActiveSpace`)
    pub fn gap_size(mut self, gap: f32) -> Self {
        self.gap_size = gap.max(0.0);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.progress);
        ctx.changed(&self.indeterminate);
        ctx.changed(&self.color);
        ctx.changed(&self.track_color);
        ctx.changed(&self.stroke_width);
        ctx.changed(&self.stroke_cap);
        ctx.changed(&self.gap_size);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let color = self
            .color
            .unwrap_or_else(|| ProgressIndicatorDefaults::indicator_color(&theme));
        let track_color = self
            .track_color
            .unwrap_or_else(|| ProgressIndicatorDefaults::track_color(&theme));
        let cap = self.stroke_cap;
        let gap = self.gap_size;
        let stroke_width = self.stroke_width;

        let m = if self.indeterminate {
            // Three infinite animations: global rotation (linear 1080°/6s) + extra rotation (90° steps)
            // + progress breathing (0.1↔0.87)
            let mut inf = ctx.remember_infinite_transition();
            let global = inf.animate_float(ctx, 0.0, 1080.0, circular_global_rotation_spec());
            let additional =
                inf.animate_float(ctx, 0.0, 360.0, circular_additional_rotation_spec());
            let progress_anim = inf.animate_float(ctx, 0.1, 0.87, circular_progress_spec());
            Modifier::new()
                .size(CIRCULAR_INDICATOR_DIAMETER, CIRCULAR_INDICATOR_DIAMETER)
                .draw_node(CircularIndeterminateNode {
                    color,
                    cap,
                    stroke_width,
                    global: global.clone(),
                    additional: additional.clone(),
                    progress_anim: progress_anim.clone(),
                })
        } else {
            let progress = self.progress;
            Modifier::new()
                .size(CIRCULAR_INDICATOR_DIAMETER, CIRCULAR_INDICATOR_DIAMETER)
                .draw_node(CircularDeterminateNode {
                    color,
                    track_color,
                    cap,
                    gap,
                    stroke_width,
                    progress,
                })
        };

        // Same rule as the linear indicator: the value is the point of the widget.
        let m = m.semantics(match self.indeterminate {
            true => crate::semantics::SemanticsConfig::new()
                .role(crate::semantics::SemanticsRole::ProgressBar),
            false => crate::semantics::SemanticsConfig::new()
                .role(crate::semantics::SemanticsRole::ProgressBar)
                .state(crate::semantics::SemanticsState::new().progress(self.progress, 0.0, 1.0)),
        });

        let m = m.then(self.modifier);
        match ctx.start_restartable_group(key, m, BoxLayout::new()) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {}
        }
        ctx.end_restartable_group();
    }
}

// ═══════════════════════════════════════════════════════
// Circular drawing (aligned with Compose drawCircularIndicator / determinate / indeterminate)
// ═══════════════════════════════════════════════════════

/// Draws an arc (the stroke centerline falls on the diameter; modeled after Compose `drawCircularIndicator`)
fn draw_circular_indicator(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    start_angle: f32,
    sweep: f32,
    color: Color,
    stroke_width: f32,
    cap: ProgressIndicatorStrokeCap,
) {
    let d = rect.width();
    if d <= 0.0 || stroke_width <= 0.0 {
        return;
    }
    // the arc's bounding box is inset by strokeWidth/2 — the stroke centerline lands exactly on the diameter circle
    let diameter_offset = stroke_width / 2.0;
    let arc_dimen = d - 2.0 * diameter_offset;
    let oval = skia_safe::Rect::from_xywh(
        rect.left + diameter_offset,
        rect.top + diameter_offset,
        arc_dimen,
        arc_dimen,
    );
    let mut paint = skia_safe::Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(skia_safe::PaintStyle::Stroke);
    paint.set_stroke_width(stroke_width);
    paint.set_stroke_cap(cap.to_skia());
    paint.set_color(skia_color(color));
    canvas.draw_arc(oval, start_angle, sweep, false, &paint);
}

/// Converts the gap's fraction of the circumference into a sweep angle (gap length / circumference × 360°)
fn gap_size_sweep(gap_size: f32, diameter: f32) -> f32 {
    if diameter <= 0.0 {
        return 0.0;
    }
    (gap_size / (std::f32::consts::PI * diameter)) * 360.0
}

/// determinate circular progress (modeled after the Compose determinate branch)
pub(crate) fn draw_circular_determinate(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    color: Color,
    track_color: Color,
    cap: ProgressIndicatorStrokeCap,
    gap_size: f32,
    stroke_width: f32,
    progress: f32,
) {
    let d = rect.width();
    let h = rect.height();
    if d <= 0.0 || stroke_width <= 0.0 {
        return;
    }
    let p = progress.clamp(0.0, 1.0);
    // draw starting from the 12 o'clock direction (Compose startAngle = 270°)
    let start_angle = 270.0;
    let sweep = p * 360.0;
    let adjusted_gap_size = if cap == ProgressIndicatorStrokeCap::Butt || h > d {
        gap_size
    } else {
        gap_size + stroke_width
    };
    let gap_sweep = gap_size_sweep(adjusted_gap_size, d);

    // track: sweeps from the indicator end + gap to the full circle (360 - sweep - 2×min(sweep, gapSweep))
    let min_sweep_gap = sweep.min(gap_sweep);
    draw_circular_indicator(
        canvas,
        rect,
        start_angle + sweep + min_sweep_gap,
        360.0 - sweep - min_sweep_gap * 2.0,
        track_color,
        stroke_width,
        cap,
    );
    // indicator: clockwise sweep starting at 12 o'clock
    draw_circular_indicator(canvas, rect, start_angle, sweep, color, stroke_width, cap);
}

/// indeterminate circular progress (modeled after the Compose indeterminate branch — global rotation + progress breathing)
pub(crate) fn draw_circular_indeterminate(
    canvas: &skia_safe::Canvas,
    rect: skia_safe::Rect,
    color: Color,
    cap: ProgressIndicatorStrokeCap,
    _gap_size: f32,
    stroke_width: f32,
    global_rotation: f32,
    additional_rotation: f32,
    progress: f32,
) {
    let d = rect.width();
    if d <= 0.0 || stroke_width <= 0.0 {
        return;
    }
    let sweep = progress.clamp(0.0, 1.0) * 360.0;

    let cx = rect.left + d / 2.0;
    let cy = rect.top + d / 2.0;
    canvas.save();
    // rotation: global (linear 1080°) + extra (90° steps)
    canvas.rotate(
        global_rotation + additional_rotation,
        Some(skia_safe::Point::new(cx, cy)),
    );
    // no track (indeterminate track = Transparent); only the progress arc
    draw_circular_indicator(canvas, rect, 0.0, sweep, color, stroke_width, cap);
    canvas.restore();
}

/// Circular determinate draw node (static progress, part of the key).
#[derive(Debug)]
pub(crate) struct CircularDeterminateNode {
    pub(crate) color: Color,
    pub(crate) track_color: Color,
    pub(crate) cap: ProgressIndicatorStrokeCap,
    pub(crate) gap: f32,
    pub(crate) stroke_width: f32,
    pub(crate) progress: f32,
}

impl crate::modifier::DrawNode for CircularDeterminateNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        draw_circular_determinate(
            canvas,
            rect,
            self.color,
            self.track_color,
            self.cap,
            self.gap,
            self.stroke_width,
            self.progress,
        );
    }
    fn node_key(&self) -> String {
        format!(
            "circular-determinate:{:?}:{:?}:{}:{}:{}:{}",
            self.color,
            self.track_color,
            self.cap as u8,
            self.gap.to_bits(),
            self.stroke_width.to_bits(),
            self.progress.to_bits(),
        )
    }
}

/// Circular indeterminate draw node (the 3 infinite animation values are peeked, not part of the key;
/// `_gap_size` was already unused in the original function (no track), so it is not stored).
#[derive(Debug)]
pub(crate) struct CircularIndeterminateNode {
    pub(crate) color: Color,
    pub(crate) cap: ProgressIndicatorStrokeCap,
    pub(crate) stroke_width: f32,
    pub(crate) global: crate::runtime::state::Visual<f32>,
    pub(crate) additional: crate::runtime::state::Visual<f32>,
    pub(crate) progress_anim: crate::runtime::state::Visual<f32>,
}

impl crate::modifier::DrawNode for CircularIndeterminateNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        draw_circular_indeterminate(
            canvas,
            rect,
            self.color,
            self.cap,
            0.0,
            self.stroke_width,
            self.global.peek(),
            self.additional.peek(),
            self.progress_anim.peek(),
        );
    }
    fn node_key(&self) -> String {
        format!(
            "circular-indeterminate:{:?}:{}:{}",
            self.color,
            self.cap as u8,
            self.stroke_width.to_bits(),
        )
    }
}

#[cfg(test)]
mod tests;
