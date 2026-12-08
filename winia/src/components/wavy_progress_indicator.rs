//! Wavy Progress Indicator component — modeled after M3 Expressive `LinearWavyProgressIndicator` /
//! `CircularWavyProgressIndicator` (Compose material3 WavyProgressIndicator.kt +
//! internal Linear/CircularWavyProgressModifiers.kt)
//!
//! Key points of the M3 implementation (alignment items):
//! - **Two shapes**: Linear (240×10dp, wave height 10dp) and Circular (48dp circle);
//! - **Colors**: active = Primary, track = SecondaryContainer (same as flat);
//! - **Stroke**: `ActiveThickness/TrackThickness = 4dp`, `StrokeCap = Round`;
//! - **Linear gap/stop**: `TrackActiveSpace = 4dp`, `StopSize = 4dp`;
//! - **Amplitude**: defaults to `progress<=0.1 || progress>=0.95 → 0, otherwise 1`;
//! - **Animation**: waveOffset loops infinitely (Linear duration=(wavelength/waveSpeed)*1000;
//!   Circular multiplies by the vertex count again); amplitude transition: Increasing=Standard, Decreasing=EmphasizedAccelerate;
//!   determinate progress animation defaults to `tween(DurationLong2, LinearEasing)`;
//! - **Linear wave path**: full-width quadratic Bézier wave (half-wavelengths alternate up/down, control point at height-stroke.width,
//!   two extra wavelengths drawn for scrolling), `PathMeasure` truncates segments by progress;
//! - **Circular shapes**: `RoundedPolygon.circle(numVertices)` and
//!   `star(numVerticesPerRadius, innerRadius=0.75, rounding=(0.35,0.4),
//!   innerRounding=(0.5))` are normalized then Morphed; for amplitude∈(0..1) use `Morph.to_path`;
//!   The path repeats two loops + segment taken with a waveOffset shift + rotation compensation around the center.

use crate::animation::interpolator;
use crate::animation::{AnimationSpec, InfiniteRepeatableSpec, TweenSpec};
use crate::components::progress_indicator::{self, ProgressIndicatorStrokeCap};
use crate::composable;
use crate::graphics::{Color, Shape};
use crate::layout::BoxLayout;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::runtime::state::State;
use crate::theme::{ThemeColors, WiniaTheme};
use material_shapes::{CornerRounding, Cubic, Morph, MorphToPath, PolygonToPath, RoundedPolygon};
use std::f32::consts::PI;
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod circular;
mod linear;
mod shared;

#[cfg(test)]
pub(crate) use circular::*;
pub(crate) use linear::*;
pub(crate) use shared::*;

pub use circular::CircularWavyProgressIndicator;
pub use linear::LinearWavyProgressIndicator;
pub use shared::{
    WAVY_ANIMATION_DURATION_MS, WAVY_CIRCULAR_SIZE, WAVY_CIRCULAR_WAVELENGTH, WAVY_GAP_SIZE,
    WAVY_LINEAR_DETERMINATE_WAVELENGTH, WAVY_LINEAR_HEIGHT, WAVY_LINEAR_INDETERMINATE_WAVELENGTH,
    WAVY_LINEAR_STOP_SIZE, WAVY_LINEAR_WIDTH, WAVY_STROKE_WIDTH, WAVY_TRACK_STROKE_WIDTH,
    WavyProgressIndicatorDefaults,
};

#[cfg(test)]
mod tests;
