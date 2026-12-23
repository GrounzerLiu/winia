//! `LazyStaggeredGrid` — the waterfall grid (Compose's `LazyStaggeredGrid`).
//!
//! A staggered grid has no lines: every item takes its own main-axis size and goes into the lane whose
//! cursor is lowest, so the lanes drift apart. `layout::staggered` owns that rule, this owns the
//! container.
//!
//! # How it windows
//!
//! The grid is a lazy container in the lists' sense: it attaches `A::scroll` and `lazy_scroll`, so the
//! engine takes the content extent from the modifier instead of from the composed children's bottoms,
//! and the policy owns the child constraints and the scroll clamp. The window itself comes from a
//! shared height cache: the build prices every item (measured last frame, or an estimate), assigns the
//! lanes from those prices, and composes only the items whose extent intersects
//! `[offset - beyond, offset + viewport + beyond]`. The policy then measures that window for real,
//! writes the sizes back and reports the extent over the WHOLE data set, so the scroll range is right
//! even though only a slice is composed.
//!
//! # v1 scope
//!
//! - `GridCells::Fixed` only (Adaptive needs the cross viewport before the first measure).
//! - No item placement animation and no sticky headers, as Compose's staggered grids.
//! - A data change does not re-anchor by KEY: the scroll position is a plain pixel offset, so an
//!   insertion above the viewport moves the content instead of keeping the reading position (the lazy
//!   lists' anchor correction needs a per-item "first visible key", which a per-LANE waterfall does not
//!   have — Compose resolves it with `LazyStaggeredGridLaneInfo`, and `layout::staggered::lane_anchors`
//!   is the piece that would feed it).

use super::{GridCells, ItemHeightCache, LazyAxis};
use crate::layout::axis::Axis as _;
use crate::layout::container::build_container;
use crate::layout::node::{LayoutNode, MeasurePolicy, Placement};
use crate::layout::staggered::{assign_lanes, assign_lanes_from_prefix};
use crate::layout::{Constraints, LayoutDirection, Stack};
use crate::modifier::{Modifier, ScrollState};
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::Backchannel;
use crate::unit::{Offset, Size};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

/// The main size an unmeasured item is priced at.
const ESTIMATE: f32 = 120.0;
/// What the window assumes the viewport is before the first measure has written one back.
const FIRST_FRAME_VIEWPORT: f32 = 800.0;

/// What the build and the policy share between frames.
#[derive(Debug)]
struct Shared {
    heights: ItemHeightCache,
    /// Incremented only when a recorded height changes value or stale entries are pruned.
    heights_rev: u64,
    /// Cached lane assignment reused across scroll frames when keys, lanes, spacing, and heights match.
    cached_plan: Option<Arc<CachedStaggeredPlan>>,
    /// Per lane: the first item the last measure placed and its MEASURED content top. The next build
    /// lays that lane out from here instead of from the estimate chain, which is what keeps a cold
    /// jump (or a fast fling) from landing the composed block away from the viewport.
    anchors: Vec<Option<(usize, f32)>>,
    #[cfg(test)]
    last_recompute_start: Option<usize>,
}

#[derive(Debug, Clone)]
struct CachedStaggeredPlan {
    lanes: usize,
    count: usize,
    spacing_bits: u32,
    keys_sig: u64,
    heights_rev: u64,
    heights: Vec<f32>,
    slots: Vec<crate::layout::LaneSlot>,
    cursors_after: Vec<f32>,
    deepest: f32,
}

struct StaggeredPolicy<A: LazyAxis> {
    lanes: usize,
    spacing: f32,
    cross_spacing: f32,
    cross_before: f32,
    cross_after: f32,
    /// The data index of each composed child, in composition order.
    window: Vec<usize>,
    /// The KEY of each composed child: the height cache is keyed by key, not by index.
    keys: Vec<u64>,
    /// The lane each composed child goes into.
    lanes_of: Vec<usize>,
    /// Every lane's cursor at the first composed item of that lane.
    start_cursors: Vec<f32>,
    /// The main-axis content padding used by this frame (`content_padding`).
    main_before: f32,
    /// The trailing main-axis padding, and the item count: together with the placements they tell the
    /// measure the REAL content bottom when the window reaches the last item.
    main_after: f32,
    count: usize,
    /// Whether the layout direction mirrors the CROSS axis (lane 0 on the right for RTL).
    rtl: bool,
    /// The cross extent the lanes are laid out in, for that mirror.
    cross_extent: f32,
    /// The content extent over the whole data set.
    extent: f32,
    shared: Arc<Mutex<Shared>>,
    content_height: Backchannel<f32>,
    /// The viewports, written for the next build (and to wake it: they are States).
    viewport_main: crate::runtime::state::State<f32>,
    viewport_cross: crate::runtime::state::State<f32>,
    /// The scroll position: the measure clamps its offset and writes its fling limit.
    state: ScrollState,
    marker: PhantomData<A>,
}

impl<A: LazyAxis> std::fmt::Debug for StaggeredPolicy<A> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaggeredPolicy")
            .field("lanes", &self.lanes)
            .field("window", &self.window.len())
            .finish()
    }
}

impl<A: LazyAxis> MeasurePolicy for StaggeredPolicy<A> {
    fn measure(
        &self,
        nodes: &mut Vec<LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        constraints: Constraints,
    ) -> (Size, Vec<Placement>) {
        let cross_max = A::cross_max(&constraints);
        let main_max = A::main_max(&constraints);
        // An unbounded main axis (a wrap-content parent) falls back to the LAST viewport, as the lazy
        // list does: reporting 0 collapsed the grid and emptied the window.
        // Both axes have to survive a WRAP-CONTENT parent, which hands f32::MAX (that is the framework's
        // unbounded sentinel as well as the scroll one). Main: the last measured viewport, else the same
        // default the build uses. Cross: the last measured cross extent, else a sane lane width — an
        // f32::MAX cross extent used to poison the reported size, the hit test and the clip.
        let viewport = if main_max < f32::MAX {
            main_max
        } else {
            let cached = self.viewport_main.peek();
            if cached > 0.0 {
                cached
            } else {
                FIRST_FRAME_VIEWPORT
            }
        };
        let cross_extent = if cross_max < f32::MAX {
            cross_max
        } else {
            let cached = self.viewport_cross.peek();
            if cached > 0.0 {
                cached
            } else {
                self.lanes.max(1) as f32 * 200.0
            }
            .max(1.0)
        };
        let lanes = self.lanes.max(1);
        let usable = (cross_extent
            - self.cross_before
            - self.cross_after
            - self.cross_spacing * lanes.saturating_sub(1) as f32)
            .max(0.0);
        let cell = usable / lanes as f32;
        let mut cursors = self.start_cursors.clone();
        cursors.resize(lanes, 0.0);
        let mut placements = Vec::with_capacity(children.len());
        let mut measured: Vec<(u64, f32)> = Vec::with_capacity(children.len());
        for (slot, &child) in children.iter().enumerate() {
            let cc = if A::VERTICAL {
                Constraints::new(0.0, cell, 0.0, f32::MAX)
            } else {
                Constraints::new(0.0, f32::MAX, 0.0, cell)
            };
            let (size, _) = crate::layout::measure_node(nodes, policies, child, cc);
            let lane = self.lanes_of.get(slot).copied().unwrap_or(0).min(lanes - 1);
            // The cursors stay in CONTENT coordinates; the padding is added to the placement only, or
            // every item after the first in a lane would be padded again (30 dp padding, item 2 at 104
            // instead of 74 — found by the review).
            let main = cursors[lane];
            let main_size = if A::VERTICAL { size.height } else { size.width };
            cursors[lane] = main + main_size + self.spacing;
            let lane_offset = lane as f32 * (cell + self.cross_spacing);
            // Only a VERTICAL waterfall mirrors its CROSS axis under RTL (lane 0 on the right); a
            // horizontal one mirrors its main axis, which the scroll modifier does. The item keeps its
            // own cross size, so the RTL anchor is the cell's far edge minus that size.
            let cross_size = if A::VERTICAL { size.width } else { size.height };
            let cross = if self.rtl && A::VERTICAL {
                cross_extent - self.cross_after - lane_offset - cross_size
            } else {
                self.cross_before + lane_offset
            };
            let position = if A::VERTICAL {
                Offset::new(cross, self.main_before + main)
            } else {
                Offset::new(self.main_before + main, cross)
            };
            placements.push(Placement { size, position });
            if let Some(&key) = self.keys.get(slot) {
                measured.push((key, main_size));
            }
        }
        // Record each lane's first placed item and its content top: the anchor the next build starts
        // the lane from.
        {
            let mut anchors = vec![None; lanes];
            for (slot, placement) in placements.iter().enumerate() {
                let lane = self.lanes_of.get(slot).copied().unwrap_or(0).min(lanes - 1);
                if anchors[lane].is_none()
                    && let Some(&index) = self.window.get(slot)
                {
                    // CONTENT coordinates: the placement carries the main content padding, and the
                    // anchor is fed back into a build that adds it again.
                    let main = if A::VERTICAL {
                        placement.position.y
                    } else {
                        placement.position.x
                    };
                    anchors[lane] = Some((index, (main - self.main_before).max(0.0)));
                }
            }
            let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            shared.anchors = anchors;
        }
        {
            if self.viewport_main.peek() != viewport {
                self.viewport_main.set(viewport);
            }
            let cross = cross_extent;
            if self.viewport_cross.peek() != cross {
                self.viewport_cross.set(cross);
            }
            let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            for (key, main_size) in measured {
                let prev = shared.heights.height_keyed(key);
                if prev != Some(main_size) {
                    shared.heights.record_keyed(key, main_size);
                    shared.heights_rev = shared.heights_rev.wrapping_add(1);
                }
            }
        }
        // The scroll range covers the whole data set, not the composed window — and the offset is
        // CLAMPED into it, the way the lazy list's policy does: without the clamp a programmatic
        // `offset.set(10000)` stayed 10000 (measured), leaving the grid composing nothing forever.
        // The last item's measured bottom is the true content end; the estimated extent is only an
        // upper bound until then. Reporting the estimate at the end let the user scroll PAST the
        // content (an over-scroll with blank space under the last tile).
        let placed_bottom = placements
            .iter()
            .map(|placement| {
                let main = if A::VERTICAL {
                    placement.position.y
                } else {
                    placement.position.x
                };
                let size = if A::VERTICAL {
                    placement.size.height
                } else {
                    placement.size.width
                };
                main + size
            })
            .fold(0.0f32, f32::max);
        let reaches_end = self
            .window
            .last()
            .map(|last| *last + 1 >= self.count)
            .unwrap_or(false);
        let extent = if reaches_end && self.count > 0 {
            (placed_bottom + self.main_after).max(0.0)
        } else {
            self.extent
        };
        let max_off = (extent - viewport).max(0.0);
        self.content_height.set(extent);
        // The INPUT path (drag, wheel, fling) reads `ScrollState::fling_limit`, not a channel of our
        // own: writing a private Backchannel left the real limit untouched.
        crate::runtime::composer::record_scroll_limit_preimage(&self.state.fling_limit);
        self.state.fling_limit.set(max_off);
        if viewport > 0.0 {
            let current = self.state.offset.peek();
            let clamped = current.clamp(0.0, max_off);
            if clamped != current {
                self.state.offset.set(clamped);
            }
        }
        // The window came from ESTIMATES: when the measured block stops short of the viewport's far
        // edge, ask for one more compose — the lazy list's convergence, and the only thing that fills
        // the strip an estimate left empty on a static screen.
        let offset = self.state.offset.peek();
        if viewport > 0.0 && self.extent > offset + viewport {
            let target = offset + viewport;
            let covered = cursors.iter().copied().all(|cursor| cursor >= target);
            if !covered {
                crate::runtime::composer::request_compose_after_layout();
            }
        }
        let size = if A::VERTICAL {
            Size::new(cross_extent, viewport.max(constraints.min_height))
        } else {
            Size::new(viewport.max(constraints.min_width), cross_extent)
        };
        (size, placements)
    }

    fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], placements: &[Placement]) {
        for (i, &child) in children.iter().enumerate() {
            if let Some(placement) = placements.get(i) {
                crate::layout::node::apply_placement(nodes, child, placement);
            }
        }
    }

    fn min_intrinsic_width(
        &self,
        ctx: &mut crate::layout::node::IntrinsicCtx<'_>,
        children: &[usize],
        height: f32,
    ) -> f32 {
        self.pure_intrinsic(ctx, children, crate::layout::node::IntrinsicQuery::MinWidth, height)
    }

    fn max_intrinsic_width(
        &self,
        ctx: &mut crate::layout::node::IntrinsicCtx<'_>,
        children: &[usize],
        height: f32,
    ) -> f32 {
        self.pure_intrinsic(ctx, children, crate::layout::node::IntrinsicQuery::MaxWidth, height)
    }

    fn min_intrinsic_height(
        &self,
        ctx: &mut crate::layout::node::IntrinsicCtx<'_>,
        children: &[usize],
        width: f32,
    ) -> f32 {
        self.pure_intrinsic(ctx, children, crate::layout::node::IntrinsicQuery::MinHeight, width)
    }

    fn max_intrinsic_height(
        &self,
        ctx: &mut crate::layout::node::IntrinsicCtx<'_>,
        children: &[usize],
        width: f32,
    ) -> f32 {
        self.pure_intrinsic(ctx, children, crate::layout::node::IntrinsicQuery::MaxHeight, width)
    }
}

impl<A: LazyAxis> StaggeredPolicy<A> {
    fn pure_intrinsic(
        &self,
        ctx: &mut crate::layout::node::IntrinsicCtx<'_>,
        children: &[usize],
        query: crate::layout::node::IntrinsicQuery,
        other: f32,
    ) -> f32 {
        let lanes = self.lanes.max(1);
        let query_is_main = query.is_width() != A::VERTICAL;
        let cross_pad = self.cross_before + self.cross_after;
        let main_pad = self.main_before + self.main_after;
        if query_is_main {
            let available = if other < f32::MAX {
                (other - cross_pad).max(0.0)
            } else {
                self.cross_extent.max(0.0)
            };
            let cell = ((available - self.cross_spacing * lanes.saturating_sub(1) as f32)
                / lanes as f32)
                .max(0.0);
            let child_other = if available > 0.0 { cell } else { f32::MAX };
            let mut cursors = vec![0.0f32; lanes];
            let mut lane_counts = vec![0usize; lanes];
            for (slot, &child) in children.iter().enumerate() {
                let lane = self.lanes_of.get(slot).copied().unwrap_or(0).min(lanes - 1);
                cursors[lane] += ctx.child_intrinsic(child, query, child_other);
                lane_counts[lane] += 1;
            }
            let max_lane = cursors
                .into_iter()
                .zip(lane_counts)
                .map(|(h, count)| h + count.saturating_sub(1) as f32 * self.spacing)
                .fold(0.0f32, f32::max);
            max_lane + main_pad
        } else {
            let max_child = children
                .iter()
                .map(|&child| ctx.child_intrinsic(child, query, other))
                .fold(0.0f32, f32::max);
            max_child * lanes as f32
                + self.cross_spacing * lanes.saturating_sub(1) as f32
                + cross_pad
        }
    }
}

/// A staggered (waterfall) grid — Compose's `LazyStaggeredGrid`. The axis is the type parameter.
pub struct LazyStaggeredGrid<A: LazyAxis> {
    cells: GridCells,
    spacing: f32,
    cross_spacing: f32,
    content_padding: (f32, f32),
    content_padding_cross: (f32, f32),
    beyond_bounds: f32,
    state: Option<ScrollState>,
    modifier: Modifier,
    count: usize,
    key: Option<Arc<dyn Fn(usize) -> u64 + Send + Sync>>,
    content: Option<Arc<dyn Fn(&mut ComposeCtx, usize) + Send + Sync>>,
    content_version: Option<u64>,
    marker: PhantomData<A>,
}

/// The vertical staggered grid.
pub type LazyVerticalStaggeredGrid = LazyStaggeredGrid<crate::layout::axis::VerticalAxis>;
/// The horizontal staggered grid. RTL mirrors it through the scroll modifier, as the other lazy
/// containers do.
pub type LazyHorizontalStaggeredGrid = LazyStaggeredGrid<crate::layout::axis::HorizontalAxis>;

impl<A: LazyAxis> Default for LazyStaggeredGrid<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A: LazyAxis> LazyStaggeredGrid<A> {
    pub fn new() -> Self {
        LazyStaggeredGrid {
            cells: GridCells::Fixed(2),
            spacing: 0.0,
            cross_spacing: 0.0,
            content_padding: (0.0, 0.0),
            content_padding_cross: (0.0, 0.0),
            beyond_bounds: 600.0,
            state: None,
            modifier: Modifier::new(),
            count: 0,
            key: None,
            content: None,
            content_version: None,
            marker: PhantomData,
        }
    }

    /// Explicit content revision mixed into the container's skip signature so same-key payload
    /// updates still recompose active items.
    pub fn content_version(mut self, version: u64) -> Self {
        self.content_version = Some(version);
        self
    }

    /// How many lanes the waterfall has (`GridCells::Fixed`).
    pub fn lanes(mut self, cells: GridCells) -> Self {
        self.cells = cells;
        self
    }

    /// The gap between two items of the same lane.
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing.max(0.0);
        self
    }

    /// The gap between lanes.
    pub fn cross_spacing(mut self, spacing: f32) -> Self {
        self.cross_spacing = spacing.max(0.0);
        self
    }

    pub fn content_padding(mut self, before: f32, after: f32) -> Self {
        self.content_padding = (before.max(0.0), after.max(0.0));
        self
    }

    pub fn content_padding_cross(mut self, before: f32, after: f32) -> Self {
        self.content_padding_cross = (before.max(0.0), after.max(0.0));
        self
    }

    /// How far past the viewport items stay composed, in logical pixels.
    pub fn beyond_bounds(mut self, pixels: f32) -> Self {
        self.beyond_bounds = pixels.max(0.0);
        self
    }

    pub fn state(mut self, state: ScrollState) -> Self {
        self.state = Some(state);
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    pub fn items(
        self,
        count: usize,
        content: impl Fn(&mut ComposeCtx, usize) + Send + Sync + 'static,
    ) -> Self {
        self.items_with(count, |index| index as u64, content)
    }

    pub fn items_with(
        mut self,
        count: usize,
        key: impl Fn(usize) -> u64 + Send + Sync + 'static,
        content: impl Fn(&mut ComposeCtx, usize) + Send + Sync + 'static,
    ) -> Self {
        self.count = count;
        self.key = Some(Arc::new(key));
        self.content = Some(Arc::new(content));
        self
    }

    pub fn items_from<T: Send + Sync + 'static>(
        self,
        list: impl Into<Arc<Vec<T>>>,
        key: impl Fn(&T) -> u64 + Send + Sync + 'static,
        content: impl Fn(&mut ComposeCtx, usize, &T) + Send + Sync + 'static,
    ) -> Self {
        let list: Arc<Vec<T>> = list.into();
        let count = list.len();
        let (k, c) = (Arc::new(key), Arc::new(content));
        let (lk, lc) = (list.clone(), list.clone());
        self.items_with(
            count,
            move |index| k(&lk[index]),
            move |ctx, index| c(ctx, index, &lc[index]),
        )
    }

    /// Assigns the lanes from the height cache, composes the window the scroll offset selects, and
    /// hands both to the policy.
    pub fn build(self, ctx: &mut ComposeCtx) {
        let (Some(content), Some(key)) = (self.content, self.key) else {
            return;
        };
        // The container OWNS this state, so it is a plain remember (docs/state-handles.md 7.4); the
        // scroll modifier and the policy of every frame share the same handles.
        let shared = ctx
            .remember(|| {
                Arc::new(Mutex::new(Shared {
                    heights: ItemHeightCache::new(),
                    heights_rev: 0,
                    cached_plan: None,
                    anchors: Vec::new(),
                    #[cfg(test)]
                    last_recompute_start: None,
                }))
            })
            .peek();
        // The jump closure and the policy both need the cache; clone before the policy takes it.
        let shared_for_jump = shared.clone();
        // The viewports are STATES, not Mutex fields: the policy writes them during measure and the
        // build READS them, so the write wakes this group. A Mutex field changes nothing the Skip
        // decision compares, and the recomputed window/lane count/extent were silently discarded
        // (that was the root cause of both ignored tests).
        let viewport_main = ctx.remember(|| 0.0f32);
        let viewport_cross = ctx.remember(|| 0.0f32);
        let cached_cross = viewport_cross.get();
        let lanes = match self.cells {
            GridCells::Fixed(cells) => cells.max(1),
            // The same two-phase rule as the main viewport: the cross extent is known after the first
            // measure, so the first frame composes one lane and the next corrects it.
            GridCells::Adaptive(min_size) => {
                let min_size = min_size.max(1.0);
                let fit =
                    ((cached_cross + self.cross_spacing) / (min_size + self.cross_spacing)).floor();
                (fit as usize).max(1)
            }
        };
        let content_height = ctx.remember_backchannel(|| 0.0f32);
        // A state the caller did not supply has to be REMEMBERED, or every re-entry builds a fresh one
        // at offset 0 and the grid snaps to the top on any recomposition (docs/state-handles.md 7.4).
        let state = self
            .state
            .clone()
            .unwrap_or_else(|| ctx.remember(ScrollState::new).get());

        // Price every item, then assign the lanes from the prices. An unmeasured item is priced at the
        // AVERAGE of the measured ones rather than a fixed constant: the extent (and so the scroll
        // range) then converges on the first frame's measurements instead of over-shooting per item
        // (measured: 200 forty-dp items reported a 11552 dp extent against a real 4792 with a flat 120).
        let mut keys_sig = 0xcbf29ce484222325u64;
        for index in 0..self.count {
            keys_sig ^= key(index);
            keys_sig = keys_sig.wrapping_mul(0x100000001b3);
        }
        let spacing_bits = self.spacing.to_bits();
        let plan: Arc<CachedStaggeredPlan> = {
            let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = shared.cached_plan.as_ref()
                && cached.lanes == lanes
                && cached.count == self.count
                && cached.spacing_bits == spacing_bits
                && cached.keys_sig == keys_sig
                && cached.heights_rev == shared.heights_rev
            {
                let cloned = cached.clone();
                #[cfg(test)]
                {
                    shared.last_recompute_start = None;
                }
                cloned
            } else {
                let prev_plan = shared.cached_plan.take();
                let mut measured_sum = 0.0f32;
                let mut measured_count = 0usize;
                let mut priced: Vec<Option<f32>> = Vec::with_capacity(self.count);
                let mut live_keys = std::collections::HashSet::with_capacity(self.count);
                for index in 0..self.count {
                    let item_key = key(index);
                    live_keys.insert(item_key);
                    let height = shared
                        .heights
                        .height_keyed(item_key)
                        .filter(|height| *height > 0.0);
                    if let Some(height) = height {
                        measured_sum += height;
                        measured_count += 1;
                    }
                    priced.push(height);
                }
                if !shared.heights.keyed.is_empty() {
                    let before = shared.heights.keyed.len();
                    shared.heights.keyed.retain(|k, _| live_keys.contains(k));
                    if shared.heights.keyed.len() != before {
                        shared.heights_rev = shared.heights_rev.wrapping_add(1);
                    }
                }
                let estimate = if measured_count > 0 {
                    measured_sum / measured_count as f32
                } else {
                    ESTIMATE
                };
                let heights: Vec<f32> = priced
                    .into_iter()
                    .map(|height| height.unwrap_or(estimate))
                    .collect();
                let built = if let Some(mut existing_arc) = prev_plan
                    && existing_arc.lanes == lanes
                    && existing_arc.count == self.count
                    && existing_arc.spacing_bits == spacing_bits
                    && existing_arc.keys_sig == keys_sig
                {
                    let first_changed = heights
                        .iter()
                        .zip(existing_arc.heights.iter())
                        .position(|(a, b)| a.to_bits() != b.to_bits())
                        .unwrap_or(self.count);
                    #[cfg(test)]
                    {
                        shared.last_recompute_start = Some(first_changed);
                    }
                    let existing = Arc::make_mut(&mut existing_arc);
                    existing.heights_rev = shared.heights_rev;
                    if first_changed < self.count {
                        existing.deepest = assign_lanes_from_prefix(
                            lanes,
                            &heights,
                            self.spacing,
                            first_changed,
                            &mut existing.slots,
                            &mut existing.cursors_after,
                        );
                        existing.heights = heights;
                    }
                    existing_arc
                } else {
                    #[cfg(test)]
                    {
                        shared.last_recompute_start = Some(0);
                    }
                    let mut slots = Vec::new();
                    let mut cursors_after = Vec::new();
                    let deepest = assign_lanes_from_prefix(
                        lanes,
                        &heights,
                        self.spacing,
                        0,
                        &mut slots,
                        &mut cursors_after,
                    );
                    Arc::new(CachedStaggeredPlan {
                        lanes,
                        count: self.count,
                        spacing_bits,
                        keys_sig,
                        heights_rev: shared.heights_rev,
                        heights,
                        slots,
                        cursors_after,
                        deepest,
                    })
                };
                shared.cached_plan = Some(built.clone());
                built
            }
        };
        let heights = &plan.heights;
        let slots = &plan.slots;
        let deepest = plan.deepest;
        let extent = self.content_padding.0 + deepest + self.content_padding.1;
        // The tops the window is selected by. The GEOMETRY comes from assign_lanes — deterministic and
        // identical between frames — and a SINGLE scalar shift from one measured anchor moves the whole
        // waterfall. Seeding each lane from its OWN anchor (what this did before) let the lanes drift
        // apart while scrolling: a left/right pair's y difference changed from frame to frame.
        let anchors = {
            let shared = shared.lock().unwrap_or_else(|e| e.into_inner());
            shared.anchors.clone()
        };
        let mut shift = 0.0f32;
        if let Some((lane, (index, top))) = anchors
            .iter()
            .enumerate()
            .filter_map(|(lane, anchor)| anchor.map(|anchor| (lane, anchor)))
            .min_by_key(|(_, anchor)| anchor.0)
            && let Some(slot) = slots.get(index)
        {
            // Compensate only while the anchor still sits in the SAME lane. A data change (an insert
            // at the head) or a height-pattern change can re-assign it, and the lane difference was
            // being folded into the shift: the whole waterfall moved DOWN by that much and left a
            // blank strip above the first tile (reported from a screenshot: ~240 dp of nothing
            // between the controls and the grid).
            if slot.lane == lane {
                shift = top - slot.main_start;
            }
        }
        let tops: Vec<f32> = slots
            .iter()
            .map(|slot| (slot.main_start + shift).max(0.0))
            .collect();
        let viewport = viewport_main.get();
        let offset = state.offset.get();
        let content_offset = (offset - self.content_padding.0).max(0.0);
        // Before the first measure there is no viewport to window against: compose a generous default
        // instead of a zero-height strip, or the bottom of the grid stays empty until a scroll forces
        // another build (measured on the demo: ~450 dp of content for a 600 dp viewport).
        let viewport = if viewport > 0.0 {
            viewport
        } else {
            FIRST_FRAME_VIEWPORT
        };
        let window_start = (content_offset - self.beyond_bounds).max(0.0);
        let window_end = content_offset + viewport + self.beyond_bounds;
        let mut window: Vec<usize> = Vec::new();
        let mut keys: Vec<u64> = Vec::new();
        let mut lanes_of: Vec<usize> = Vec::new();
        let mut start_cursors = vec![f32::MAX; lanes];
        for (index, slot) in slots.iter().enumerate() {
            let top = tops[index];
            let bottom = top + heights[index];
            if bottom < window_start || top > window_end {
                continue;
            }
            window.push(index);
            keys.push(key(index));
            lanes_of.push(slot.lane);
            if start_cursors[slot.lane] == f32::MAX {
                start_cursors[slot.lane] = top;
            }
        }
        let start_cursors: Vec<f32> = start_cursors
            .into_iter()
            .map(|cursor| if cursor == f32::MAX { 0.0 } else { cursor })
            .collect();

        // The container's parameters and the DATA SIGNATURE (the window's keys), declared before the
        // group starts: without them a data change at a stable offset Skips the group and the previous
        // frame's children stay on screen (measured: shrinking four items to one kept all four).
        ctx.changed(&self.count);
        ctx.changed(&self.cells);
        ctx.changed(&self.spacing);
        ctx.changed(&self.cross_spacing);
        ctx.changed(&self.content_padding);
        ctx.changed(&self.content_padding_cross);
        let mut signature = 0u64;
        for index in &window {
            signature = signature.wrapping_mul(31).wrapping_add(key(*index));
        }
        if let Some(version) = self.content_version {
            signature = crate::runtime::composer::mix_key(signature, version);
        }
        ctx.changed(&signature);

        let rtl = self
            .modifier
            .get_layout_direction()
            .unwrap_or(crate::layout::direction::current())
            == LayoutDirection::Rtl;
        let policy = StaggeredPolicy::<A> {
            lanes,
            spacing: self.spacing,
            cross_spacing: self.cross_spacing,
            cross_before: self.content_padding_cross.0,
            cross_after: self.content_padding_cross.1,
            main_before: self.content_padding.0,
            main_after: self.content_padding.1,
            count: self.count,
            rtl,
            cross_extent: cached_cross,
            window: window.clone(),
            keys,
            lanes_of,
            start_cursors,
            extent,
            shared,
            content_height: content_height.clone(),
            viewport_main: viewport_main.clone(),
            viewport_cross: viewport_cross.clone(),
            state: state.clone(),
            marker: PhantomData,
        };
        // A horizontal waterfall mirrors its MAIN axis under RTL, exactly as LazyRow does; a vertical
        // one keeps its main axis and mirrors the cross axis inside the policy.
        let count_for_semantics = self.count;
        let jump = {
            let shared = shared_for_jump.clone();
            let key = key.clone();
            let state = state.clone();
            let (spacing, lanes, pad) = (self.spacing, lanes, self.content_padding.0);
            move |index: usize| {
                // The item's estimated content start, from the same cache the window uses.
                let heights: Vec<f32> = {
                    let shared = shared.lock().unwrap_or_else(|e| e.into_inner());
                    (0..index + 1)
                        .map(|i| {
                            shared
                                .heights
                                .height_keyed(key(i))
                                .filter(|height| *height > 0.0)
                                .unwrap_or(ESTIMATE)
                        })
                        .collect()
                };
                let (slots, _) = assign_lanes(lanes, &heights, spacing);
                let start = slots.get(index).map(|slot| slot.main_start).unwrap_or(0.0);
                state.offset.set((pad + start).max(0.0));
            }
        };
        let modifier = Modifier::new()
            .lazy_scroll(content_height)
            .lazy_scroll_reverse(rtl && !A::VERTICAL)
            .then(A::scroll(state.clone()))
            // A reader hears a COLLECTION of `count` rows (or columns) and can ask it to bring an item
            // into view — Compose's `LazyStaggeredGridSemantics`.
            .then(
                Modifier::new().semantics(
                    crate::semantics::SemanticsConfig::new()
                        .collection_info(if A::VERTICAL {
                            crate::semantics::CollectionInfo::rows(count_for_semantics)
                        } else {
                            crate::semantics::CollectionInfo::columns(count_for_semantics)
                        })
                        .scroll_to_index_action(jump),
                ),
            )
            .then(self.modifier);
        build_container(ctx, modifier, policy, |ctx| {
            let item_base = ctx.next_key();
            for index in window {
                // A keyed group per item: the window shifts by one when the offset moves, and without
                // the key the item at loop position 0 would keep the previous item's slot (its
                // remembered values, effects and focus), instead of following its data key.
                let item_key = key(index);
                let group = crate::runtime::composer::mix_key(item_base, item_key);
                ctx.key(group, |ctx| {
                    if let Some(version) = self.content_version {
                        ctx.changed(&version);
                    }
                    // The item's position in the collection, so a reader says "3 of 40" instead of
                    // walking anonymous children (Compose's CollectionItemInfo on ogni item).
                    Stack::new()
                        .modifier(Modifier::new().semantics(
                            crate::semantics::SemanticsConfig::new().collection_item_info(
                                crate::semantics::CollectionItemInfo::new(index),
                            ),
                        ))
                        .build(ctx, |ctx| content(ctx, index));
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Constraints, Stack};
    use crate::runtime::composer::Composer;

    fn grid_frame(composer: &mut Composer, state: &ScrollState, count: usize, height: f32) {
        let state = state.clone();
        composer.compose(crate::compose!(|ctx| {
            LazyVerticalStaggeredGrid::new()
                .lanes(GridCells::Fixed(2))
                .spacing(4.0)
                .cross_spacing(4.0)
                .state(state)
                .modifier(Modifier::new().fill_max_width().height(200.0))
                .items(count, move |ctx, index| {
                    Stack::new()
                        .modifier(
                            Modifier::new()
                                .size(10.0, height)
                                .test_tag(format!("lane-item-{index}")),
                        )
                        .build(ctx, |_| {});
                })
                .build(ctx);
        }));
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
    }

    /// Each item goes into the shortest lane, the lanes are one cell wide plus the cross gap, and an
    /// item's main offset is its lane's cursor.
    #[test]
    fn a_staggered_grid_places_items_into_the_shortest_lane() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        grid_frame(&mut composer, &state, 4, 40.0);
        grid_frame(&mut composer, &state, 4, 40.0);

        let root = composer.layout_root().unwrap();
        let items: Vec<usize> = root.children.clone();
        assert_eq!(items.len(), 4, "all four items fit the 200 dp viewport");
        // The items keep their own 10 dp width (a cell places them, it does not stretch them), so the
        // CELL is read off the second lane's x offset: (300 - 4) / 2 + 4.
        assert_eq!(
            composer.arena_nodes()[items[0]].position,
            Offset::new(0.0, 0.0)
        );
        assert_eq!(
            composer.arena_nodes()[items[1]].position,
            Offset::new(152.0, 0.0),
            "the second item starts lane 1"
        );
        assert_eq!(
            composer.arena_nodes()[items[2]].position,
            Offset::new(0.0, 44.0),
            "the third follows the first in lane 0: 40 + 4"
        );
        assert_eq!(
            composer.arena_nodes()[items[3]].position,
            Offset::new(152.0, 44.0),
            "and the fourth follows the second"
        );
    }

    /// The height cache is keyed by the item's KEY: with keys that are not indices, a cache written by
    /// index never hit and every item stayed priced at the estimate (so the extent, and the scroll
    /// range, were wrong).
    #[test]

    fn a_key_that_is_not_an_index_still_feeds_the_cache() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        let mut frame = |composer: &mut Composer, state: &ScrollState| {
            let s = state.clone();
            composer.compose(crate::compose!(|ctx| {
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .state(s)
                    .modifier(Modifier::new().fill_max_width().height(200.0))
                    .items_with(
                        3,
                        // Keys far from the indices, as a data id would be.
                        |index| 1000 + index as u64 * 10,
                        |ctx, index| {
                            let height = if index == 0 { 1000.0 } else { 10.0 };
                            Stack::new()
                                .modifier(Modifier::new().size(10.0, height))
                                .build(ctx, |_| {});
                        },
                    )
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
        };
        for _ in 0..3 {
            frame(&mut composer, &state);
        }
        // The 1000 dp item makes the content 1000 tall, so the scroll range is 800.
        let limit = state.fling_limit.peek();
        assert!(
            (limit - 800.0).abs() <= 1.0,
            "the measured height reaches the extent through the key: {limit}"
        );
    }

    /// `GridCells::Adaptive` counts the lanes from the cross extent the last measure wrote back, so the
    /// first frame composes one lane and the next corrects it.
    #[test]

    fn adaptive_lanes_come_from_the_measured_cross_extent() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        let mut frame = |composer: &mut Composer, state: &ScrollState| {
            let s = state.clone();
            composer.compose(crate::compose!(|ctx| {
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Adaptive(90.0))
                    .state(s)
                    .modifier(Modifier::new().fill_max_width().height(200.0))
                    .items(6, |ctx, index| {
                        Stack::new()
                            .modifier(
                                Modifier::new()
                                    .size(10.0, 40.0)
                                    .test_tag(format!("adaptive-{index}")),
                            )
                            .build(ctx, |_| {});
                    })
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
        };
        for _ in 0..3 {
            frame(&mut composer, &state);
        }
        let root = composer.layout_root().unwrap();
        let items: Vec<usize> = root.children.clone();
        assert!(items.len() >= 3, "six items compose: {items:?}");
        let first_three: Vec<(f32, f32)> = items
            .iter()
            .take(3)
            .map(|child| {
                let node = &composer.arena_nodes()[*child];
                (node.position.x, node.position.y)
            })
            .collect();
        assert!(
            first_three
                .iter()
                .all(|(_, y)| (*y - first_three[0].1).abs() < 0.5),
            "a 300 dp grid at 90 dp per cell fits three lanes: {first_three:?}"
        );
        assert!(
            first_three[1].0 > first_three[0].0 && first_three[2].0 > first_three[1].0,
            "and the lanes run across: {first_three:?}"
        );
    }

    /// A WRAP-CONTENT parent hands both axes f32::MAX. The grid must still report a usable size and
    /// compose its window instead of collapsing to zero or poisoning the parent with the sentinel.
    #[test]
    fn an_unbounded_parent_still_measures_a_usable_grid() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        for _ in 0..2 {
            let s = state.clone();
            composer.compose(crate::compose!(|ctx| {
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .spacing(8.0)
                    .state(s)
                    .items(6, |ctx, index| {
                        Stack::new()
                            .modifier(
                                Modifier::new()
                                    .size(10.0, 40.0)
                                    .test_tag(format!("free-{index}")),
                            )
                            .build(ctx, |_| {});
                    })
                    .build(ctx);
            }));
            composer.layout(Constraints::UNBOUNDED);
        }
        let root = composer.layout_root().unwrap();
        assert!(
            root.measured_size.height > 0.0,
            "a usable height: {:?}",
            root.measured_size
        );
        assert!(
            root.measured_size.width < 100_000.0,
            "and the cross sentinel never reaches the parent: {:?}",
            root.measured_size
        );
        assert!(
            !root.children.is_empty(),
            "the window composes under an unbounded parent"
        );
    }

    /// The waterfall's GEOMETRY must not move while scrolling: with uniform tiles in two lanes, items
    /// 2i and 2i+1 share a content y and the ladder steps by one tile plus one gap, at ANY offset. Before
    /// the single-shift anchor each lane was seeded from its own anchor, so a left/right pair's y
    /// difference drifted as the user scrolled.
    #[test]
    fn the_content_geometry_does_not_drift_while_scrolling() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        let mut frame = |composer: &mut Composer, state: &ScrollState| {
            let s = state.clone();
            composer.compose(crate::compose!(|ctx| {
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .spacing(8.0)
                    .state(s)
                    .modifier(Modifier::new().fill_max_width().height(200.0))
                    .items(12, |ctx, _index| {
                        Stack::new()
                            .modifier(Modifier::new().fill_max_width().height(40.0))
                            .build(ctx, |_| {});
                    })
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
        };
        for _ in 0..2 {
            frame(&mut composer, &state);
        }
        let ladder = |composer: &Composer| -> Vec<f32> {
            let root = composer.layout_root().unwrap();
            root.children
                .iter()
                .map(|child| composer.arena_nodes()[*child].position.y)
                .collect()
        };
        let at_top = ladder(&composer);
        assert!(at_top.len() >= 4, "a window of tiles: {at_top:?}");
        assert!(
            (at_top[0] - at_top[1]).abs() < 0.5,
            "the first two tiles open both lanes at the same y: {at_top:?}"
        );
        assert!(
            (at_top[2] - at_top[0] - 48.0).abs() < 0.5,
            "the ladder steps by one tile plus one gap: {at_top:?}"
        );

        state.offset.set(150.0);
        for _ in 0..2 {
            frame(&mut composer, &state);
        }
        let scrolled = ladder(&composer);
        assert!(
            (scrolled[0] - scrolled[1]).abs() < 0.5,
            "the lanes stay level after scrolling: {scrolled:?}"
        );
        assert!(
            (scrolled[2] - scrolled[0] - 48.0).abs() < 0.5,
            "and the ladder step is unchanged: {scrolled:?}"
        );
    }

    /// At the BOTTOM the scroll range must end where the content does: the estimated extent is an
    /// upper bound, and reporting it let the view scroll past the last tile (blank space below it).
    #[test]
    fn the_scroll_range_ends_at_the_last_tile() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        for _ in 0..2 {
            grid_frame(&mut composer, &state, 40, 40.0);
        }
        state.offset.set(1.0e9);
        for _ in 0..3 {
            grid_frame(&mut composer, &state, 40, 40.0);
        }
        let root = composer.layout_root().unwrap();
        let bottom = root.children.iter().fold(0.0f32, |bottom, child| {
            let node = &composer.arena_nodes()[*child];
            bottom.max(node.position.y + node.measured_size.height)
        });
        let offset = state.offset.get();
        assert!(
            (bottom - (offset + 200.0)).abs() <= 1.0,
            "the last tile ends exactly at the viewport bottom: bottom {bottom}, offset {offset}"
        );
    }

    /// A HEIGHT change re-assigns lanes, and the anchor's lane can move with it. The old code folded
    /// that lane difference into the whole waterfall's shift, which pushed the content down and left a
    /// blank strip between the controls and the first tile (reported from a screenshot).
    #[test]
    fn a_height_change_does_not_leave_a_blank_strip_above_the_tiles() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        let mut frame = |composer: &mut Composer, state: &ScrollState, tall: bool| {
            let s = state.clone();
            composer.compose(crate::compose!(|ctx| {
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .spacing(8.0)
                    .state(s)
                    .modifier(Modifier::new().fill_max_width().height(200.0))
                    .items(12, move |ctx, index| {
                        let height = if tall {
                            if index % 3 == 0 { 120.0 } else { 40.0 }
                        } else {
                            40.0
                        };
                        Stack::new()
                            .modifier(Modifier::new().fill_max_width().height(height))
                            .build(ctx, |_| {});
                    })
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
        };
        for _ in 0..2 {
            frame(&mut composer, &state, true);
        }
        state.offset.set(120.0);
        for _ in 0..2 {
            frame(&mut composer, &state, true);
        }
        for _ in 0..2 {
            frame(&mut composer, &state, false);
        }
        let root = composer.layout_root().unwrap();
        let top = root
            .children
            .iter()
            .map(|child| composer.arena_nodes()[*child].position.y)
            .fold(f32::MAX, f32::min);
        assert!(
            top.abs() < 1.0,
            "the content starts at the grid's top, never below a blank strip: {top}"
        );
    }
    /// A COLD JUMP: the window is chosen from estimated tops, and before the anchors were recorded the
    /// composed block could land hundreds of dp away from the viewport and show a blank frame.
    #[test]
    fn a_cold_jump_lands_the_composed_block_in_the_viewport() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        for _ in 0..2 {
            grid_frame(&mut composer, &state, 200, 40.0);
        }
        // Jump far past everything that has been measured so far.
        state.offset.set(4000.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        let root = composer.layout_root().unwrap();
        let (top, bottom) =
            root.children
                .iter()
                .fold((f32::MAX, 0.0f32), |(top, bottom), child| {
                    let node = &composer.arena_nodes()[*child];
                    (
                        top.min(node.position.y),
                        bottom.max(node.position.y + node.measured_size.height),
                    )
                });
        assert!(
            top <= 4000.0 && bottom >= 4200.0,
            "the composed block spans the 200 dp viewport at the 4000 dp offset: {top}..{bottom}"
        );
    }

    /// The main-axis content padding moves the first item down and counts towards the extent (it used
    /// to be stored and never applied).
    #[test]
    fn the_main_content_padding_offsets_the_items() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        for _ in 0..2 {
            let s = state.clone();
            composer.compose(crate::compose!(|ctx| {
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .content_padding(30.0, 10.0)
                    .state(s)
                    .modifier(Modifier::new().fill_max_width().height(200.0))
                    .items(2, |ctx, index| {
                        Stack::new()
                            .modifier(
                                Modifier::new()
                                    .size(10.0, 40.0)
                                    .test_tag(format!("pad-item-{index}")),
                            )
                            .build(ctx, |_| {});
                    })
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
        }
        let root = composer.layout_root().unwrap();
        let items: Vec<usize> = root.children.clone();
        assert_eq!(items.len(), 2);
        assert_eq!(
            composer.arena_nodes()[items[0]].position.y,
            30.0,
            "the content starts 30 dp in"
        );
    }

    /// The offset is clamped into the range the extent allows. Without the clamp a programmatic
    /// `offset.set(10000)` stayed 10000 and the grid composed nothing, forever (measured).
    #[test]
    fn the_offset_is_clamped_into_the_scroll_range() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        // Content that FITS: nothing may scroll.
        let state = ScrollState::new();
        let mut composer = Composer::new();
        grid_frame(&mut composer, &state, 4, 40.0);
        grid_frame(&mut composer, &state, 4, 40.0);
        state.offset.set(10000.0);
        grid_frame(&mut composer, &state, 4, 40.0);
        assert_eq!(
            state.offset.get(),
            0.0,
            "a grid whose content fits cannot scroll"
        );

        // A tall grid: the clamp is extent - viewport. 200 items of 40 dp in two lanes with the
        // helper's 4 dp spacing are (100 * 44) - 4 = 4396, so 4396 - 200 = 4196.
        let state = ScrollState::new();
        let mut composer = Composer::new();
        for _ in 0..3 {
            grid_frame(&mut composer, &state, 200, 40.0);
        }
        state.offset.set(999_999.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        let clamped = state.offset.get();
        assert!(
            (clamped - 4196.0).abs() <= 2.0,
            "the offset clamps to the deepest lane minus the viewport: {clamped}"
        );
        assert!(
            (state.fling_limit.peek() - 4196.0).abs() <= 2.0,
            "and the INPUT path's fling limit is that same range: {}",
            state.fling_limit.peek()
        );
    }

    /// A DATA change has to re-enter the container: the group compares parameters and a data signature,
    /// so dropping items at a stable offset does not leave last frame's children behind (measured:
    /// shrinking four items to one kept all four nodes until the signature was declared).
    #[test]
    fn a_data_change_re_enters_the_container() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        grid_frame(&mut composer, &state, 4, 40.0);
        grid_frame(&mut composer, &state, 4, 40.0);
        assert_eq!(
            composer.layout_root().unwrap().children.len(),
            4,
            "four items compose"
        );
        grid_frame(&mut composer, &state, 1, 40.0);
        grid_frame(&mut composer, &state, 1, 40.0);
        assert_eq!(
            composer.layout_root().unwrap().children.len(),
            1,
            "and shrinking to one leaves exactly one composed child"
        );
    }

    /// The window follows the scroll offset: only the items near it compose, while the content extent
    /// (and so the scroll range) still covers the whole data set.
    #[test]
    fn the_window_follows_the_scroll_offset() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let mut composer = Composer::new();
        // 200 items of 40 dp in two lanes: 100 per lane, so the content is ~4400 dp tall.
        grid_frame(&mut composer, &state, 200, 40.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        let root = composer.layout_root().unwrap();
        let first_window = root.children.len();
        assert!(
            first_window < 200,
            "the first frame only composes a window, not all 200 items: {first_window}"
        );

        state.offset.set(2000.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        grid_frame(&mut composer, &state, 200, 40.0);
        let root = composer.layout_root().unwrap();
        // Positions are CONTENT coordinates, so "above the viewport" is "smaller than the offset".
        let first_y = root
            .children
            .iter()
            .map(|child| composer.arena_nodes()[*child].position.y)
            .fold(f32::MAX, f32::min);
        assert!(
            first_y < 2000.0,
            "the composed window starts above the 2000 dp offset: {first_y}"
        );
        assert!(
            first_y > 1200.0,
            "and not far above it (the 600 dp overscan): {first_y}"
        );
    }

    #[test]
    fn window_shift_keeps_remembered_state_with_item_key() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::animation::clear_all_animations();
        let state = ScrollState::new();
        let next_token = Arc::new(AtomicUsize::new(1));
        let probe = crate::runtime::state::State::new(0u64);
        let tokens = Arc::new(Mutex::new(std::collections::HashMap::<usize, usize>::new()));
        let mut composer = Composer::new();
        let run = |composer: &mut Composer, offset: f32| {
            state.offset.set(offset);
            let st = state.clone();
            let nt = next_token.clone();
            let pr = probe.clone();
            let out = tokens.clone();
            composer.compose(crate::compose!(|ctx| {
                let nt_inner = nt.clone();
                let pr_inner = pr.clone();
                let out_inner = out.clone();
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .spacing(4.0)
                    .cross_spacing(4.0)
                    .state(st)
                    .modifier(Modifier::new().fill_max_width().height(200.0))
                    .items_with(
                        120,
                        |index| 10_000 + index as u64,
                        move |ctx, index| {
                            let _ = pr_inner.get();
                            let token = ctx.remember(|| nt_inner.fetch_add(1, Ordering::Relaxed));
                            out_inner.lock().unwrap().insert(index, token.get());
                            Stack::new().modifier(Modifier::new().size(10.0, 40.0)).build(ctx, |_| {});
                        },
                    )
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 300.0, 0.0, 200.0));
        };
        run(&mut composer, 0.0);
        run(&mut composer, 0.0);
        let before = tokens.lock().unwrap().clone();
        assert!(!before.is_empty());
        // Force surviving items to re-enter after shifting the window so we verify every
        // overlapping item still hits its original `remember` slot (not a newly allocated token).
        tokens.lock().unwrap().clear();
        probe.set(1);
        run(&mut composer, 900.0);
        run(&mut composer, 900.0);
        let after = tokens.lock().unwrap().clone();
        let dropped = before.keys().filter(|k| !after.contains_key(k)).count();
        let mut overlap = 0usize;
        for (index, token) in &after {
            if let Some(&prev_token) = before.get(index) {
                overlap += 1;
                assert_eq!(*token, prev_token, "item {index} must keep its remembered value after shift");
            }
        }
        assert!(
            dropped > 0 && overlap > 0,
            "expected a partial window shift (before={:?}, after={:?})",
            before.keys().collect::<Vec<_>>(),
            after.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn staggered_grid_prunes_replaced_same_count_keys_and_honors_content_version() {
        use std::sync::{Arc, Mutex};
        let state = ScrollState::new();
        let key_offset = Arc::new(Mutex::new(0u64));
        let payload = Arc::new(Mutex::new("v1"));
        let seen = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let mut composer = Composer::new();

        let run = |composer: &mut Composer, offset: u64, version: u64, value: &'static str| {
            *key_offset.lock().unwrap() = offset;
            *payload.lock().unwrap() = value;
            seen.lock().unwrap().clear();
            let st = state.clone();
            let ko = key_offset.clone();
            let pl = payload.clone();
            let sn = seen.clone();
            composer.compose(crate::compose!(|ctx| {
                let ko_k = ko.clone();
                let pl_b = pl.clone();
                let sn_b = sn.clone();
                LazyVerticalStaggeredGrid::new()
                    .lanes(GridCells::Fixed(2))
                    .state(st)
                    .content_version(version)
                    .modifier(Modifier::new().width(200.0).height(200.0))
                    .items_with(
                        4,
                        move |index| *ko_k.lock().unwrap() + index as u64,
                        move |ctx, _index| {
                            sn_b.lock().unwrap().push(*pl_b.lock().unwrap());
                            Stack::new()
                                .modifier(Modifier::new().height(40.0).fill_max_width())
                                .build(ctx, |_| {});
                        },
                    )
                    .build(ctx);
            }));
            composer.layout(Constraints::new(0.0, 200.0, 0.0, 200.0));
        };

        run(&mut composer, 0, 1, "v1");
        assert_eq!(*seen.lock().unwrap(), vec!["v1", "v1", "v1", "v1"]);
        // Same count, same keys, bumped content_version must refresh active tiles.
        run(&mut composer, 0, 2, "v2");
        assert_eq!(*seen.lock().unwrap(), vec!["v2", "v2", "v2", "v2"]);
        // Same count, replaced keys must prune old keys from the keyed height cache on next build.
        run(&mut composer, 100, 2, "v2");
        run(&mut composer, 100, 3, "v3");
        assert_eq!(*seen.lock().unwrap(), vec!["v3", "v3", "v3", "v3"]);
    }

    #[test]
    fn incremental_lane_prefix_skips_unchanged_head_and_handles_stale_prune() {
        let mut shared = Shared {
            heights: ItemHeightCache::new(),
            heights_rev: 0,
            cached_plan: None,
            anchors: Vec::new(),
            last_recompute_start: None,
        };
        let lanes = 2usize;
        let spacing = 4.0f32;
        let keys: Vec<u64> = (100..112).collect();
        let mut keys_sig = 0xcbf29ce484222325u64;
        for &k in &keys {
            keys_sig ^= k;
            keys_sig = keys_sig.wrapping_mul(0x100000001b3);
        }
        for (i, &k) in keys.iter().enumerate() {
            shared.heights.record_keyed(k, 40.0 + (i % 3) as f32 * 20.0);
        }
        shared.heights_rev = 1;
        let shared = Arc::new(Mutex::new(shared));
        let rebuild = |shared: &Arc<Mutex<Shared>>| -> Arc<CachedStaggeredPlan> {
            let mut s = shared.lock().unwrap();
            if let Some(cached) = s.cached_plan.as_ref()
                && cached.heights_rev == s.heights_rev
            {
                let cloned = cached.clone();
                s.last_recompute_start = None;
                return cloned;
            }
            let prev_plan = s.cached_plan.take();
            let heights: Vec<f32> = keys
                .iter()
                .map(|&k| s.heights.height_keyed(k).unwrap_or(ESTIMATE))
                .collect();
            let built = if let Some(mut existing_arc) = prev_plan {
                let first_changed = heights
                    .iter()
                    .zip(existing_arc.heights.iter())
                    .position(|(a, b)| a.to_bits() != b.to_bits())
                    .unwrap_or(keys.len());
                s.last_recompute_start = Some(first_changed);
                let existing = Arc::make_mut(&mut existing_arc);
                existing.heights_rev = s.heights_rev;
                if first_changed < keys.len() {
                    existing.deepest = assign_lanes_from_prefix(
                        lanes,
                        &heights,
                        spacing,
                        first_changed,
                        &mut existing.slots,
                        &mut existing.cursors_after,
                    );
                    existing.heights = heights;
                }
                existing_arc
            } else {
                s.last_recompute_start = Some(0);
                let mut slots = Vec::new();
                let mut cursors_after = Vec::new();
                let deepest = assign_lanes_from_prefix(
                    lanes,
                    &heights,
                    spacing,
                    0,
                    &mut slots,
                    &mut cursors_after,
                );
                Arc::new(CachedStaggeredPlan {
                    lanes,
                    count: keys.len(),
                    spacing_bits: spacing.to_bits(),
                    keys_sig,
                    heights_rev: s.heights_rev,
                    heights,
                    slots,
                    cursors_after,
                    deepest,
                })
            };
            s.cached_plan = Some(built.clone());
            built
        };

        let p0 = rebuild(&shared);
        assert_eq!(shared.lock().unwrap().last_recompute_start, Some(0));
        let p1 = rebuild(&shared);
        assert_eq!(shared.lock().unwrap().last_recompute_start, None);
        assert!(Arc::ptr_eq(&p0, &p1));
        drop(p0);
        drop(p1);

        // Bump height of item 9 only -> prefix 0..9 must stay untouched.
        {
            let mut s = shared.lock().unwrap();
            s.heights.record_keyed(keys[9], 130.0);
            s.heights_rev += 1;
        }
        let p2 = rebuild(&shared);
        assert_eq!(shared.lock().unwrap().last_recompute_start, Some(9));
        let (full_slots, full_ext) = assign_lanes(lanes, &p2.heights, spacing);
        assert_eq!(p2.slots, full_slots);
        assert_eq!(p2.deepest, full_ext);
        drop(p2);

        // Stale key prune bumps heights_rev without changing any live height -> 0 lane recomputes.
        {
            let mut s = shared.lock().unwrap();
            s.heights_rev += 1;
        }
        let p3 = rebuild(&shared);
        assert_eq!(shared.lock().unwrap().last_recompute_start, Some(keys.len()));
        assert_eq!(p3.slots, full_slots);
    }
}
