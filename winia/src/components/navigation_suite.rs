//! NavigationSuiteScaffold—the adaptive navigation suite (aligned with androidx
//! material3-adaptive-navigation-suite's NavigationSuiteScaffold /
//! NavigationSuiteType).
//!
//! A single items definition that switches the navigation form automatically by window size class:
//!
//! - `ShortNavigationBarCompact`: narrow window (width Compact)—bottom bar + Top icon slot +
//!   EqualWeight even distribution
//! - `ShortNavigationBarMedium`: short window (height Compact)—bottom bar + Start icon slot +
//!   Centered grouping
//! - `WideNavigationRailCollapsed`: medium width (width Medium)—collapsed wide rail
//! - `WideNavigationRailExpanded`: wide window (width Expanded)—expanded wide rail
//! - `None`: renders no navigation
//!
//! Default inference ([`navigation_suite_type`]): narrow window→Compact bottom bar; otherwise short window→Medium
//! bottom bar; otherwise→**collapsed** wide rail (upstream never defaults to expanded—expansion is the rail's own state, or an explicit
//! `.layout_type(WideNavigationRailExpanded)`). Window resize triggers recomposition at the app layer; the form switches in real time.
//!
//! `primaryActionContent` (the FAB slot) is implemented: `.primary_action(..)` floats it 16dp above
//! the bar, 16dp in from the trailing edge by default, and `.primary_action_alignment(..)` moves it.
//! Upstream only PLACES it for a bar shape (its rail branch measures the slot without placing it).
//! winia's scaffold does the same, and for a vertical shape it passes the action in as the RAIL'S
//! HEADER (`NavigationSuiteScaffold.kt:183-187`), so a FAB still shows on a rail layout.
//! [`NavigationSuiteScaffoldLayout`], the standalone placement component, parks that slot off-view
//! instead of dropping it — a different component, and the one place the parking applies.
//!
//! Deliberate deviation, `NavigationSuiteScaffoldLayout`'s content constraint: upstream measures the
//! content with a TIGHT `min = max` (`NavigationSuiteScaffold.kt:428-437`), so it fills whatever the
//! navigation leaves. winia uses a max-only constraint, so a content that hugs its own size keeps that
//! size instead of being stretched to the freed space.
//!
//! This is NOT a workaround for the show/hide animation, though an earlier revision of this note said
//! it was. `NavigationSuiteScaffold` does not use `NavigationSuiteScaffoldLayout` at all — it
//! hand-builds its `Row`/`Column`/`Stack` and gives the content `layout_weight(1.0)` +
//! `fill_max_size`, so its content already takes `height - navigation * progress` every frame and does
//! so green. Tightening the standalone layout's constraint is therefore untested rather than known to
//! be harmful; whoever wants to match upstream here should try it and run
//! `the_scaffold_layout_places_the_three_slots` plus a new hugging-content case, not cite the
//! visibility test.
//!
//! Each positional item's icon and label use separate movable handles. Their remembered values and
//! node identities survive bar/rail switches, and their own State reads still invalidate the current
//! host. The latest callback payloads are staged through a Backchannel; a scaffold build re-enters the
//! shape hosts so changed captures reach the retained content rather than remaining behind Skip.
//!
//! Verified by production-key tests and a deterministic UI round trip: all twelve tagged payload
//! nodes retain their identities, independent counters keep updating before/after moves, and labels
//! display new caller-captured values. Initializer counts or requested-shape text alone are not evidence.
//!
//! Deliberate differences: handles are positional (there is no keyed-destination API), the optional
//! collapse/swap/expand morph is winia-specific, and only icon/label payload state moves, not the
//! shape-specific item wrapper. Compose uses one retained content lambda and a plain `when`
//! (`NavigationSuiteScaffold.kt:577-578`). A fully absent placement is disposed, not cached.

mod layout;
mod scaffold;
mod types;

pub use layout::{NavigationSuite, NavigationSuiteScaffoldLayout};
pub use scaffold::NavigationSuiteScaffold;
pub use types::{
    NavigationSuiteColors, NavigationSuiteDefaults, NavigationSuiteItem, NavigationSuiteItemColors,
    NavigationSuiteItems, NavigationSuiteScaffoldState, NavigationSuiteScaffoldValue,
    NavigationSuiteType, navigation_suite_type, remember_navigation_suite_scaffold_state,
};

#[cfg(test)]
mod tests;
