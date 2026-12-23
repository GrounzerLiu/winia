//! Layout system — declarative layout driven by `MeasurePolicy`
//!
//! Three phases: Constraints → Measure → Place
//!
//! Layout primitives:
//! - Column: vertical arrangement
//! - Row: horizontal arrangement
//! - Box: stacked arrangement
//! - FlowRow / FlowColumn: flow wrapping onto new rows/columns (modeled after Compose foundation)

pub mod axis;
pub mod constraints;
pub mod direction;
pub(crate) mod selection_handles;
pub mod sizing;
pub use sizing::{Dimension, IntrinsicSize, SizeValue};
pub mod box_with_constraints;
pub mod components;
pub(crate) mod container;
pub mod flexbox;
pub mod grid;
/// The lazy lists — `LazyColumn` AND `LazyRow`, which share one axis-generic core.
pub mod lazy;
pub mod spacer;
pub mod staggered;
/// The module used to be named `lazy_column`, before `LazyRow` moved in beside it. Kept as an alias
/// so the old `winia::layout::lazy_column::…` paths keep resolving.
pub use lazy as lazy_column;
pub mod adaptive;
pub mod custom;
pub mod node;
pub mod relocation;
pub mod subcompose;

pub(crate) mod box_layout;
pub(crate) mod column;
pub(crate) mod flex;
pub mod flow;
pub(crate) mod item_animation;
mod row;

pub use axis::{Axis, HorizontalAxis, VerticalAxis};
pub use constraints::Constraints;
// The layout primitives re-exported at the layer root: `Row`/`Column`/`Stack` are how a caller names
// the layout, not which file they live in.
pub use box_layout::{BoxScope, Stack};
pub use column::{Column, ColumnScope};
pub use flow::{FlowColumn, FlowOverflow, FlowRow};
pub use row::{Row, RowScope};
pub use spacer::Spacer;
// Compose's `Layout`: a container with a caller-supplied measure policy.
pub use adaptive::{HeightSizeClass, WidthSizeClass, set_window_size, window_size};
pub use box_layout::BoxLayout;
pub use box_with_constraints::{BoxWithConstraints, BoxWithConstraintsScope};
pub use column::ColumnLayout;
pub use custom::Layout;
pub use flexbox::{
    FlexAlignContent, FlexAlignItems, FlexAlignSelf, FlexBasis, FlexBox, FlexBoxConfig,
    FlexBoxConfigInput, FlexBoxLayout, FlexDirection, FlexItemConfig, FlexJustifyContent, FlexWrap,
};
pub use flow::{FlowColumnLayout, FlowRowLayout};
pub use grid::{Grid, GridArea, GridFlow, GridLayout, GridTrackSpec};
pub use lazy::{
    GridCells, ItemHeightCache, LazyColumn, LazyHorizontalGrid, LazyHorizontalStaggeredGrid,
    LazyList, LazyListState, LazyRow, LazyStaggeredGrid, LazyVerticalGrid,
    LazyVerticalStaggeredGrid,
};
pub use node::*;
pub use relocation::BringIntoViewRequester;
pub use row::RowLayout;
pub use staggered::{LaneSlot, assign_lanes, assign_lanes_from_prefix, lane_anchors};

// re-export `measure_node` for external use
pub(crate) use node::measure_node;
