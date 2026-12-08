//! Material 3 NavigationBar / NavigationBarItem.
//!
//! Aligned with the androidx-main sources (compose/material3/NavigationBar.kt + NavigationItem.kt,
//! NavigationBarTokens v0_11_0 / NavigationBarVerticalItemTokens):
//!
//! - Container height 80dp (TallContainerHeight), surfaceContainer background, item horizontal spacing 8dp
//!   (NavigationBarItemHorizontalPadding); items split the width equally (RowScope.weight(1f) semantics)
//! - Selected indicator pill size derived from the icon: width = iconW + 2x16 (IndicatorHorizontalPadding =
//!   (ActiveIndicatorWidth 56 - IconSize 24)/2), height = iconH + 2x4 (IndicatorVerticalPadding
//!   = (ActiveIndicatorHeight 32 - IconSize 24)/2); CornerFull shape
//! - Color tokens: icon selected OnSecondaryContainer / unselected OnSurfaceVariant;
//!   label selected Secondary (v0_11_0 ItemActiveLabelTextColor — the older spec used
//!   OnSurface, aligned with the latest sources) / unselected OnSurfaceVariant; indicator SecondaryContainer;
//!   disabled = OnSurfaceVariant @ 38% (DisabledAlpha)
//! - Dual-progress animation (aligned with the separated alphaAnimationProgress/sizeAnimationProgress):
//!   sizeProgress (FastSpatial approximation — spring stiffness 400) drives the indicator width expansion and
//!   icon/label position interpolation; alphaProgress (DefaultEffects approximation — stiffness 200) drives
//!   the indicator opacity and the label fade in/out
//! - alwaysShowLabel=false: unselected shows only the icon vertically centered; when selected the icon moves up to the top position +
//!   the label appears (positions interpolated by sizeProgress, exactly reproducing the placeLabelAndIcon math)
//! - Ripple appears only in the indicator pill area (bounded Pill); the whole item is clickable
//! - Layout-phase progress reads go through two-stage dependencies (State::get in measure registers layout_deps) —
//!   each animation frame only re-measures without recomposition; background/opacity closures peek at draw time — zero recomposition, pure redraw
//!
//! # Horizontal item (NavigationItemIconPosition::Start, medium window)
//!
//! Aligned with androidx-main ShortNavigationBar.kt + NavigationItem.kt StartIconMeasurePolicy /
//! placeLabelAndStartIcon (NavigationBarHorizontalItemTokens): icon on the left, label on the right,
//! the indicator pill wraps the whole group horizontally — width = iconW + gap(4) + labelW + leading+trailing(2x16),
//! height = max(iconH, labelH) + 2x8 = ActiveIndicatorHeight 40; the content group is horizontally centered as a whole,
//! everything vertically centered; the label is always shown (alwaysShowLabel fade/position interpolation applies only to vertical mode);
//! without a label it degrades to the vertical mode's circular indicator (TopIconOrIconOnlyMeasurePolicy)

use crate::composable;
use crate::graphics::{Color, GraphicsLayerParams, Shape};
use crate::input::interaction::MutableInteractionSource;
use crate::layout::constraints::Constraints;
use crate::layout::node::{LayoutNode, MeasurePolicy, Placement, measure_node};
use crate::layout::{Alignment, BoxLayout, LayoutDirection};
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::runtime::state::State;
use crate::theme::WiniaTheme;
use crate::unit::{Offset, Size};
use std::sync::Arc;

// ── Token constants (androidx-main NavigationBarTokens / NavigationBarVerticalItemTokens /
//    NavigationBar.kt private constants) ──

/// Container height = NavigationBarTokens.TallContainerHeight
pub const NAVIGATION_BAR_HEIGHT: f32 = 80.0;
/// Item horizontal spacing = NavigationBarItemHorizontalPadding (Row spacedBy)
pub const NAVIGATION_BAR_ITEM_SPACING: f32 = 8.0;
/// Indicator base width = NavigationBarVerticalItemTokens.ActiveIndicatorWidth
pub const NAVIGATION_BAR_INDICATOR_WIDTH: f32 = 56.0;
/// Indicator height = NavigationBarVerticalItemTokens.ActiveIndicatorHeight
pub const NAVIGATION_BAR_INDICATOR_HEIGHT: f32 = 32.0;
/// Icon size = NavigationBarVerticalItemTokens.IconSize
pub const NAVIGATION_BAR_ICON_SIZE: f32 = 24.0;
/// (ActiveIndicatorWidth - IconSize) / 2 — horizontal padding from which the indicator width derives
const INDICATOR_HORIZONTAL_PADDING: f32 =
    (NAVIGATION_BAR_INDICATOR_WIDTH - NAVIGATION_BAR_ICON_SIZE) / 2.0;
/// (ActiveIndicatorHeight - IconSize) / 2 — vertical padding
const INDICATOR_VERTICAL_PADDING: f32 =
    (NAVIGATION_BAR_INDICATOR_HEIGHT - NAVIGATION_BAR_ICON_SIZE) / 2.0;
/// NavigationBarIndicatorToLabelPadding — indicator bottom to label top
const INDICATOR_TO_LABEL_PADDING: f32 = 4.0;
/// Material DisabledAlpha
const DISABLED_ALPHA: f32 = 0.38;
/// Minimum item width under unbounded constraints = iconW + 2xNavigationBarItemToIconMinimumPadding
const ITEM_TO_ICON_MINIMUM_PADDING: f32 = 44.0;

// ── Horizontal item tokens (androidx-main ShortNavigationBar.kt /
//    NavigationBarHorizontalItemTokens / StartIconMeasurePolicy) ──

/// Horizontal item indicator height = NavigationBarHorizontalItemTokens.ActiveIndicatorHeight
pub const NAVIGATION_BAR_H_INDICATOR_HEIGHT: f32 = 40.0;
/// (HorizontalActiveIndicatorHeight - IconSize) / 2 = 8 — horizontal indicator vertical padding
const H_INDICATOR_VERTICAL_PADDING: f32 =
    (NAVIGATION_BAR_H_INDICATOR_HEIGHT - NAVIGATION_BAR_ICON_SIZE) / 2.0;
/// Horizontal indicator horizontal padding = ActiveIndicatorLeadingSpace (x2 in measure = leading+trailing)
const H_INDICATOR_HORIZONTAL_PADDING: f32 = 16.0;
/// NavigationBarTokens.ItemActiveIndicatorIconLabelSpace — horizontal item icon-to-label spacing
const START_ICON_TO_LABEL_PADDING: f32 = 4.0;

/// Navigation item icon position (aligned with androidx NavigationItemIconPosition —
/// a unified concept shared by ShortNavigationBarItem / WideNavigationRailItem).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationItemIconPosition {
    /// Icon on top, label below (placeLabelAndIcon / placeIcon math; compact window)
    Top,
    /// Icon on the left, label on the right (placeLabelAndStartIcon math; the label is always shown,
    /// alwaysShowLabel position interpolation/fade applies only to Top mode; medium window)
    Start,
}

// ── Colors ──

/// Container colors (mirrors androidx NavigationBarColors — container token only).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavigationBarColors {
    pub container: Color,
}

impl NavigationBarColors {
    pub fn new(container: Color) -> Self {
        Self { container }
    }

    /// ContainerColor = ColorSchemeKeyTokens.SurfaceContainer
    pub fn from_theme(theme: &crate::theme::ThemeColors) -> Self {
        Self {
            container: theme.surface_container,
        }
    }
}

/// Mirrors androidx NavigationBarItemColors (a subset of NavigationItemColors).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavigationBarItemColors {
    pub selected_icon: Color,
    pub selected_label: Color,
    pub indicator: Color,
    pub unselected_icon: Color,
    pub unselected_label: Color,
    pub disabled_icon: Color,
    pub disabled_label: Color,
}

impl NavigationBarItemColors {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        selected_icon: Color,
        selected_label: Color,
        indicator: Color,
        unselected_icon: Color,
        unselected_label: Color,
        disabled_icon: Color,
        disabled_label: Color,
    ) -> Self {
        Self {
            selected_icon,
            selected_label,
            indicator,
            unselected_icon,
            unselected_label,
            disabled_icon,
            disabled_label,
        }
    }

    /// defaultNavigationBarItemColors (NavigationBar.kt ColorScheme extension):
    /// - selectedIcon = ItemActiveIconColor = OnSecondaryContainer
    /// - selectedLabel = ItemActiveLabelTextColor = Secondary（v0_11_0）
    /// - indicator = ItemActiveIndicatorColor = SecondaryContainer
    /// - unselectedIcon/Label = ItemInactive* = OnSurfaceVariant
    /// - disabled* = OnSurfaceVariant.copy(alpha = 0.38)
    pub fn from_theme(theme: &crate::theme::ThemeColors) -> Self {
        Self::new(
            theme.on_secondary_container,
            theme.secondary,
            theme.secondary_container,
            theme.on_surface_variant,
            theme.on_surface_variant,
            with_alpha_factor(theme.on_surface_variant, DISABLED_ALPHA),
            with_alpha_factor(theme.on_surface_variant, DISABLED_ALPHA),
        )
    }

    /// iconColor(selected, enabled) — aligned with NavigationBarItemColors::iconColor
    pub fn icon_color(&self, selected: bool, enabled: bool) -> Color {
        if !enabled {
            self.disabled_icon
        } else if selected {
            self.selected_icon
        } else {
            self.unselected_icon
        }
    }

    /// textColor(selected, enabled) — aligned with NavigationBarItemColors::textColor
    pub fn text_color(&self, selected: bool, enabled: bool) -> Color {
        if !enabled {
            self.disabled_label
        } else if selected {
            self.selected_label
        } else {
            self.unselected_label
        }
    }
}

pub struct NavigationBarDefaults;

impl NavigationBarDefaults {
    pub fn colors(theme: &crate::theme::ThemeColors) -> NavigationBarColors {
        NavigationBarColors::from_theme(theme)
    }

    pub fn item_colors(theme: &crate::theme::ThemeColors) -> NavigationBarItemColors {
        NavigationBarItemColors::from_theme(theme)
    }

    pub fn height() -> f32 {
        NAVIGATION_BAR_HEIGHT
    }

    /// LabelTextStyle = TypographyKeyTokens.LabelMedium
    pub fn label_style() -> crate::text::TextStyle {
        WiniaTheme::typography().label_medium
    }
}

fn with_alpha_factor(color: Color, factor: f32) -> Color {
    Color::from_argb(
        ((color.a as f32 * factor).round().min(255.0)) as u8,
        color.r,
        color.g,
        color.b,
    )
}

// ── Animation specs ──

/// An item's icon/label fade: M3 runs it on the `DefaultEffects` token
/// (`material3/NavigationBar.kt:264`: `animationSpec = MotionSchemeKeyTokens.DefaultEffects.value()`),
/// i.e. damping 1.0 / stiffness 1600 (`tokens/StandardMotionTokens.kt`:
/// `SpringDefaultEffectsDamping/Stiffness = 1.0f / 1600.0f`). winia used damping 1.0 / stiffness 200,
/// five times softer.
fn nav_alpha_spec() -> crate::animation::AnimationSpec {
    crate::animation::AnimationSpec::Spring(crate::animation::SpringSpec::effects_default())
}

/// The indicator pill's size: M3 runs it on the `FastSpatial` token
/// (`material3/NavigationBar.kt:270`), damping 0.9 / stiffness 1400
/// (`tokens/StandardMotionTokens.kt`: `SpringFastSpatialDamping/Stiffness`) — the 0.9 is why the pill
/// settles with a slight overshoot where winia's no-bouncy 400 settled flat.
fn nav_size_spec() -> crate::animation::AnimationSpec {
    crate::animation::AnimationSpec::Spring(crate::animation::SpringSpec::spatial_fast())
}

// ── NavigationBar container ──

pub struct NavigationBar {
    content: Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>,
    colors: Option<NavigationBarColors>,
    modifier: Modifier,
}

impl NavigationBar {
    pub fn new(content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        Self {
            content: Box::new(content),
            colors: None,
            modifier: Modifier::new(),
        }
    }

    pub fn colors(mut self, colors: NavigationBarColors) -> Self {
        self.colors = Some(colors);
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        ctx.changed(&self.colors);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let colors = self
            .colors
            .unwrap_or_else(|| NavigationBarDefaults::colors(&theme));
        let direction = self
            .modifier
            .get_layout_direction()
            .unwrap_or(crate::layout::direction::current());
        ctx.changed(&direction);
        let content = self.content;
        let policy = NavigationBarLayoutPolicy { direction };
        // Surface(surfaceContainer) + Row(fillMaxWidth, minHeight 80, spacedBy 8, CenterVertically)
        let root_modifier = Modifier::new()
            .fill_max_width()
            .height(NAVIGATION_BAR_HEIGHT)
            .background(colors.container, Shape::Rectangle)
            .then(self.modifier);
        match ctx.start_restartable_group(key, root_modifier, policy) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // Surface contentColor = contentColorFor(surfaceContainer) = onSurface
                WiniaTheme::with_content_color(theme.on_surface, ctx, content);
            }
        }
        ctx.end_restartable_group();
    }
}

/// Container layout: items split the width equally (weight(1f) semantics — tight main-axis constraints) + 8dp spacing + RTL mirroring.
#[derive(Debug)]
struct NavigationBarLayoutPolicy {
    direction: LayoutDirection,
}

impl MeasurePolicy for NavigationBarLayoutPolicy {
    fn measure(
        &self,
        nodes: &mut Vec<LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        c: Constraints,
    ) -> (Size, Vec<Placement>) {
        let width = c.max_width;
        let height = c.max_height.min(NAVIGATION_BAR_HEIGHT);
        let n = children.len();
        if n == 0 {
            return (Size::new(width, height), Vec::new());
        }
        let spacing_total = NAVIGATION_BAR_ITEM_SPACING * (n as f32 - 1.0);
        let item_w = ((width - spacing_total) / n as f32).max(0.0);
        let mut placements = Vec::with_capacity(n);
        let mut x = 0.0f32;
        for &child in children {
            // weight(1f): tight on the main axis; loose on the cross axis (the item's own minHeight 80 determines the height)
            let (size, _) = measure_node(
                nodes,
                policies,
                child,
                Constraints::new(item_w, item_w, 0.0, c.max_height),
            );
            let px = if self.direction == LayoutDirection::Ltr {
                x
            } else {
                width - x - item_w
            };
            placements.push(Placement {
                size,
                position: Offset::new(px, 0.0),
            });
            x += item_w + NAVIGATION_BAR_ITEM_SPACING;
        }
        (Size::new(width, height), placements)
    }

    fn place(&self, nodes: &mut Vec<LayoutNode>, children: &[usize], placements: &[Placement]) {
        for (index, &child) in children.iter().enumerate() {
            nodes[child].position = placements[index].position;
            nodes[child].measured_size = placements[index].size;
        }
    }
}

// ── NavigationBarItem ──

pub struct NavigationBarItem {
    selected: bool,
    on_click: Option<Arc<dyn Fn() + Send + Sync>>,
    icon: Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>,
    label: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    enabled: bool,
    always_show_label: bool,
    icon_position: NavigationItemIconPosition,
    colors: Option<NavigationBarItemColors>,
    interaction_source: Option<MutableInteractionSource>,
    modifier: Modifier,
}

impl NavigationBarItem {
    pub fn new(selected: bool, icon: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        Self {
            selected,
            on_click: None,
            icon: Box::new(icon),
            label: None,
            enabled: true,
            always_show_label: true,
            icon_position: NavigationItemIconPosition::Top,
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

    /// Icon position: Top (default, compact window) or Start (medium window, icon on the left).
    pub fn icon_position(mut self, position: NavigationItemIconPosition) -> Self {
        self.icon_position = position;
        self
    }

    pub fn colors(mut self, colors: NavigationBarItemColors) -> Self {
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
        ctx.changed(&self.icon_position);
        ctx.changed(&self.colors);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let colors = self
            .colors
            .unwrap_or_else(|| NavigationBarDefaults::item_colors(&theme));
        let selected = self.selected;
        let enabled = self.enabled;
        let has_label = self.label.is_some();
        // Horizontal mode always shows the label (M3 Expressive spec) — the alwaysShowLabel fade applies only to vertical mode
        let horizontal = self.icon_position == NavigationItemIconPosition::Start;

        // Dual-progress animation (alphaProgress / sizeProgress split — see module docs)
        let alpha_progress =
            ctx.animate_float_as_state(if selected { 1.0 } else { 0.0 }, nav_alpha_spec());
        let size_progress =
            ctx.animate_float_as_state(if selected { 1.0 } else { 0.0 }, nav_size_spec());

        let icon_color = colors.icon_color(selected, enabled);
        let label_color = colors.text_color(selected, enabled);
        // Ripple color follows the icon color (unselected onSurfaceVariant / selected onSecondaryContainer)
        let ripple_color = icon_color;

        let interaction = self
            .interaction_source
            .clone()
            .unwrap_or_else(|| ctx.remember(MutableInteractionSource::new).get());

        // Indicator background: color x alphaProgress — evaluated every frame at draw time (peek registers no dependency)
        let indicator_color = colors.indicator;
        let indicator_alpha = alpha_progress.clone();
        let indicator_modifier = Modifier::new().background(
            move || with_alpha_factor(indicator_color, indicator_alpha.peek()),
            Shape::Pill,
        );
        // Indicator ripple (state layer carrier) — **separate node, constant full size**: when unselected the colored
        // pill collapses to 0 width, but the hover/press state layer still needs to appear
        // as the full pill rectangle (aligned with androidx separating IndicatorRipple from Indicator)
        let ripple_modifier = if enabled {
            Modifier::new().ripple_with_shape(&interaction, ripple_color, true, Shape::Pill)
        } else {
            Modifier::new()
        };

        // Label wrapper layer: in vertical mode with alwaysShowLabel=false, opacity follows alphaProgress
        let label_alpha_state = alpha_progress.clone();
        let label_alpha_always = self.always_show_label || horizontal;
        let label_slot_modifier = if has_label && !label_alpha_always {
            Modifier::new().graphics_layer(move || GraphicsLayerParams {
                alpha: label_alpha_state.peek(),
                ..GraphicsLayerParams::default()
            })
        } else {
            Modifier::new()
        };

        let policy = NavigationBarItemLayoutPolicy {
            size_progress: size_progress.clone(),
            always_show_label: self.always_show_label,
            has_label,
            horizontal,
        };

        let mut item_modifier = Modifier::new();
        if enabled && let Some(callback) = self.on_click.clone() {
            item_modifier = item_modifier.clickable_with_source(&interaction, move || callback());
        }
        let item_modifier = item_modifier.then(self.modifier);

        match ctx.start_restartable_group(key, item_modifier, policy) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // Child order = [indicator, icon, label?, ripple] — the ripple is placed last
                // (topmost in z order, aligned with the androidx placeRelative order: the state layer covers
                // the colored pill and the content; hover has the state layer whether selected or not)
                // 1) Colored indicator pill (width expands with the sizeProgress animation)
                let ind_key = ctx.next_key();
                ctx.start_leaf(ind_key, indicator_modifier);
                ctx.end_node();
                // 2) Icon (content color injected — Icon Tint::Auto picks up the content color)
                let icon = self.icon;
                wrap_slot(ctx, Modifier::new(), |ctx| {
                    WiniaTheme::with_content_color(icon_color, ctx, icon);
                });
                // 3) Label (LabelMedium + text color)
                if let Some(label) = self.label {
                    wrap_slot(ctx, label_slot_modifier, |ctx| {
                        let mut style = NavigationBarDefaults::label_style();
                        style.color = Some(label_color);
                        crate::components::text::ProvideTextStyle(style, ctx, label);
                    });
                }
                // 4) Indicator ripple (constant full-size leaf — hover/press state layer carrier)
                let ripple_key = ctx.next_key();
                ctx.start_leaf(ripple_key, ripple_modifier);
                ctx.end_node();
            }
        }
        ctx.set_current_node_focus_color(theme.primary);
        ctx.end_restartable_group();
    }
}

/// Single-child wrapper (guarantees each logical slot contributes exactly one arena child — stable indices).
fn wrap_slot(ctx: &mut ComposeCtx, modifier: Modifier, content: impl FnOnce(&mut ComposeCtx)) {
    let key = ctx.next_key();
    match ctx.start_restartable_group(key, modifier, BoxLayout::new().alignment(Alignment::Center))
    {
        GroupStatus::Skip => {}
        GroupStatus::Enter => content(ctx),
    }
    ctx.end_restartable_group();
}

/// Item layout: exactly reproduces the androidx NavigationItem (Top/Start icon position)
/// placeLabelAndIcon / placeIcon math (see module docs).
///
/// Child index convention: children[0] = colored indicator pill (width collapses/expands
/// with sizeProgress), children[1] = icon, children[2] = label (present only when there is a label),
/// last child = indicator ripple (constant full-size state layer carrier, topmost in z order).
#[derive(Debug)]
struct NavigationBarItemLayoutPolicy {
    /// sizeProgress — get() at measure entry registers a **layout dependency** (two-stage:
    /// animation frames only re-measure this node, no recomposition)
    size_progress: State<f32>,
    always_show_label: bool,
    has_label: bool,
    /// Horizontal item (StartIconMeasurePolicy path)
    horizontal: bool,
}

impl MeasurePolicy for NavigationBarItemLayoutPolicy {
    fn measure(
        &self,
        nodes: &mut Vec<LayoutNode>,
        policies: &[Box<dyn MeasurePolicy>],
        children: &[usize],
        constraints: Constraints,
    ) -> (Size, Vec<Placement>) {
        // 1) The progress must be read first — at this moment ACTIVE_SLOT_KEY still points at this node (set when
        //    entering measure_node); after children are measured recursively the key is overwritten, and a read then would register on the child
        let size_p = self.size_progress.get().max(0.0);

        let min_h = NAVIGATION_BAR_HEIGHT.max(constraints.min_height);
        let loose = constraints.loosen();

        // The ripple is the last child (topmost in z order)
        let ripple_idx = children.len() - 1;
        // 2) Measure the icon first (loose) — the indicator size is derived from it
        let (icon_size, _) = measure_node(nodes, policies, children[1], loose);

        // ── Horizontal item (StartIconMeasurePolicy + placeLabelAndStartIcon) ──
        // The indicator pill wraps the whole [icon + gap + label] group horizontally, all vertically centered
        if self.horizontal && self.has_label {
            // Label measurement: width budget = available width - iconW - gap
            // （androidx: looseConstraints.offset(horizontal = -(iconW + pad))）
            // Bounded means BELOW the `f32::MAX` sentinel as well as finite: a scroll container
            // hands its content `f32::MAX`, which `is_finite()` accepts (`layout/flex.rs`).
            let label_max_w = if loose.max_width < f32::MAX {
                (loose.max_width - icon_size.width - START_ICON_TO_LABEL_PADDING).max(0.0)
            } else {
                f32::INFINITY
            };
            let (label_size, _) = measure_node(
                nodes,
                policies,
                children[2],
                Constraints::new(0.0, label_max_w, 0.0, loose.max_height),
            );
            // totalIndicatorWidth = iconW + labelW + gap + (leading+trailing)
            let total_indicator_w = icon_size.width
                + label_size.width
                + START_ICON_TO_LABEL_PADDING
                + H_INDICATOR_HORIZONTAL_PADDING * 2.0;
            // indicatorHeight = max(iconH, labelH) + 2x8 (= ActiveIndicatorHeight 40)
            let indicator_h =
                icon_size.height.max(label_size.height) + H_INDICATOR_VERTICAL_PADDING * 2.0;
            // Ripple: constant full size (Constraints.fixed(totalW, h)) — does not collapse when unselected;
            // the hover/press state layer always appears as the full pill rectangle (androidx IndicatorRipple)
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
            let animated_indicator_w = total_indicator_w * size_p;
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

            let container_w = if constraints.max_width < f32::MAX {
                constraints.max_width
            } else {
                icon_size.width + ITEM_TO_ICON_MINIMUM_PADDING * 2.0
            };
            let max_h = if constraints.max_height < f32::MAX {
                constraints.max_height
            } else {
                f32::MAX
            };
            let height = min_h.min(max_h);

            // placeLabelAndStartIcon: the content group (icon+gap+label) is horizontally centered as a whole,
            // everything vertically centered; the indicator is centered (with leading/trailing its width exactly wraps the content group)
            let content_w = icon_size.width + START_ICON_TO_LABEL_PADDING + label_size.width;
            let icon_x = (container_w - content_w) / 2.0;

            let mut placements = Vec::with_capacity(children.len());
            // Colored pill: centered (width collapses/expands with progress)
            placements.push(Placement {
                size: indicator_size,
                position: Offset::new(
                    (container_w - indicator_size.width) / 2.0,
                    (height - indicator_h) / 2.0,
                ),
            });
            placements.push(Placement {
                size: icon_size,
                position: Offset::new(icon_x, (height - icon_size.height) / 2.0),
            });
            placements.push(Placement {
                size: label_size,
                position: Offset::new(
                    icon_x + icon_size.width + START_ICON_TO_LABEL_PADDING,
                    (height - label_size.height) / 2.0,
                ),
            });
            // Ripple: centered, constant full size — placed last (topmost in z order, the state layer covers the pill)
            placements.push(Placement {
                size: ripple_size,
                position: Offset::new(
                    (container_w - ripple_size.width) / 2.0,
                    (height - indicator_h) / 2.0,
                ),
            });
            return (Size::new(container_w, height), placements);
        }

        let total_indicator_w = icon_size.width + INDICATOR_HORIZONTAL_PADDING * 2.0;
        let animated_indicator_w = total_indicator_w * size_p;
        let indicator_h = icon_size.height + INDICATOR_VERTICAL_PADDING * 2.0;
        // Colored indicator tight (animatedW x indicatorH)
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
        // Ripple: constant full size (56x32 base pill) — does not collapse when unselected; the hover/press
        // state layer always appears as the full pill rectangle (androidx IndicatorRipple separation design)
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

        // Container width: bounded takes the constraint width; unbounded falls back to iconW + 2x44 (NavigationBarItemToIconMinimumPadding)
        let container_w = if constraints.max_width < f32::MAX {
            constraints.max_width
        } else {
            icon_size.width + ITEM_TO_ICON_MINIMUM_PADDING * 2.0
        };
        let max_h = if constraints.max_height < f32::MAX {
            constraints.max_height
        } else {
            f32::MAX
        };

        let (height, selected_icon_y, unselected_icon_y, label_y) = if let Some(label) = &label_size
        {
            // placeLabelAndIcon：
            // contentHeight = iconH + IndicatorVerticalPadding + IndicatorToLabelPadding + labelH
            let content_h = icon_size.height
                + INDICATOR_VERTICAL_PADDING
                + INDICATOR_TO_LABEL_PADDING
                + label.height;
            let v_pad = ((min_h - content_h) / 2.0).max(INDICATOR_VERTICAL_PADDING);
            let height = (content_h + v_pad * 2.0).min(max_h);
            let selected_icon_y = v_pad;
            let unselected_icon_y = if self.always_show_label {
                selected_icon_y
            } else {
                (height - icon_size.height) / 2.0
            };
            let label_y = selected_icon_y
                + icon_size.height
                + INDICATOR_VERTICAL_PADDING
                + INDICATOR_TO_LABEL_PADDING;
            (height, selected_icon_y, unselected_icon_y, label_y)
        } else {
            // placeIcon: everything vertically centered
            let height = min_h.min(max_h);
            let center_y = (height - icon_size.height) / 2.0;
            (height, center_y, center_y, 0.0)
        };

        // Position interpolation: offset = iconDistance x (1 - progress)
        let offset = (unselected_icon_y - selected_icon_y) * (1.0 - size_p);
        let indicator_y = selected_icon_y - INDICATOR_VERTICAL_PADDING + offset;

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
        // Label: with alwaysShowLabel=false and progress=0 the alpha is already 0 — just place it as usual
        if let Some(label) = label_size {
            placements.push(Placement {
                size: label,
                position: Offset::new((container_w - label.width) / 2.0, label_y + offset),
            });
        }
        // Ripple: constant full size, follows the indicator's animated position (always the "full
        // rectangle where the pill currently is" — when hovering unselected the state layer aligns with the visible icon), topmost in z order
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

#[cfg(test)]
mod tests;
