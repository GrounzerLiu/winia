//! Material 3 NavigationRail / NavigationRailItem (side navigation bar).
//!
//! Aligned with androidx-main NavigationRail.kt (Collapsed baseline, 785 lines):
//!
//! - Rail minimum width 80dp (NarrowContainerWidth), fills the height, surface background
//!   (CollapsedTokens.ContainerColor = Surface — note this differs from the navigation bar's
//!   surfaceContainer), vertical padding 4dp, spacedBy(4dp) between items,
//!   an 8dp Spacer after the header
//! - Item height base 56dp (= ActiveIndicatorWidth, not the navigation bar's 80)
//! - Indicator pill 56×32 derived from the icon; vertical padding branches on label presence:
//!   with label (32−24)/2 = 4, without label (56−24)/2 = 16 → label-less is a 56×56 circle
//! - Color tokens identical to the navigation bar (OnSecondaryContainer/Secondary/
//!   SecondaryContainer/OnSurfaceVariant/@38% DisabledAlpha）
//! - Dual-progress animation (alphaProgress stiffness200 / sizeProgress stiffness400)
//!   and the two-stage layout dependencies same as the navigation bar
//! - Ripple on a separate constant full-size node (topmost in z order) — hovering unselected also has the full pill
//!   state layer hit area; the selected-state expansion animation is unaffected
//!
//! ## Quick diff vs the navigation bar
//!
//! | Item | NavigationBar | NavigationRail |
//! |---|---|---|
//! | Direction | bottom horizontal bar | side vertical column |
//! | Item height base | 80dp | 56dp |
//! | Label-less pill | — (always has a label slot) | 56×56 circle |
//! | Container color | surfaceContainer | surface |
//! | Header slot | none | present (FAB/logo) |
//!
//! ## Platform differences (intentional)
//!
//! - windowInsets: zero by default on desktop. The API is reserved ([WindowInsets] +
//!   [NavigationRail::window_insets]); future Android support or custom window decorations
//!   (title bar simulating the status bar) will fill in the real sizes at the platform layer
//! - PredictiveBack scale effect: depends on the Android back-gesture progress input; desktop has no such source
//! - The Expanded wide rail is implemented (see the second half of this file); component docs: docs/navigation-rail.md

use crate::composable;
use crate::graphics::{Color, GraphicsLayerParams, Shape};
use crate::input::interaction::MutableInteractionSource;
use crate::layout::components::Column;
use crate::layout::constraints::Constraints;
use crate::layout::node::{LayoutNode, MeasurePolicy, Placement, measure_node};
use crate::layout::{Alignment, Arrangement, BoxLayout};
use crate::modifier::Modifier;
use crate::overlay::{OverlayAnimSpec, OverlayDesc, PopupPosition, next_overlay_id};
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::runtime::state::State;
use crate::theme::WiniaTheme;
use crate::unit::{Offset, Size};
use std::sync::Arc;

mod item;
mod modal;
mod rail;
mod tokens;
mod wide;

pub(crate) use item::*;
pub(crate) use tokens::*;
pub(crate) use wide::*;

pub use item::NavigationRailItem;
pub use modal::{ModalWideNavigationRail, modal_rail_expanded_shape};
pub use rail::NavigationRail;
pub use tokens::{
    NAVIGATION_RAIL_ICON_SIZE, NAVIGATION_RAIL_INDICATOR_HEIGHT, NAVIGATION_RAIL_INDICATOR_WIDTH,
    NAVIGATION_RAIL_ITEM_HEIGHT, NAVIGATION_RAIL_WIDTH, NavigationRailItemColors, WindowInsets,
    rail_item_colors,
};
pub use wide::{
    WIDE_RAIL_COLLAPSED_WIDTH, WIDE_RAIL_EXPANDED_MAX_WIDTH, WIDE_RAIL_EXPANDED_MIN_WIDTH,
    WIDE_RAIL_TOP_PADDING, WideNavigationRail, WideNavigationRailItem, WideNavigationRailState,
};

#[cfg(test)]
mod tests;
