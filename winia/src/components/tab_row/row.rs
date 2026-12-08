use super::*;

// ── TabRow ──

/// Fixed (evenly divided) TabRow, modeled on Material 3 PrimaryTabRow / SecondaryTabRow.
///
/// Usage:
/// ```ignore
/// TabRow::new(selected_index, |ctx| {
///     Tab::new(true, || {}).text("Tab 1").build(ctx);
///     Tab::new(false, || {}).text("Tab 2").build(ctx);
/// }).build(ctx);
/// ```
///
/// When `follow_content_size` = true, the indicator width follows the content (Primary style);
/// when false, the indicator width = the full tab width (Secondary style).
pub struct TabRow {
    pub(crate) selected_tab_index: usize,
    pub(crate) content: Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>,
    pub(crate) modifier: Modifier,
    pub(crate) container_color: Option<Color>,
    pub(crate) content_color: Option<Color>,
    pub(crate) follow_content_size: bool,
    pub(crate) divider_color: Option<Color>,
    pub(crate) indicator_color: Option<Color>,
    pub(crate) indicator_shape: Option<Shape>,
    /// A caller-supplied indicator (Compose's `indicator` slot). Composed DURING measurement with the
    /// positions this row just computed, which is the only place they exist — see `TabIndicatorScope`.
    /// `Fn` behind an `Arc`, not `FnOnce`: every measurement runs it (a later frame measures again),
    /// the same shape `BoxWithConstraints`' content has.
    pub(crate) indicator_slot:
        Option<std::sync::Arc<dyn Fn(&mut ComposeCtx, TabIndicatorScope) + Send + Sync>>,
}

/// What a custom indicator gets to know: where every tab ended up, and which one is selected.
///
/// Compose's `TabRow` hands its indicator a `TabIndicatorScope` with a `tabPositions` list, and those
/// positions only exist once the row has been measured — which is why the indicator is composed inside
/// measurement (`layout::subcompose`) instead of by the caller during composition.
#[derive(Debug, Clone)]
pub struct TabIndicatorScope {
    pub(crate) positions: Vec<TabPosition>,
    pub(crate) selected_index: usize,
}

impl TabIndicatorScope {
    /// Every tab's position, in tab order.
    pub fn tab_positions(&self) -> &[TabPosition] {
        &self.positions
    }

    /// The selected tab's index, clamped into range.
    pub fn selected_index(&self) -> usize {
        self.selected_index
            .min(self.positions.len().saturating_sub(1))
    }

    /// The selected tab's position, if there is a tab at all.
    pub fn selected_position(&self) -> Option<&TabPosition> {
        self.positions.get(self.selected_index())
    }
}

impl TabRow {
    /// Creates a fixed TabRow.
    ///
    /// The `content` closure should call `Tab::build` for each tab (each Tab produces one child node).
    /// TabRow internally appends two child nodes: divider and indicator.
    pub fn new(
        selected_tab_index: usize,
        content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        Self {
            selected_tab_index,
            content: Box::new(content),
            modifier: Modifier::new(),
            container_color: None,
            content_color: None,
            follow_content_size: true, // Primary by default
            divider_color: None,
            indicator_color: None,
            indicator_shape: None,
            indicator_slot: None,
        }
    }

    /// Supply the indicator yourself (Compose's `indicator` parameter).
    ///
    /// The closure runs DURING measurement, with the positions the row computed for this frame
    /// (`scope.tab_positions()`), so it can draw anything the positions allow — Compose's own
    /// `SecondaryIndicator`, a custom bar, a set of marks. It is composed into the row's layout, so
    /// whatever it emits is measured and painted with the row; returning nothing is allowed (an
    /// indicator that only draws, e.g. through `Modifier::draw`).
    ///
    /// Without this, the row's own indicator (a bar over the selected tab, animated) is what is drawn.
    pub fn indicator(
        mut self,
        indicator: impl Fn(&mut ComposeCtx, TabIndicatorScope) + Send + Sync + 'static,
    ) -> Self {
        self.indicator_slot = Some(std::sync::Arc::new(indicator));
        self
    }

    /// Switch to Secondary style (full-width rectangular indicator, content color OnSurface).
    pub fn secondary(mut self) -> Self {
        self.follow_content_size = false;
        self.indicator_shape = Some(Shape::Rectangle);
        self
    }

    /// Container background color (default Surface)
    pub fn container_color(mut self, color: Color) -> Self {
        self.container_color = Some(color);
        self
    }
    /// Content color (default Primary or OnSurface)
    pub fn content_color(mut self, color: Color) -> Self {
        self.content_color = Some(color);
        self
    }
    /// Divider color (default OutlineVariant)
    pub fn divider_color(mut self, color: Color) -> Self {
        self.divider_color = Some(color);
        self
    }
    /// Indicator color (default Primary)
    pub fn indicator_color(mut self, color: Color) -> Self {
        self.indicator_color = Some(color);
        self
    }
    /// Indicator shape (default RoundedRect(3) or Rectangle)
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

        // Animation state
        let offset_state = ctx.remember(|| 0.0f32);
        let width_state = ctx.remember(|| 0.0f32);
        // AtomicBool is not Clone — wrap it in Arc to share it through State
        let initialized = ctx
            .remember(|| std::sync::Arc::new(AtomicBool::new(false)))
            .get();
        // Arc<AtomicBool> is Clone, shared between policy and build

        let content = self.content;
        let policy = TabRowLayoutPolicy {
            selected_tab_index: self.selected_tab_index,
            follow_content_size: self.follow_content_size,
            offset_state: offset_state.clone(),
            width_state: width_state.clone(),
            initialized: initialized.clone(),
            direction,
            indicator_slot: self.indicator_slot,
        };

        // Root modifier: background color + user modifier
        let root_modifier = Modifier::new()
            .fill_max_width()
            .background(container_color, Shape::Rectangle)
            .then(self.modifier);

        match ctx.start_restartable_group(key, root_modifier, policy) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // Content color injection
                WiniaTheme::with_content_color(content_color, ctx, |ctx| {
                    content(ctx);
                });
                // Divider leaf
                let div_key = ctx.next_key();
                ctx.start_leaf(
                    div_key,
                    Modifier::new()
                        .fill_max_width()
                        .height(1.0)
                        .background(divider_color, Shape::Rectangle),
                );
                ctx.end_node();
                // Indicator leaf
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

// ── TabRowLayoutPolicy ──

/// TabRow layout: children = [tab0, tab1, ..., tabN-1, divider, indicator].
/// The last two child nodes are fixed as divider and indicator.
pub(crate) struct TabRowLayoutPolicy {
    pub(crate) selected_tab_index: usize,
    pub(crate) follow_content_size: bool,
    pub(crate) offset_state: State<f32>,
    pub(crate) width_state: State<f32>,
    pub(crate) initialized: std::sync::Arc<AtomicBool>,
    pub(crate) direction: LayoutDirection,
    /// The caller's indicator, when there is one: composed at measure time with the positions
    /// (see `TabRow::indicator`).
    pub(crate) indicator_slot:
        Option<std::sync::Arc<dyn Fn(&mut ComposeCtx, TabIndicatorScope) + Send + Sync>>,
}
