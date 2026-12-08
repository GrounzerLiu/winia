use super::*;

// ── ScrollableTabRow ──

/// Scrollable TabRow (modeled after Compose PrimaryScrollableTabRow / SecondaryScrollableTabRow).
///
/// Unlike the fixed `TabRow`: tabs are laid out at their natural content width (minimum `min_tab_width`),
/// horizontally scrollable when exceeding the viewport; when the selected tab changes, auto-scroll to center it (aligned with Compose
/// `ScrollableTabData.calculateTabOffset`).
///
/// Usage:
/// ```ignore
/// let state = ctx.remember(|| ScrollState::new()).get();
/// ScrollableTabRow::new(selected_index, |ctx| {
///     Tab::new(...).text(...).build(ctx);
/// }).scroll_state(state).build(ctx);
/// ```
pub struct ScrollableTabRow {
    pub(crate) selected_tab_index: usize,
    pub(crate) content: Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>,
    pub(crate) modifier: Modifier,
    pub(crate) scroll_state: Option<crate::modifier::ScrollState>,
    pub(crate) container_color: Option<Color>,
    pub(crate) content_color: Option<Color>,
    pub(crate) follow_content_size: bool,
    pub(crate) divider_color: Option<Color>,
    pub(crate) indicator_color: Option<Color>,
    pub(crate) indicator_shape: Option<Shape>,
    pub(crate) edge_padding: f32,
    pub(crate) min_tab_width: f32,
    /// A caller-supplied indicator (see [`ScrollableTabRow::indicator`]). Like the fixed variant's,
    /// it is composed DURING measurement, because the positions are measure-time data.
    pub(crate) indicator_slot:
        Option<std::sync::Arc<dyn Fn(&mut ComposeCtx, TabIndicatorScope) + Send + Sync>>,
}

/// Scrollable TabRow defaults (aligned with Compose `TabRowDefaults`).
pub struct ScrollableTabRowDefaults;

impl ScrollableTabRowDefaults {
    /// Minimum tab width (`ScrollableTabRowMinTabWidth = 90dp`)
    pub fn min_tab_width() -> f32 {
        SCROLLABLE_TAB_ROW_MIN_TAB_WIDTH
    }
    /// Start edge padding (`ScrollableTabRowEdgeStartPadding = 52dp`)
    pub fn edge_start_padding() -> f32 {
        SCROLLABLE_TAB_ROW_EDGE_START_PADDING
    }
}

impl ScrollableTabRow {
    pub fn new(
        selected_tab_index: usize,
        content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        Self {
            selected_tab_index,
            content: Box::new(content),
            modifier: Modifier::new(),
            scroll_state: None,
            container_color: None,
            content_color: None,
            follow_content_size: true, // Default Primary
            divider_color: None,
            indicator_color: None,
            indicator_shape: None,
            edge_padding: SCROLLABLE_TAB_ROW_EDGE_START_PADDING,
            min_tab_width: SCROLLABLE_TAB_ROW_MIN_TAB_WIDTH,
            indicator_slot: None,
        }
    }

    /// Supply the indicator yourself — the same contract as [`TabRow::indicator`] (Compose's
    /// `indicator` parameter), with one difference the scrollable variant owns: the positions are in
    /// the SCROLLING CONTENT's coordinate space, so an indicator built from them scrolls with the tabs
    /// (which is what Compose's scrollable indicator does).
    pub fn indicator(
        mut self,
        indicator: impl Fn(&mut ComposeCtx, TabIndicatorScope) + Send + Sync + 'static,
    ) -> Self {
        self.indicator_slot = Some(std::sync::Arc::new(indicator));
        self
    }

    /// Set to Secondary style (full-width rectangular indicator, content color OnSurface).
    pub fn secondary(mut self) -> Self {
        self.follow_content_size = false;
        self.indicator_shape = Some(Shape::Rectangle);
        self
    }

    /// Scroll state (created internally via remember when absent)
    pub fn scroll_state(mut self, state: crate::modifier::ScrollState) -> Self {
        self.scroll_state = Some(state);
        self
    }

    /// Start edge padding (default 52dp)
    pub fn edge_padding(mut self, padding: f32) -> Self {
        self.edge_padding = padding;
        self
    }

    /// Minimum tab width (default 90dp)
    pub fn min_tab_width(mut self, width: f32) -> Self {
        self.min_tab_width = width;
        self
    }

    pub fn container_color(mut self, color: Color) -> Self {
        self.container_color = Some(color);
        self
    }
    pub fn content_color(mut self, color: Color) -> Self {
        self.content_color = Some(color);
        self
    }
    pub fn divider_color(mut self, color: Color) -> Self {
        self.divider_color = Some(color);
        self
    }
    pub fn indicator_color(mut self, color: Color) -> Self {
        self.indicator_color = Some(color);
        self
    }
    pub fn indicator_shape(mut self, shape: Shape) -> Self {
        self.indicator_shape = Some(shape);
        self
    }
    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.selected_tab_index);
        ctx.changed(&self.follow_content_size);
        ctx.changed(&self.edge_padding);
        ctx.changed(&self.min_tab_width);
        ctx.changed(&self.container_color);
        ctx.changed(&self.content_color);
        ctx.changed(&self.divider_color);
        ctx.changed(&self.indicator_color);
        ctx.changed(&self.indicator_shape);

        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let direction = self
            .modifier
            .get_layout_direction()
            .unwrap_or(crate::layout::direction::current());
        ctx.changed(&direction);
        let is_rtl = direction == LayoutDirection::Rtl;

        let scroll_state = self
            .scroll_state
            .clone()
            .unwrap_or_else(|| ctx.remember(crate::modifier::ScrollState::new).get());

        let container_color = self
            .container_color
            .unwrap_or_else(|| TabRowDefaults::container_color(&theme));
        let content_color = self.content_color.unwrap_or_else(|| {
            if self.follow_content_size {
                TabRowDefaults::primary_content_color(&theme)
            } else {
                TabRowDefaults::secondary_content_color(&theme)
            }
        });
        let divider_color = self
            .divider_color
            .unwrap_or_else(|| TabRowDefaults::divider_color(&theme));
        let indicator_color = self.indicator_color.unwrap_or_else(|| {
            if self.follow_content_size {
                TabRowDefaults::primary_indicator_color(&theme)
            } else {
                TabRowDefaults::secondary_indicator_color(&theme)
            }
        });
        let indicator_shape = self.indicator_shape.unwrap_or_else(|| {
            if self.follow_content_size {
                TabRowDefaults::primary_indicator_shape()
            } else {
                TabRowDefaults::secondary_indicator_shape()
            }
        });

        // Animation state (same as the fixed TabRow)
        let offset_state = ctx.remember(|| 0.0f32);
        let width_state = ctx.remember(|| 0.0f32);
        let initialized = ctx
            .remember(|| std::sync::Arc::new(AtomicBool::new(false)))
            .get();
        // ScrollableTabData: last selected (remembered across frames — the animation trigger)
        let last_selected = ctx
            .remember(|| std::sync::Arc::new(AtomicI32::new(-1)))
            .get();
        // Last direction (0=LTR 1=RTL) — when direction changes, the offset semantics mirror-flip,
        // so last_selected must be reset to force re-centering next frame (user-tested: selection not centered after direction switch)
        let last_dir = ctx
            .remember(|| std::sync::Arc::new(AtomicI32::new(-1)))
            .get();
        let dir_code = if is_rtl { 1 } else { 0 };
        if last_dir.load(Ordering::Relaxed) != dir_code {
            last_dir.store(dir_code, Ordering::Relaxed);
            last_selected.store(-1, Ordering::Relaxed);
        }
        // First-frame marker: fling_limit is not written back on the first frame — delay the centering scroll until the second frame
        let layout_seen = ctx.remember(|| false);

        let content = self.content;
        let policy = ScrollableTabRowLayoutPolicy {
            selected_tab_index: self.selected_tab_index,
            follow_content_size: self.follow_content_size,
            offset_state: offset_state.clone(),
            width_state: width_state.clone(),
            initialized: initialized.clone(),
            direction,
            edge_padding: self.edge_padding,
            min_tab_width: self.min_tab_width,
            scroll_state: scroll_state.clone(),
            last_selected,
            layout_seen: layout_seen.clone(),
            indicator_slot: self.indicator_slot,
        };

        // Root modifier: horizontal scroll container + background color (background covers the viewport — the
        // scrolling content translates above it, matching the Compose Surface wrapping ScrollableTabRow semantics).
        // ⚠ RTL: the scroll container is marked reverse (render translation mirrors — offset 0 shows the
        // content end), tab positions are mirrored inside the policy (rightmost is the first tab).
        let root_modifier = Modifier::new()
            .fill_max_width()
            .horizontal_scroll(scroll_state)
            .horizontal_scroll_reverse(is_rtl)
            .background(container_color, Shape::Rectangle)
            .then(self.modifier);

        match ctx.start_restartable_group(key, root_modifier, policy) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                WiniaTheme::with_content_color(content_color, ctx, |ctx| {
                    content(ctx);
                });
                // Divider leaf (full content width — translates with scrolling)
                let div_key = ctx.next_key();
                ctx.start_leaf(
                    div_key,
                    Modifier::new()
                        .fill_max_width()
                        .height(1.0)
                        .background(divider_color, Shape::Rectangle),
                );
                ctx.end_node();
                // Indicator leaf (content coordinate system — translates with scrolling)
                let ind_key = ctx.next_key();
                ctx.start_leaf(
                    ind_key,
                    Modifier::new().background(indicator_color, indicator_shape),
                );
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    }
}

/// ScrollableTabRow layout: children = [tab0, ..., tabN-1, divider, indicator].
///
/// Tabs are laid out left-to-right at natural content width (≥ min_tab_width); layoutWidth =
/// 2×edgePadding + ΣtabW; divider is full-width at the bottom; the indicator is centered on the selected tab slot.
/// ScrollableTabData-equivalent logic: selected change → compute centered offset → animate scroll.
struct ScrollableTabRowLayoutPolicy {
    pub(crate) selected_tab_index: usize,
    pub(crate) follow_content_size: bool,
    pub(crate) offset_state: State<f32>,
    pub(crate) width_state: State<f32>,
    pub(crate) initialized: std::sync::Arc<AtomicBool>,
    pub(crate) direction: LayoutDirection,
    pub(crate) edge_padding: f32,
    pub(crate) min_tab_width: f32,
    pub(crate) scroll_state: crate::modifier::ScrollState,
    /// Last selected tab index (-1 = first frame) — a selection change triggers the centering scroll
    pub(crate) last_selected: std::sync::Arc<AtomicI32>,
    /// First-frame marker: within policy.measure, fling_limit has not been written back yet (the scroll container
    /// writes fling_limit after measure), so the first frame must not consume last_selected. set(true) notify → next frame
    /// re-measures → fling_limit ready → correct centering scroll.
    pub(crate) layout_seen: State<bool>,
    /// See [`ScrollableTabRow::indicator`]: composed at measure time with the positions.
    pub(crate) indicator_slot:
        Option<std::sync::Arc<dyn Fn(&mut ComposeCtx, TabIndicatorScope) + Send + Sync>>,
}

/// Manual, not derived: the indicator slot is a closure, which has no `Debug`.
impl std::fmt::Debug for ScrollableTabRowLayoutPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScrollableTabRowLayoutPolicy")
            .field("selected_tab_index", &self.selected_tab_index)
            .field("has_indicator_slot", &self.indicator_slot.is_some())
            .finish()
    }
}

impl MeasurePolicy for ScrollableTabRowLayoutPolicy {
    /// The row can compose a caller-supplied indicator during measurement (see the trait method's
    /// contract and `ScrollableTabRow::indicator`).
    fn subcomposes(&self) -> bool {
        self.indicator_slot.is_some()
    }

    fn measure(
        &self,
        nodes: &mut Vec<LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        _constraints: Constraints,
    ) -> (Size, Vec<Placement>) {
        // Two-stage dependency: animation value get() registers on this node (the scroll container) — animation frames re-measure this node
        self.offset_state.get();
        self.width_state.get();

        let n = children.len();
        let tab_count = if n >= 2 { n - 2 } else { 0 };
        let indicator_h = ACTIVE_INDICATOR_HEIGHT;

        if tab_count == 0 {
            return (Size::new(0.0, 0.0), Vec::new());
        }

        // 1st pass: Compose's intrinsic fold for the scrollable variant (TabRow.kt:582-600). The
        // content sits in a horizontal scroll out there, so both axes are unbounded at the query:
        // `maxIntrinsicHeight(Constraints.Infinity)` for the height and `maxIntrinsicWidth(
        // Constraints.Infinity)` for a tab's natural width — the latter is also what the indicator's
        // contentWidth is measured from, "based on incoming content size, not on forced minimum
        // width" (TabRow.kt:596-600). No tab is measured in this pass.
        let mut layout_height = 0.0f32;
        let mut natural_widths = Vec::with_capacity(tab_count);
        for i in 0..tab_count {
            let h = intrinsic_size_of(
                nodes,
                policies,
                children[i],
                IntrinsicQuery::MaxHeight,
                f32::MAX,
            );
            if h > layout_height {
                layout_height = h;
            }
        }
        for i in 0..tab_count {
            natural_widths.push(intrinsic_size_of(
                nodes,
                policies,
                children[i],
                IntrinsicQuery::MaxWidth,
                f32::MAX,
            ));
        }

        // 2nd pass: tight height (minHeight=maxHeight=layoutHeight), natural width ≥ minTabWidth;
        // measure all tabs first to collect widths (RTL needs the total width to mirror placement)
        let mut tab_measurements: Vec<(f32, Size, f32)> = Vec::with_capacity(tab_count);
        for i in 0..tab_count {
            let c = Constraints::new(self.min_tab_width, f32::MAX, layout_height, layout_height);
            let (size, _) = measure_node(nodes, policies, children[i], c);
            let width = size.width.max(self.min_tab_width);
            // Compose subtracts the horizontal padding from the RAW intrinsic width and floors it at
            // the 24dp touch target (TabRow.kt:601-603) — the minimum width a tab is forced to does
            // NOT shrink the indicator's content box, so this is the one place that does not clamp to
            // the placed width.
            let content_width =
                (natural_widths[i] - HORIZONTAL_TEXT_PADDING * 2.0).max(MIN_INDICATOR_WIDTH);
            tab_measurements.push((width, size, content_width));
        }
        let layout_width =
            2.0 * self.edge_padding + tab_measurements.iter().map(|(w, _, _)| w).sum::<f32>();

        // Place tabs: LTR left-to-right (starting from edge_padding), RTL right-to-left (mirrored)
        let is_rtl = self.direction == LayoutDirection::Rtl;
        let mut placements = Vec::with_capacity(n);
        let mut positions = Vec::with_capacity(tab_count);
        for i in 0..tab_count {
            let (width, size, content_width) = tab_measurements[i];
            let left = if is_rtl {
                layout_width
                    - self.edge_padding
                    - tab_measurements[..=i]
                        .iter()
                        .map(|(w, _, _)| w)
                        .sum::<f32>()
            } else {
                self.edge_padding + tab_measurements[..i].iter().map(|(w, _, _)| w).sum::<f32>()
            };
            positions.push(TabPosition::new(left, width, content_width));
            placements.push(Placement {
                size,
                position: Offset::new(left, 0.0),
            });
        }

        // Divider (full content width)
        let (div_size, _) = measure_node(
            nodes,
            policies,
            children[n - 2],
            Constraints::new(0.0, layout_width, 0.0, f32::MAX),
        );
        placements.push(Placement {
            size: Size::new(layout_width, div_size.height),
            position: Offset::new(0.0, layout_height - div_size.height),
        });

        // Indicator (same as the fixed variant: centered on the slot, dual-State animation)
        let (target_offset, target_width) = if self.selected_tab_index < tab_count {
            let pos = &positions[self.selected_tab_index];
            let w = if self.follow_content_size {
                pos.content_width
            } else {
                pos.width
            };
            (pos.left + (pos.width - w) / 2.0, w)
        } else {
            (0.0, 0.0)
        };

        if let Some(slot) = &self.indicator_slot {
            // The caller's indicator, composed with the positions this measurement produced. Those
            // positions are in the SCROLLING CONTENT's space, so what the caller builds scrolls with
            // the tabs — Compose's scrollable indicator behaves the same way.
            let scope = TabIndicatorScope {
                positions: positions.clone(),
                selected_index: self.selected_tab_index,
            };
            // Overlay-shaped here too: the tabs define the row's size, not the indicator.
            crate::layout::subcompose::subcompose_overlay(
                Constraints::new(0.0, layout_width, 0.0, layout_height),
                |ctx| slot(ctx, scope.clone()),
            );
            // The default bar's node still exists (the children list is [tabs.., divider, indicator]),
            // so give it a ZERO area: without a placement it would keep the previous frame's geometry
            // and paint on top of the caller's indicator.
            placements.push(Placement {
                size: Size::new(0.0, 0.0),
                position: Offset::new(0.0, layout_height),
            });
            // Scroll-into-view still runs: the selected tab is centred whether or not the caller draws
            // the bar (it is the one that needs the offsets recorded by the measure).
            self.scroll_selected_into_view(&positions, layout_width, is_rtl);
            return (Size::new(layout_width, layout_height), placements);
        }

        if !self.initialized.load(Ordering::Relaxed) {
            self.offset_state.set(target_offset);
            self.width_state.set(target_width);
            self.initialized.store(true, Ordering::Relaxed);
        } else {
            let spec = indicator_spring();
            crate::animation::push_animatable(
                self.offset_state.clone(),
                target_offset,
                spec.clone(),
            );
            crate::animation::push_animatable(self.width_state.clone(), target_width, spec);
        }

        let current_off = self.offset_state.peek();
        let current_w = self.width_state.peek();

        placements.push(Placement {
            size: Size::new(current_w, indicator_h),
            position: Offset::new(current_off, layout_height - indicator_h),
        });

        self.scroll_selected_into_view(&positions, layout_width, is_rtl);

        (Size::new(layout_width, layout_height), placements)
    }

    fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], placements: &[Placement]) {
        for (index, &child) in children.iter().enumerate() {
            if let Some(p) = placements.get(index) {
                nodes[child].position = p.position;
                nodes[child].measured_size = p.size;
            }
        }
    }

    // ── Intrinsic measurement: the strip's own arithmetic, never `measure` ──
    //
    // Same reason as the fixed row above: `measure` starts the indicator spring from
    // `constraints`-derived geometry and consumes the first-measurement flag, so the trait's default
    // (which runs `measure` with the queried axis unbounded) turns an intrinsic query into state.
    // The strip is a horizontal scroll of natural-width tabs, so both folds repeat the measure's own
    // first pass (`TabRow.kt:582-603`): every tab asked at `Constraints.Infinity`, heights folded by
    // max, widths summed with the minimum touch-target width this row forces (`min_tab_width`).

    fn min_intrinsic_width(
        &self,
        ctx: &mut IntrinsicCtx<'_>,
        children: &[usize],
        _height: f32,
    ) -> f32 {
        self.strip_intrinsic_width(ctx, children)
    }

    fn max_intrinsic_width(
        &self,
        ctx: &mut IntrinsicCtx<'_>,
        children: &[usize],
        _height: f32,
    ) -> f32 {
        self.strip_intrinsic_width(ctx, children)
    }

    fn min_intrinsic_height(
        &self,
        ctx: &mut IntrinsicCtx<'_>,
        children: &[usize],
        _width: f32,
    ) -> f32 {
        strip_intrinsic_height(ctx, children)
    }

    fn max_intrinsic_height(
        &self,
        ctx: &mut IntrinsicCtx<'_>,
        children: &[usize],
        _width: f32,
    ) -> f32 {
        strip_intrinsic_height(ctx, children)
    }
}

impl ScrollableTabRowLayoutPolicy {
    /// The strip's natural width: the tabs side by side at their natural widths, each forced up to
    /// the row's minimum touch-target width, plus the row's edge padding — the `layout_width` its
    /// measure computes.
    pub(crate) fn strip_intrinsic_width(
        &self,
        ctx: &mut IntrinsicCtx<'_>,
        children: &[usize],
    ) -> f32 {
        let tab_count = tab_count_of(children);
        if tab_count == 0 {
            return 0.0;
        }
        let tabs: f32 = (0..tab_count)
            .map(|i| {
                ctx.child_intrinsic(children[i], IntrinsicQuery::MaxWidth, f32::MAX)
                    .max(self.min_tab_width)
            })
            .sum();
        2.0 * self.edge_padding + tabs
    }

    /// ScrollableTabData: selection change → centering scroll (aligned with Compose calculateTabOffset).
    ///
    /// Extracted from `measure` because a caller-supplied indicator takes the same early-return path
    /// and must still get this: the selected tab is centred whether or not the caller draws the bar.
    pub(crate) fn scroll_selected_into_view(
        &self,
        positions: &[TabPosition],
        layout_width: f32,
        is_rtl: bool,
    ) {
        let sel = self.selected_tab_index as i32;
        // ⚠ First-frame delay: when policy.measure runs, the scroll container's fling_limit has not been written back yet
        // (measure_node writes fling_limit only AFTER policy.measure, node.rs:1535-1551),
        // on the first frame max_value=0 → available=0 → target is always 0 → no centering. So the first frame only
        // marks layout_seen (notify → next frame re-measure) without consuming last_selected; on the second frame,
        // once fling_limit is ready, the centering scroll is triggered.
        if !self.layout_seen.get() {
            self.layout_seen.set(true);
        } else if self.last_selected.load(Ordering::Relaxed) != sel {
            self.last_selected.store(sel, Ordering::Relaxed);
            if let Some(pos) = positions.get(self.selected_tab_index) {
                // Visible width = total content width - max scroll amount (fling_limit is written back by the scroll container's layout)
                let total_w = layout_width;
                let max_value = self.scroll_state.fling_limit.get().max(0.0);
                let visible = (total_w - max_value).max(0.0);
                // Centering: align the tab center with the viewport center, clamped to [0, availableSpace]
                let scroller_center = visible / 2.0;
                let centered = pos.left - (scroller_center - pos.width / 2.0);
                let available = (total_w - visible).max(0.0);
                // ⚠ RTL: the container is marked scroll_reverse — the render translation mirrors (offset 0 = content end),
                // so the target must mirror around available: offset_rtl = available - offset_ltr
                let target = if is_rtl {
                    (available - centered).clamp(0.0, available)
                } else {
                    centered.clamp(0.0, available)
                };
                let spec = indicator_spring();
                self.scroll_state.animate_scroll_to(target, max_value, spec);
            }
        }
    }
}

// ── Tests ──
