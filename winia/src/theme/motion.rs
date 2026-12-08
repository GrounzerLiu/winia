use super::*;

// ═══════════════════════════════════════════════════════════
// CompositionLocal
// ═══════════════════════════════════════════════════════════

pub(crate) static LOCAL_COLORS: LazyLock<CompositionLocal<ThemeColors>> =
    LazyLock::new(|| CompositionLocal::new(ThemeColors::default_light));

pub(crate) static LOCAL_TYPOGRAPHY: LazyLock<CompositionLocal<Typography>> =
    LazyLock::new(|| CompositionLocal::new(Typography::default));

/// Content color (mirrors Compose's `LocalContentColor`) — content components such as
/// `Icon` take the current subtree's content color; inside a `with_theme*` subtree it defaults
/// to on_surface, and container components (such as `IconButton`) may override it. Falls back to pure black when not wrapped in a theme (matching Compose's default).
pub(crate) static LOCAL_CONTENT_COLOR: LazyLock<CompositionLocal<Color>> =
    LazyLock::new(|| CompositionLocal::new(|| Color::BLACK));

/// Master switch for tonal overlays (mirrors Compose's `LocalTonalElevationEnabled`, `ColorScheme.kt:1556`) —
/// on by default; `Surface` uses this to decide whether `tonal_elevation` actually tints.
pub(crate) static LOCAL_TONAL_ELEVATION_ENABLED: LazyLock<CompositionLocal<bool>> =
    LazyLock::new(|| CompositionLocal::new(|| true));

/// Absolute tonal elevation (mirrors Compose's `LocalAbsoluteTonalElevation`, `material3/Surface.kt:487`) — each
/// `Surface` adds its own `tonal_elevation` to the value provided by its parent before passing it down, and the tint uses this **sum**. Compose's four
/// overloads all do `LocalAbsoluteTonalElevation.current + tonalElevation` (`Surface.kt:106`, `:211`, `:317`,
/// `:424`); the reason is at `Surface.kt:146-150`: a Surface never appears to have a lower elevation overlay than
/// its ancestors. Defaults to 0.
///
/// ⚠ The difference from Compose is not the arithmetic but the **invalidation semantics**: Compose's `LocalAbsoluteTonalElevation` is
/// a `compositionLocalOf` (dynamic; readers are invalidated and recomputed); winia's `CompositionLocal` is a thread-local slot stack,
/// and `provides` does not notify readers (`core/composition_local.rs:150-163`), just like the existing `LOCAL_CONTENT_COLOR`.
/// So an inner `Surface` that is skipped (`GroupStatus::Skip`) keeps the absolute elevation from its last composition, while Compose
/// recomputes it. This only matters when an ancestor's elevation is raised.
pub(crate) static LOCAL_ABSOLUTE_TONAL_ELEVATION: LazyLock<CompositionLocal<f32>> =
    LazyLock::new(|| CompositionLocal::new(|| 0.0));

/// The motion scheme in force (Compose's `LocalMotionScheme`, `material3/MotionScheme.kt`) — the six springs
/// a component asks its theme for instead of naming its own. A component never reads this directly: it asks
/// `SpringSpec::spatial_fast()` and friends, which resolve through here.
pub(crate) static LOCAL_MOTION_SCHEME: LazyLock<CompositionLocal<MotionScheme>> =
    LazyLock::new(|| CompositionLocal::new(MotionScheme::standard));

/// Compose's `MotionScheme` (`material3/MotionScheme.kt:96-162`, tokens in
/// `material3/tokens/StandardMotionTokens.kt:20-31` and `ExpressiveMotionTokens.kt:22-33`).
///
/// The point of the object is that a component asks for a ROLE — default/fast/slow, spatial/effects — rather
/// than for a spring, so an application switches `standard()` to `expressive()` in one place and every
/// animated component follows. winia had the same numbers as constants `SpringSpec::spatial_*`/
/// `effects_*` read directly; those now resolve through the scheme in force.
///
/// The two schemes differ only in their spatial tokens: expressive motion is softer and bouncier (damping
/// 0.8/0.6 against 0.9, stiffness 380/800/200 against 700/1400/300). The EFFECT springs are identical in
/// both — which is why a colour animation does not change when the scheme does.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionScheme {
    /// `MotionSchemeKeyTokens.DefaultSpatial` — position and size changes.
    pub default_spatial: crate::animation::SpringSpec,
    /// `FastSpatial` — a small, immediate move (a thumb, a slot).
    pub fast_spatial: crate::animation::SpringSpec,
    /// `SlowSpatial` — a large surface appearing or leaving.
    pub slow_spatial: crate::animation::SpringSpec,
    /// `DefaultEffects` — a colour, an alpha.
    pub default_effects: crate::animation::SpringSpec,
    /// `FastEffects`.
    pub fast_effects: crate::animation::SpringSpec,
    /// `SlowEffects`.
    pub slow_effects: crate::animation::SpringSpec,
}

impl MotionScheme {
    /// `StandardMotionTokens` (`tokens/StandardMotionTokens.kt:20-31`) — M3's default motion.
    pub fn standard() -> Self {
        use crate::animation::SpringSpec;
        let spatial = |damping_ratio: f32, stiffness: f32| SpringSpec {
            damping_ratio,
            stiffness,
            mass: 1.0,
            threshold: 0.01,
        };
        Self {
            default_spatial: spatial(0.9, 700.0),
            fast_spatial: spatial(0.9, 1400.0),
            slow_spatial: spatial(0.9, 300.0),
            default_effects: spatial(1.0, 1600.0),
            fast_effects: spatial(1.0, 3800.0),
            slow_effects: spatial(1.0, 800.0),
        }
    }

    /// `ExpressiveMotionTokens` (`tokens/ExpressiveMotionTokens.kt:22-33`).
    pub fn expressive() -> Self {
        use crate::animation::SpringSpec;
        let spatial = |damping_ratio: f32, stiffness: f32| SpringSpec {
            damping_ratio,
            stiffness,
            mass: 1.0,
            threshold: 0.01,
        };
        Self {
            default_spatial: spatial(0.8, 380.0),
            fast_spatial: spatial(0.6, 800.0),
            slow_spatial: spatial(0.8, 200.0),
            default_effects: spatial(1.0, 1600.0),
            fast_effects: spatial(1.0, 3800.0),
            slow_effects: spatial(1.0, 800.0),
        }
    }
}

impl Default for MotionScheme {
    fn default() -> Self {
        Self::standard()
    }
}
