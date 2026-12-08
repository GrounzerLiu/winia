// ── Token constants ──

/// Container height (`PrimaryNavigationTabTokens.ContainerHeight` = 48dp)
pub const TAB_ROW_HEIGHT: f32 = 48.0;
/// Indicator height (`PrimaryNavigationTabTokens.ActiveIndicatorHeight` = 3dp)
pub const ACTIVE_INDICATOR_HEIGHT: f32 = 3.0;
/// Horizontal text padding (`HorizontalTextPadding` = 16dp)
pub const HORIZONTAL_TEXT_PADDING: f32 = 16.0;
/// Minimum indicator width (24dp touch target)
pub const MIN_INDICATOR_WIDTH: f32 = 24.0;
/// Large tab height (72dp with text+icon)
pub const LARGE_TAB_HEIGHT: f32 = 72.0;
/// Small tab height (text-only or icon-only = 48dp)
pub const SMALL_TAB_HEIGHT: f32 = 48.0;
/// Icon-to-text spacing (approximates `IconDistanceFromBaseline` = 20dp)
pub const ICON_TEXT_SPACING: f32 = 20.0;
/// LeadingIconTab icon-to-text spacing (`TextDistanceFromLeadingIcon` = 8dp)
pub const LEADING_ICON_TEXT_SPACING: f32 = 8.0;
/// Minimum tab width of a scrollable TabRow (`ScrollableTabRowMinTabWidth` = 90dp)
pub const SCROLLABLE_TAB_ROW_MIN_TAB_WIDTH: f32 = 90.0;
/// Start-edge padding of a scrollable TabRow (`ScrollableTabRowEdgeStartPadding` = 52dp)
pub const SCROLLABLE_TAB_ROW_EDGE_START_PADDING: f32 = 52.0;

// ── Animation specs ──

/// The indicator's slide, which M3 runs on the `DefaultSpatial` token
/// (`material3/TabRow.kt:406`: `MotionSchemeKeyTokens.DefaultSpatial.value<Dp>()`) — damping 0.9,
/// stiffness 700 (`tokens/StandardMotionTokens.kt:20-21`). winia used damping 0.6, which bounced more
/// than M3's motion does.
pub(crate) fn indicator_spring() -> crate::animation::AnimationSpec {
    crate::animation::AnimationSpec::Spring(crate::animation::SpringSpec::spatial_default())
}

// ── TabPosition ──

/// Position of a single tab, used by the indicator to compute offset/width.
///
/// Mirrors the left/width/contentWidth/right of Compose `TabPosition`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabPosition {
    /// X coordinate of the left edge (absolute; measured from the left in LTR and from the right in RTL, but stored as the physical x)
    pub left: f32,
    /// Width (equal share)
    pub width: f32,
    /// Content width — used for the Primary indicator (followContentSize=true); min 24dp
    pub content_width: f32,
    /// X coordinate of the right edge (left + width)
    pub right: f32,
}

impl TabPosition {
    pub fn new(left: f32, width: f32, content_width: f32) -> Self {
        Self {
            left,
            width,
            content_width,
            right: left + width,
        }
    }
}
