//! Material 3 TabRow / Tab components — modeled on androidx-main TabRow.kt + Tab.kt
//!
//! Current implementation: Fixed TabRow (Primary/Secondary, evenly divided) + ScrollableTabRow (natural-width scrolling,
//! selected tab centered) + Tab component (text/icon slots).
//! Indicator animation: the two State<f32> values (offset/width) are created during build; during TabRowLayoutPolicy.measure
//! the target is computed and push_animatable is called; State::get() registers layout_deps (two-stage dependency — animation frames only re-measure, no recomposition).
//! First layout skips animation: an initialized flag (AtomicBool) skips the first push_animatable call.
//!
//! ScrollableTabRow's center-selected scrolling depends on fling_limit (= content width - viewport width) — but that value is
//! written back by measure_node only **after** policy.measure (node.rs:1535-1551); the first frame always reads 0 →
//! the target stays 0 and no scrolling happens. So the first frame uses a layout_seen flag (set(true) notify → re-measure next frame) to defer consuming
//! last_selected, and triggers the centering scroll in the second frame once fling_limit is ready.
//!
//! Known deviations (compared with Compose):
//! - No TabBaselineLayout precise baseline math (text+icon stacked vertically centered, no firstBaseline/lastBaseline correction)
//! - LeadingIconTab is the `.leading_icon()` mode of the Tab builder (icon left + 8dp + text right,
//!   SmallTabHeight) — not a standalone composable; no separate icon-only API
//! - Tab color transitions use static colors (no animateColor interpolation; graphics_layer cross-fade may be added later)
//! - RTL: both Fixed TabRow and ScrollableTabRow support RTL — tab layout mirrors (physical left alignment),
//!   ScrollableTabRow's scroll container is flagged scroll_reverse (render translation mirrors: offset 0 = end of
//!   content), and the centering scroll target mirrors around available (offset_rtl = available - offset_ltr)
//! - contentWidth = max(intrinsic tab width - 32dp, 24dp) (`maxIntrinsicWidth` goes through the framework's intrinsic size
//!   protocol: the fixed variant first queries max intrinsic height for the slot width, then queries max intrinsic width for that height, TabRow.kt:450-459;
//!   the scrollable variant queries both with `Constraints.Infinity`, TabRow.kt:582-603)
//! - Animation spec = spring(damping_ratio=0.6, stiffness=700) (aligned with M3 Expressive DefaultSpatial)
//! - Indicator height is fixed at 3dp (ActiveIndicatorHeight)
//! - No TabIndicatorScope custom indicator API (currently fixed internally)

use crate::composable;
use crate::graphics::{Color, Shape};
use crate::layout::LayoutDirection;
use crate::layout::constraints::Constraints;
use crate::layout::node::{
    IntrinsicCtx, IntrinsicQuery, LayoutNode, MeasurePolicy, Placement, intrinsic_size_of,
    measure_node,
};
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::runtime::state::State;
use crate::text::TextAlign;
use crate::theme::WiniaTheme;
use crate::unit::{Offset, Size};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

mod defaults;
mod layout;
mod row;
mod scrollable;
mod shared;
mod tab;

pub(crate) use layout::*;
pub(crate) use row::*;
pub(crate) use shared::*;

pub use defaults::TabRowDefaults;
pub use row::{TabIndicatorScope, TabRow};
pub use scrollable::{ScrollableTabRow, ScrollableTabRowDefaults};
pub use shared::{
    ACTIVE_INDICATOR_HEIGHT, HORIZONTAL_TEXT_PADDING, ICON_TEXT_SPACING, LARGE_TAB_HEIGHT,
    LEADING_ICON_TEXT_SPACING, MIN_INDICATOR_WIDTH, SCROLLABLE_TAB_ROW_EDGE_START_PADDING,
    SCROLLABLE_TAB_ROW_MIN_TAB_WIDTH, SMALL_TAB_HEIGHT, TAB_ROW_HEIGHT, TabPosition,
};
pub use tab::Tab;
