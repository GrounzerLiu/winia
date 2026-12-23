//! Tooltip — a tooltip popup (aligned with Jetpack Compose material3 TooltipBox + PlainTooltip/RichTooltip)
//!
//! Structure (aligned with Compose TooltipBox): anchor content + a tooltip float — the anchor carries
//! the hover interaction (enter shows, leave hides), and the float is positioned above the anchor via the overlay mechanism.
//!
//! Two content modes:
//! - `Tooltip::new(text)`: Plain style (an inverse_surface container + inverse_on_surface
//!   text + 8dp corner radius + 8dp padding + 180dp max-width wrapping) — the M3 plain tooltip
//! - `.content(|ctx| ...)`: custom content (Rich tooltip etc.) — the M3 rich tooltip
//!   style (surface_container container + on_surface_variant) is built by the caller
//!
//! Triggering:
//! - Hover by default (the anchor carries hoverable; enter shows / leave hides)
//! - `.visible(State<bool>)` merges external control (shows on hover or an external true)

use crate::composable;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};

/// Tooltip popup (aligned with Compose `TooltipBox`).
pub struct Tooltip {
    /// External visibility control (None = hover-triggered only)
    external_visible: Option<crate::runtime::state::State<bool>>,
    /// Content: None = Plain-style text; Some = a custom content closure
    text: Option<String>,
    content: Option<Box<dyn Fn(&mut ComposeCtx) + 'static>>,
    position: crate::overlay::PopupPosition,
    offset: (f32, f32),
    /// Whether hover triggering is enabled (default true)
    hover_trigger: bool,
    /// Whether an outside click dismisses (default true — aligns with Compose RichTooltip's default outside-click dismiss)
    dismiss_on_outside: bool,
}

impl Tooltip {
    /// Plain tooltip (text shown above the anchor)
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            external_visible: None,
            text: Some(text.into()),
            content: None,
            position: crate::overlay::PopupPosition::TopCenter,
            // ⚠ offset y must be negative (upward): TopCenter positioning = the tooltip's bottom touches the anchor's top,
            // offset is a displacement added on top of the positioning — (0, 8) moves down 8px → the tooltip covers the
            // anchor's top 8px (blocking the button). The M3 spacing of 8dp = the tooltip sits 8dp above the anchor
            offset: (0.0, -8.0),
            hover_trigger: true,
            dismiss_on_outside: true,
        }
    }

    /// Custom content (Rich tooltip — title/body/buttons are built by the caller)
    pub fn content(mut self, f: impl Fn(&mut ComposeCtx) + 'static) -> Self {
        self.text = None;
        self.content = Some(Box::new(f));
        self
    }

    /// External visibility control (merged with hover: shows if either is true)
    pub fn visible(mut self, v: crate::runtime::state::State<bool>) -> Self {
        self.external_visible = Some(v);
        self
    }

    /// Positioning (default TopCenter — centred above the anchor)
    pub fn position(mut self, p: crate::overlay::PopupPosition) -> Self {
        self.position = p;
        self
    }

    /// Post-positioning offset (default (0, -8) — an 8dp gap above the anchor; the offset is added on top of the positioning,
    /// TopCenter puts the tooltip's bottom against the anchor's top, so a negative y leaves the gap upward)
    pub fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = (x, y);
        self
    }

    /// Disables hover triggering (external visible control only)
    pub fn no_hover(mut self) -> Self {
        self.hover_trigger = false;
        self
    }

    /// Whether clicking outside the tooltip dismisses (default true; false means only the external visible control can dismiss)
    pub fn dismiss_on_outside(mut self, v: bool) -> Self {
        self.dismiss_on_outside = v;
        self
    }

    /// Combines anchor + float (the anchor content carries the hover interaction; the float is positioned via the overlay)
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx, anchor: impl FnOnce(&mut ComposeCtx)) {
        // Anchor container (ordinary composition — mounted on the main tree; the tooltip anchors to its position, aligned with DropdownMenu)
        let anchor_key = ctx.next_key();
        let id = ctx.remember(crate::overlay::next_overlay_id);
        // Hover interaction source: the anchor carries hoverable, which fires hover events automatically on enter/leave
        let interaction = ctx
            .remember(crate::input::interaction::MutableInteractionSource::new)
            .get();
        let mut anchor_modifier = Modifier::new();
        if self.hover_trigger {
            anchor_modifier = anchor_modifier.hoverable(&interaction);
        }
        // Use start_container (not start_restartable_group) so dynamic anchor props
        // (enabled, icon, contentDescription, click handler) update whenever the caller
        // recomposes; the anchor widget itself owns any skip boundary.
        ctx.start_container(anchor_key, anchor_modifier, crate::layout::BoxLayout::new());
        anchor(ctx);
        let anchor_slot = ctx.composer_slot_key();
        ctx.end_node();

        // Visibility: the hover state (registers a dependency — hover enter/leave triggers recompose) merged with external control
        let hovered = interaction.is_hovered();
        let external = self
            .external_visible
            .as_ref()
            .map(|s| s.get())
            .unwrap_or(false);
        let show = self.hover_trigger && hovered || external;
        // ⚠ External dismiss only applies to tooltips (rich) driven by **external visible control** —
        // pure hover-triggered ones (no external_visible) do not take part: a click should pass fully through to
        // the layer below (tooltip close = pointer leave, no dismiss semantics; otherwise the first click on the button
        // would be consumed as an "outside click" — requiring two clicks)
        let dismiss_outside = if self.external_visible.is_some() {
            self.dismiss_on_outside
        } else {
            false
        };

        // build always runs (show parameterized) — records active for sync removal (aligned
        // with Popup/Dialog: show=false records false → removal; true registers the overlay)
        ctx.record_overlay_active(id.get(), show);
        if show {
            let content = if let Some(text) = self.text.as_ref() {
                let text = text.clone();
                Box::new(move |ctx: &mut ComposeCtx| plain_tooltip_content(ctx, &text))
                    as Box<dyn Fn(&mut ComposeCtx) + 'static>
            } else {
                self.content.expect("Tooltip 无内容")
            };
            ctx.open_overlay(crate::overlay::OverlayDesc {
                host: crate::overlay::PopupHost::InWindow,
                id: id.get(),
                direction: None,
                anchor_slot: Some(anchor_slot),
                position: self.position,
                offset: self.offset,
                anchor_slide: None,
                modal: false,
                // A tooltip is decoration: it must never take the keyboard away from what it explains.
                focus_scope: false,
                dismiss_on_outside: dismiss_outside,
                dismiss_on_back_press: true,
                dismiss_defers_to_content: false,
                // ⚠ The tooltip float must let main-tree clicks through — when the float covers the anchor (the
                // tooltip overlaps the anchor above it), clicking the anchor still works (otherwise the tooltip blocks
                // the anchor button → the external visible control cannot close it)
                click_passthrough: true,
                // A tooltip keeps its historic placement (above/below the anchor as asked, no fitting).
                fit_around_anchor: false,
                match_anchor_width: false,
                on_dismiss: self.external_visible.as_ref().map(|s| {
                    let s = s.clone();
                    std::sync::Arc::new(move || s.set(false))
                        as std::sync::Arc<dyn Fn() + Send + Sync>
                }),
                enter_anim: None, // no enter animation for Tooltip by default
                exit_anim: None,  // no exit animation for Tooltip by default
                content: content.into(),
                local_snapshot: Vec::new(),
            });
        }
    }
}

/// Plain tooltip content (M3 plain tooltip specs):
/// - Container: inverse_surface + 8dp corner radius + 8dp padding + 180dp max-width wrapping
/// - Text: inverse_on_surface + 14sp + 4 lines
///
/// ⚠ Overlay content is composed in an **independent composer**, and the closure is not inside a #[composable] injection —
/// wrap it with a fixed `ctx.key` (next_key() cannot be used: it panics with "unable to obtain a stable key";
/// recompose re-runs every frame; a fixed key keeps the slot stably reused).
fn plain_tooltip_content(ctx: &mut ComposeCtx, text: &str) {
    ctx.key(0, |ctx| {
        let theme = crate::theme::WiniaTheme::colors();
        let shape = crate::graphics::Shape::RoundedRect { corner_radius: 8.0 };
        // 180 is the tooltip's BOX width (docs/tooltip.md), so the width sits outside the padding:
        // padding is a chain step, and a width inside it would make the box 196.
        let m = Modifier::new()
            .background(theme.inverse_surface, shape)
            .width(180.0)
            .padding(8.0);
        let sk = ctx.next_key();
        match ctx.start_restartable_group(
            sk,
            m,
            crate::layout::BoxLayout::new().alignment(crate::layout::Alignment::Center),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                crate::theme::WiniaTheme::with_content_color(
                    theme.inverse_on_surface,
                    ctx,
                    |ctx| {
                        crate::components::Text::new(text)
                            .font_size(14.0)
                            .max_lines(4)
                            .build(ctx);
                    },
                );
            }
        }
        ctx.end_restartable_group();
    });
}
