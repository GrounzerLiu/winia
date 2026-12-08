use super::*;

// ── NavigationRailItem ──

pub struct NavigationRailItem {
    pub(crate) selected: bool,
    pub(crate) on_click: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) icon: Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>,
    pub(crate) label: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,

    pub(crate) enabled: bool,
    pub(crate) always_show_label: bool,
    pub(crate) colors: Option<NavigationRailItemColors>,
    pub(crate) interaction_source: Option<MutableInteractionSource>,
    pub(crate) modifier: Modifier,
}

impl NavigationRailItem {
    pub fn new(selected: bool, icon: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        Self {
            selected,
            on_click: None,
            icon: Box::new(icon),
            label: None,
            enabled: true,
            always_show_label: true,
            colors: None,
            interaction_source: None,
            modifier: Modifier::new(),
        }
    }

    pub fn on_click(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_click = Some(Arc::new(callback));
        self
    }

    pub fn label(mut self, content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.label = Some(Box::new(content));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn always_show_label(mut self, always: bool) -> Self {
        self.always_show_label = always;
        self
    }

    pub fn colors(mut self, colors: NavigationRailItemColors) -> Self {
        self.colors = Some(colors);
        self
    }

    pub fn interaction_source(mut self, source: MutableInteractionSource) -> Self {
        self.interaction_source = Some(source);
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.selected);
        ctx.changed(&self.enabled);
        ctx.changed(&self.always_show_label);
        ctx.changed(&self.colors);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let colors = self.colors.unwrap_or_else(|| rail_item_colors(&theme));
        let selected = self.selected;
        let enabled = self.enabled;
        let has_label = self.label.is_some();

        // Dual progress animations (same as the navigation bar)
        let alpha_progress =
            ctx.animate_float_as_state(if selected { 1.0 } else { 0.0 }, rail_alpha_spec());
        let size_progress =
            ctx.animate_float_as_state(if selected { 1.0 } else { 0.0 }, rail_item_size_spec());

        let icon_color = colors.icon_color(selected, enabled);
        let label_color = colors.text_color(selected, enabled);
        let ripple_color = icon_color;

        let interaction = self
            .interaction_source
            .clone()
            .unwrap_or_else(|| ctx.remember(MutableInteractionSource::new).get());

        // Colored pill background: color x `alphaProgress` — `peek` at draw time registers no dependency
        let indicator_color = colors.indicator;
        let indicator_alpha = alpha_progress.clone();
        let indicator_modifier = Modifier::new().background(
            move || with_alpha_factor(indicator_color, indicator_alpha.peek()),
            Shape::Pill,
        );
        // Ripple state-layer carrier — separate node, constant full size (does not collapse when unselected)
        let ripple_modifier = if enabled {
            Modifier::new().ripple_with_shape(&interaction, ripple_color, true, Shape::Pill)
        } else {
            Modifier::new()
        };

        // Label wrapper layer: when `alwaysShowLabel=false`, alpha follows `alphaProgress`
        let label_alpha_state = alpha_progress.clone();
        let label_slot_modifier = if has_label && !self.always_show_label {
            Modifier::new().graphics_layer(move || GraphicsLayerParams {
                alpha: label_alpha_state.peek(),
                ..GraphicsLayerParams::default()
            })
        } else {
            Modifier::new()
        };

        let policy = NavigationRailItemLayoutPolicy {
            size_progress: size_progress.clone(),
            always_show_label: self.always_show_label,
            has_label,
        };

        // Item: min width 80 (`NarrowContainerWidth`); androidx `defaultMinSize(minHeight=ItemHeight)`
        // is expressed by `min_h` in the policy (56 baseline)
        let mut item_modifier = Modifier::new().min_width(NAVIGATION_RAIL_WIDTH);
        if enabled && let Some(callback) = self.on_click.clone() {
            item_modifier = item_modifier.clickable_with_source(&interaction, move || callback());
        }
        let item_modifier = item_modifier.then(self.modifier);

        match ctx.start_restartable_group(key, item_modifier, policy) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // Child node order = [indicator, icon, label?, ripple] — ripple placed last
                // (topmost in z order, matching the androidx `placeRelative` order)
                // 1) Colored indicator pill (width expands with the `sizeProgress` animation)
                let ind_key = ctx.next_key();
                ctx.start_leaf(ind_key, indicator_modifier);
                ctx.end_node();
                // 2) Icon (content color injected)
                let icon = self.icon;
                wrap_slot(ctx, Modifier::new(), |ctx| {
                    WiniaTheme::with_content_color(icon_color, ctx, icon);
                });
                // 3) Label (`LabelMedium` + text color)
                if let Some(label) = self.label {
                    wrap_slot(ctx, label_slot_modifier, |ctx| {
                        let mut style =
                            crate::components::navigation_bar::NavigationBarDefaults::label_style();
                        style.color = Some(label_color);
                        crate::components::text::ProvideTextStyle(style, ctx, label);
                    });
                }
                // 4) Indicator ripple (constant full-size leaf — hover/pressed state-layer carrier)
                let ripple_key = ctx.next_key();
                ctx.start_leaf(ripple_key, ripple_modifier);
                ctx.end_node();
            }
        }
        ctx.set_current_node_focus_color(theme.primary);
        ctx.end_restartable_group();
    }
}

/// Single-child wrapper (each logical slot contributes exactly one arena child — stable indices).
pub(crate) fn wrap_slot(
    ctx: &mut ComposeCtx,
    modifier: Modifier,
    content: impl FnOnce(&mut ComposeCtx),
) {
    let key = ctx.next_key();
    match ctx.start_restartable_group(key, modifier, BoxLayout::new().alignment(Alignment::Center))
    {
        GroupStatus::Skip => {}
        GroupStatus::Enter => content(ctx),
    }
    ctx.end_restartable_group();
}

/// Item layout: replicates the `placeLabelAndIcon` / `placeIcon` math of
/// androidx `NavigationRailItemLayout`.
///
/// Differences from the navigation bar policy:
/// - Height baseline 56dp (not 80)
/// - Indicator vertical padding branches on `has_label` (4 vs 16 — a circular pill without a label)
/// - Without a label, takes the fully centered `placeIcon` path
///
/// Child index convention: `children[0]` = colored indicator pill,
/// `children[1]` = icon, `children[2]` = label (present only when there is a label),
/// the last child = indicator ripple (constant full size, topmost in z order).
#[derive(Debug)]
struct NavigationRailItemLayoutPolicy {
    pub(crate) size_progress: State<f32>,
    pub(crate) always_show_label: bool,
    pub(crate) has_label: bool,
}

impl MeasurePolicy for NavigationRailItemLayoutPolicy {
    fn measure(
        &self,
        nodes: &mut Vec<LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        constraints: Constraints,
    ) -> (Size, Vec<Placement>) {
        // Read the progress first (registers `layout_deps` on this node)
        let size_p = self.size_progress.get().max(0.0);

        let min_h = NAVIGATION_RAIL_ITEM_HEIGHT.max(constraints.min_height);
        let loose = constraints.loosen();

        // Measure the icon first (loose)
        let (icon_size, _) = measure_node(nodes, policies, children[1], loose);

        let total_indicator_w = icon_size.width + INDICATOR_H_PADDING * 2.0;
        let animated_indicator_w = total_indicator_w * size_p;
        // Vertical padding branches on label presence (androidx `IndicatorVerticalPaddingWithLabel/NoLabel`)
        let indicator_v_padding = if self.has_label {
            INDICATOR_V_PADDING_WITH_LABEL
        } else {
            INDICATOR_V_PADDING_NO_LABEL
        };
        let indicator_h = icon_size.height + indicator_v_padding * 2.0;
        // Ripple: constant full size (`Constraints.fixed(totalW, h)`)
        let ripple_idx = children.len() - 1;
        let (ripple_size, _) = measure_node(
            nodes,
            policies,
            children[ripple_idx],
            Constraints::new(
                total_indicator_w,
                total_indicator_w,
                indicator_h,
                indicator_h,
            ),
        );
        // Colored indicator tight (`animatedW` x `indicatorH`)
        let (indicator_size, _) = measure_node(
            nodes,
            policies,
            children[0],
            Constraints::new(
                animated_indicator_w,
                animated_indicator_w,
                indicator_h,
                indicator_h,
            ),
        );

        let label_size = if self.has_label {
            let (size, _) = measure_node(nodes, policies, children[2], loose);
            Some(size)
        } else {
            None
        };

        // Container width: wrap content, at least the rail width 80 (androidx `widthIn(min=80)`,
        // the item does not fill horizontally — per the M3 spec the visual pill is centered in the rail)
        let container_w = if constraints.max_width < f32::MAX {
            let content_w = icon_size
                .width
                .max(total_indicator_w)
                .max(label_size.as_ref().map(|l| l.width).unwrap_or(0.0));
            content_w
                .max(NAVIGATION_RAIL_WIDTH)
                .min(constraints.max_width)
        } else {
            icon_size.width.max(total_indicator_w)
        };
        let max_h = if constraints.max_height < f32::MAX {
            constraints.max_height
        } else {
            f32::MAX
        };

        let (height, selected_icon_y, unselected_icon_y, label_y) = if let Some(label) = &label_size
        {
            // `placeLabelAndIcon`:
            // `contentHeight = iconH + VPadWithLabel + ItemVerticalPadding + labelH`
            let content_h = icon_size.height
                + INDICATOR_V_PADDING_WITH_LABEL
                + ITEM_ICON_LABEL_GAP
                + label.height;
            let v_pad = ((min_h - content_h) / 2.0).max(INDICATOR_V_PADDING_WITH_LABEL);
            let height = (content_h + v_pad * 2.0).min(max_h);
            let selected_icon_y = v_pad;
            let unselected_icon_y = if self.always_show_label {
                selected_icon_y
            } else {
                (height - icon_size.height) / 2.0
            };
            let label_y = selected_icon_y
                + icon_size.height
                + INDICATOR_V_PADDING_WITH_LABEL
                + ITEM_ICON_LABEL_GAP;
            (height, selected_icon_y, unselected_icon_y, label_y)
        } else {
            // `placeIcon`: everything vertically centered within `constrain(ItemHeight=56)`
            let height = min_h.min(max_h);
            let center_y = (height - icon_size.height) / 2.0;
            (height, center_y, center_y, 0.0)
        };

        // Position interpolation: `offset = iconDistance x (1 - progress)`
        let offset = (unselected_icon_y - selected_icon_y) * (1.0 - size_p);
        let indicator_y = selected_icon_y - INDICATOR_V_PADDING_WITH_LABEL + offset;

        let mut placements = Vec::with_capacity(children.len());
        placements.push(Placement {
            size: indicator_size,
            position: Offset::new((container_w - indicator_size.width) / 2.0, indicator_y),
        });
        placements.push(Placement {
            size: icon_size,
            position: Offset::new(
                (container_w - icon_size.width) / 2.0,
                selected_icon_y + offset,
            ),
        });
        if let Some(label) = label_size {
            placements.push(Placement {
                size: label,
                position: Offset::new((container_w - label.width) / 2.0, label_y + offset),
            });
        }
        // Ripple: constant full size, follows the animated indicator position, topmost in z order
        placements.push(Placement {
            size: ripple_size,
            position: Offset::new((container_w - ripple_size.width) / 2.0, indicator_y),
        });

        (Size::new(container_w, height), placements)
    }

    fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], placements: &[Placement]) {
        for (index, &child) in children.iter().enumerate() {
            nodes[child].position = placements[index].position;
            nodes[child].measured_size = placements[index].size;
        }
    }
}
