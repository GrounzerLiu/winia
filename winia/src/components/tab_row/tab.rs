use super::*;

// ── Tab component ──

/// Material 3 Tab (aligned with the general version of Compose `Tab.kt`).
///
/// Usage:
/// ```ignore
/// Tab::new(selected, || { on_click() })
///     .text("Label")
///     .icon(|| Icon::new(icon_source).size(24.0).build(ctx))
///     .build(ctx);
/// ```
///
/// Or custom content:
/// ```ignore
/// Tab::new(selected, || { on_click() })
///     .content(|ctx| { Text::new("Tab").build(ctx); })
///     .build(ctx);
/// ```
pub struct Tab {
    pub(crate) selected: bool,
    pub(crate) on_click: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    pub(crate) text: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    pub(crate) icon: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    pub(crate) content: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    pub(crate) enabled: bool,
    pub(crate) selected_content_color: Option<Color>,
    pub(crate) unselected_content_color: Option<Color>,
    /// LeadingIconTab mode: icon left + text right (horizontal layout, `SmallTabHeight`)
    pub(crate) leading: bool,
    /// External interaction source injection (created internally by default)
    pub(crate) interaction_source: Option<crate::input::interaction::MutableInteractionSource>,
    pub(crate) modifier: Modifier,
}

impl Tab {
    pub fn new(selected: bool, on_click: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            selected,
            on_click: Some(std::sync::Arc::new(on_click)),
            text: None,
            icon: None,
            content: None,
            enabled: true,
            selected_content_color: None,
            unselected_content_color: None,
            leading: false,
            interaction_source: None,
            modifier: Modifier::new(),
        }
    }

    /// Switch to LeadingIconTab mode (icon left + text right, horizontal layout `SmallTabHeight`).
    pub fn leading_icon(mut self) -> Self {
        self.leading = true;
        self
    }

    /// Inject an external interaction source (created internally by default), used to observe pressed/hover/focus state externally.
    pub fn interaction_source(
        mut self,
        source: crate::input::interaction::MutableInteractionSource,
    ) -> Self {
        self.interaction_source = Some(source);
        self
    }

    pub fn text(mut self, content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.text = Some(Box::new(content));
        self
    }
    pub fn icon(mut self, content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.icon = Some(Box::new(content));
        self
    }
    /// Custom content (replaces the `text`/`icon` slots)
    pub fn content(
        mut self,
        content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        self.content = Some(Box::new(content));
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn selected_content_color(mut self, color: Color) -> Self {
        self.selected_content_color = Some(color);
        self
    }
    pub fn unselected_content_color(mut self, color: Color) -> Self {
        self.unselected_content_color = Some(color);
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
        ctx.changed(&self.selected_content_color);
        ctx.changed(&self.unselected_content_color);

        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let direction = self
            .modifier
            .get_layout_direction()
            .unwrap_or(crate::layout::direction::current());
        ctx.changed(&direction);
        let selected = self.selected;
        let enabled = self.enabled;

        // Colors: default to contentColor (`LocalContentColor.current`)
        let content_color = WiniaTheme::content_color();
        let sel_color = self.selected_content_color.unwrap_or(content_color);
        let unsel_color = self
            .unselected_content_color
            .unwrap_or_else(|| TabRowDefaults::unselected_content_color(&theme));

        // The content colour, animated per Compose's `TabTransition` — see `tab_colour_spec` for the
        // reference and why the direction decides the spec. The remembered `was_selected` is what says
        // which side of that transition this frame is on.
        let was_selected = ctx.remember(|| selected);
        let arriving = selected && !was_selected.peek();
        was_selected.set(selected);
        let color_spec = crate::animation::AnimationSpec::Spring(tab_colour_spec(arriving));
        let color_anim =
            ctx.animate_color_as_state(if selected { sel_color } else { unsel_color }, color_spec);

        let has_text = self.text.is_some();
        let has_icon = self.icon.is_some();
        let has_content = self.content.is_some();
        let leading = self.leading;

        // Click interaction: prefer an externally injected interaction source (must be created
        // by the caller via `remember` — same semantics as Compose's `interactionSource`); created internally by default
        let interaction = match self.interaction_source.clone() {
            Some(src) => src,
            None => ctx
                .remember(crate::input::interaction::MutableInteractionSource::new)
                .get(),
        };
        let callback = self.on_click.clone();

        let mut item_modifier = Modifier::new();
        if enabled && let Some(cb) = callback {
            item_modifier = item_modifier.clickable_with_source(&interaction, move || cb());
        }
        // Full-node ripple (bounded, using the selected colour)
        let ripple_modifier = if enabled {
            Modifier::new().ripple_with_shape(&interaction, sel_color, true, Shape::Rectangle)
        } else {
            Modifier::new()
        };
        item_modifier = item_modifier.semantics(
            crate::semantics::SemanticsConfig::new()
                .role(crate::semantics::SemanticsRole::Tab)
                .merge_descendants(true)
                .state(
                    crate::semantics::SemanticsState::new()
                        .selected(self.selected)
                        .enabled(enabled),
                ),
        );
        let item_modifier = item_modifier.then(self.modifier);

        // Custom content variant: wrap click + ripple directly (colour animation handled by the user's content)
        if has_content {
            let content = self.content.unwrap();
            match ctx.start_restartable_group(
                key,
                item_modifier,
                crate::layout::BoxLayout::new().alignment(crate::layout::Alignment::Center),
            ) {
                GroupStatus::Skip => {}
                GroupStatus::Enter => {
                    content(ctx);
                    // ripple leaf (`fill_max_size` guarantees full-size coverage — BoxLayout
                    // Center measures children with loose constraints; without a size it collapses to 0×0)
                    let ripple_key = ctx.next_key();
                    ctx.start_leaf(ripple_key, ripple_modifier.fill_max_size());
                    ctx.end_node();
                }
            }
            ctx.end_restartable_group();
            return;
        }

        // Dynamic colour tint (peek at render time with zero recomposition; layout_deps registered
        // by TabLayoutPolicy.measure reading `color_anim.get()` — animation frames re-measure the Tab node → redraw → the new colour applies)
        let tint_for_icon = color_anim.clone();
        let icon_tint_modifier =
            Modifier::new().graphics_layer(move || crate::graphics::GraphicsLayerParams {
                color_filter: Some(crate::graphics::ColorFilter::Tint {
                    color: tint_for_icon.peek(),
                    blend_mode: crate::graphics::BlendMode::SrcIn,
                }),
                ..crate::graphics::GraphicsLayerParams::default()
            });
        let tint_for_text = color_anim.clone();
        let text_tint_modifier =
            Modifier::new().graphics_layer(move || crate::graphics::GraphicsLayerParams {
                color_filter: Some(crate::graphics::ColorFilter::Tint {
                    color: tint_for_text.peek(),
                    blend_mode: crate::graphics::BlendMode::SrcIn,
                }),
                ..crate::graphics::GraphicsLayerParams::default()
            });

        // Default text/icon variant: TabLayoutPolicy
        let policy = TabLayoutPolicy {
            has_text,
            has_icon,
            leading,
            direction,
            color_anim: color_anim.clone(),
        };

        match ctx.start_restartable_group(key, item_modifier, policy) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // 1) icon (if present) — tinted via Tint, no need to re-inject with `with_content_color`
                if let Some(icon) = self.icon {
                    let icon_key = ctx.next_key();
                    match ctx.start_restartable_group(
                        icon_key,
                        icon_tint_modifier,
                        crate::layout::BoxLayout::new().alignment(crate::layout::Alignment::Center),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            icon(ctx);
                        }
                    }
                    ctx.end_restartable_group();
                }
                // 2) text (if present) — horizontal 16dp padding when not leading; omitted in
                // leading mode (spacing precisely controlled by `LEADING_ICON_TEXT_SPACING` —
                // adding it would stretch the icon-text gap to 8+16). Colour driven uniformly by the tint
                if let Some(text) = self.text {
                    let text_key = ctx.next_key();
                    let style = TabRowDefaults::label_text_style();
                    let mut text_modifier = Modifier::new().then(text_tint_modifier);
                    if !leading {
                        text_modifier = text_modifier.padding_horizontal(HORIZONTAL_TEXT_PADDING);
                    }
                    match ctx.start_restartable_group(
                        text_key,
                        text_modifier,
                        crate::layout::BoxLayout::new().alignment(crate::layout::Alignment::Center),
                    ) {
                        GroupStatus::Skip => {}
                        GroupStatus::Enter => {
                            crate::components::text::ProvideTextStyle(style, ctx, text);
                        }
                    }
                    ctx.end_restartable_group();
                }
                // 3) ripple leaf (full size, bounded)
                let ripple_key = ctx.next_key();
                ctx.start_leaf(ripple_key, ripple_modifier);
                ctx.end_node();
            }
        }
        ctx.end_restartable_group();
    }
}

// ── TabLayoutPolicy ──

/// Tab internal layout: modelled on Compose `TabBaselineLayout`.
/// children = [icon?, text?, ripple].
///
/// Simplified baseline:
/// - text-only / icon-only ⇒ vertically centered
/// - text + icon ⇒ vertically centered arrangement (icon on top, text below, centered)
///   (deviation: Compose uses FirstBaseline/LastBaseline for precise offsets)
#[derive(Debug)]
struct TabLayoutPolicy {
    pub(crate) has_text: bool,
    pub(crate) has_icon: bool,
    /// LeadingIconTab mode: icon left + text right
    pub(crate) leading: bool,
    /// Layout direction (mirrors the leading arrangement in RTL)
    pub(crate) direction: LayoutDirection,
    /// Colour animation State — `get()` at the start of measure registers layout_dep;
    /// animation frames re-measure the Tab node → triggers redraw → graphics_layer color_filter peeks the new colour
    pub(crate) color_anim: State<crate::graphics::Color>,
}

impl MeasurePolicy for TabLayoutPolicy {
    fn measure(
        &self,
        nodes: &mut Vec<LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        constraints: Constraints,
    ) -> (Size, Vec<Placement>) {
        // ⚠ Must read the colour animation State first — ACTIVE_SLOT_KEY still points to this node
        // (the Tab, set on entering measure_node); the key is rewritten after recursively measuring
        // children. Registering layout_dep → animation frames re-measure only this node (no recomposition) → redraw → tint peeks the new colour.
        self.color_anim.get();
        let n = children.len();
        // Identify content children: everything except the ripple (the last one)
        let content_children = &children[..n - 1];
        let has_icon = self.has_icon;
        let has_text = self.has_text;
        let leading = self.leading;

        // ⚠ Measure content with loose constraints: TabRow passes tight (equal-split width × row
        // height); measuring slots directly with tight constraints stretches each icon/text slot
        // to the row height (e.g. 72), doubling the content_height sum → tab_height overflow
        // (72+72+20=164), the ripple covers extra area and icon/text spacing is distorted. Loose constraints get the natural content size, then clamp back to incoming.
        let loose = Constraints::new(0.0, constraints.max_width, 0.0, f32::MAX);
        let mut content_sizes = Vec::with_capacity(content_children.len());
        for &child in content_children {
            let (size, _) = measure_node(nodes, policies, child, loose);
            content_sizes.push(size);
        }

        // Natural size
        let tab_width_natural = if leading && content_sizes.len() >= 2 {
            // LeadingIconTab: icon + 8dp + text horizontally — natural width = sum of the three
            content_sizes.iter().map(|s| s.width).sum::<f32>() + LEADING_ICON_TEXT_SPACING
        } else {
            content_sizes.iter().map(|s| s.width).fold(0.0f32, f32::max)
        };
        let spec_height = if leading {
            SMALL_TAB_HEIGHT
        } else if has_icon && has_text {
            LARGE_TAB_HEIGHT
        } else {
            SMALL_TAB_HEIGHT
        };
        let content_height: f32 = if leading {
            // leading takes the max vertically (horizontal layout does not stack heights)
            content_sizes
                .iter()
                .map(|s| s.height)
                .fold(0.0f32, f32::max)
        } else {
            content_sizes.iter().map(|s| s.height).sum()
        };
        let tab_height_natural = if leading {
            spec_height.max(content_height)
        } else {
            spec_height.max(content_height + ICON_TEXT_SPACING)
        };

        // Clamp to incoming constraints: TabRow passes tight (tabWidth × rowHeight) — the
        // tab must fill its allocated slot (the ripple covers the whole tab area, aligning with
        // Compose selectable + fillMaxWidth); keep the natural size when parent constraints are loose.
        let tab_width = tab_width_natural.clamp(constraints.min_width, constraints.max_width);
        let tab_height = tab_height_natural.clamp(constraints.min_height, constraints.max_height);

        // Layout
        let mut placements = Vec::with_capacity(n);

        if leading && has_icon && has_text && content_sizes.len() >= 2 {
            // LeadingIconTab: icon left + 8dp + text right, the whole group centered horizontally and vertically
            // ⚠ RTL mirror: icon moves right, text moves left (a Compose Row automatically
            // mirrors child order in RTL — the physical arrangement is reversed)
            let icon_size = content_sizes[0];
            let text_size = content_sizes[1];
            let total_w = icon_size.width + LEADING_ICON_TEXT_SPACING + text_size.width;
            let start_x = (tab_width - total_w) / 2.0;
            let icon_y = (tab_height - icon_size.height) / 2.0;
            let text_y = (tab_height - text_size.height) / 2.0;
            let is_rtl = self.direction == LayoutDirection::Rtl;
            let icon_x = if is_rtl {
                start_x + text_size.width + LEADING_ICON_TEXT_SPACING
            } else {
                start_x
            };
            let text_x = if is_rtl {
                start_x
            } else {
                start_x + icon_size.width + LEADING_ICON_TEXT_SPACING
            };
            placements.push(Placement {
                size: icon_size,
                position: Offset::new(icon_x, icon_y),
            });
            placements.push(Placement {
                size: text_size,
                position: Offset::new(text_x, text_y),
            });
        } else if has_icon && has_text && content_sizes.len() >= 2 {
            // text+icon: icon on top, text below, vertically centered, both horizontally centered
            let icon_size = content_sizes[0];
            let text_size = content_sizes[1];
            let total_h = icon_size.height + text_size.height;
            let start_y = (tab_height - total_h) / 2.0;
            placements.push(Placement {
                size: icon_size,
                position: Offset::new((tab_width - icon_size.width) / 2.0, start_y),
            });
            placements.push(Placement {
                size: text_size,
                position: Offset::new(
                    (tab_width - text_size.width) / 2.0,
                    start_y + icon_size.height,
                ),
            });
        } else if has_icon || has_text {
            // Single element: horizontally + vertically centered
            for &size in content_sizes.iter() {
                let y = (tab_height - size.height) / 2.0;
                placements.push(Placement {
                    size,
                    position: Offset::new((tab_width - size.width) / 2.0, y),
                });
            }
        } else {
            for &size in content_sizes.iter() {
                placements.push(Placement {
                    size,
                    position: Offset::new(0.0, 0.0),
                });
            }
        }

        // ripple leaf: full-size coverage (fills the entire tab slot)
        placements.push(Placement {
            size: Size::new(tab_width, tab_height),
            position: Offset::new(0.0, 0.0),
        });

        (Size::new(tab_width, tab_height), placements)
    }

    fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], placements: &[Placement]) {
        for (index, &child) in children.iter().enumerate() {
            if let Some(p) = placements.get(index) {
                nodes[child].position = p.position;
                nodes[child].measured_size = p.size;
            }
        }
    }
}
