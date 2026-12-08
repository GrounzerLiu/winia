//! Switch component — implemented per the project's custom design (the user-defined "two-layer ripple + Handle container" model)
//!
//! Structure:
//! - Track 52×32, CornerFull, 2dp border (drawn inset, not exceeding the component bounds);
//! - The Handle is a 28×28 **container** (with its own unbounded ripple), positioned at:
//!   off (2,2), on (22,2), with the position animated by a Spring;
//! - The container center is a **colored circle**: 16×16 when off, 24×24 when on,
//!   28×28 while pressed/dragging; both size and color animate;
//! - Background, border, and center circle colors transition over 180ms when toggled;
//! - Press: the center circle grows to 28×28 (animated), stays enlarged while held, and on release
//!   it returns to 16×16 or stays at 28×28 depending on the state;
//! - Drag: the container follows the finger (2..22); on release the toggle is decided against the midpoint 12.

use crate::composable;
use crate::graphics::{Color, Shape};
use crate::input::interaction::MutableInteractionSource;
use crate::layout::BoxLayout;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};
use crate::theme::{ThemeColors, WiniaTheme};
use std::sync::Arc;

/// Track size (`SwitchTokens.TrackWidth/Height`)
pub const SWITCH_TRACK_WIDTH: f32 = 52.0;
pub const SWITCH_TRACK_HEIGHT: f32 = 32.0;
/// Track border (`SwitchTokens.TrackOutlineWidth`)
pub const SWITCH_TRACK_OUTLINE_WIDTH: f32 = 2.0;
/// Handle container size (fixed 28×28 — ripple attaches to the container)
pub const SWITCH_THUMB_CONTAINER_SIZE: f32 = 28.0;
/// Center circle size: 24×24 when on
pub const SWITCH_THUMB_CHECKED_SIZE: f32 = 24.0;
/// Unselected thumb (`UnselectedHandleWidth = 16`)
pub const SWITCH_THUMB_UNCHECKED_SIZE: f32 = 16.0;
/// Thumb content icon size (`SwitchDefaults.IconSize`)
pub const SWITCH_ICON_SIZE: f32 = 16.0;
/// Container offset: x=2 when off, x=22 when on (the 28px container has a 2px margin inside the 52px track)
pub const SWITCH_DRAG_MIN_OFFSET: f32 = SWITCH_TRACK_OUTLINE_WIDTH;
pub const SWITCH_DRAG_MAX_OFFSET: f32 =
    SWITCH_TRACK_WIDTH - SWITCH_TRACK_OUTLINE_WIDTH - SWITCH_THUMB_CONTAINER_SIZE;
pub const SWITCH_DRAG_THRESHOLD: f32 = (SWITCH_DRAG_MIN_OFFSET + SWITCH_DRAG_MAX_OFFSET) / 2.0;

/// The thumb's two spatial animations — its slide (the container offset) and its size — run on M3's
/// `FastSpatial` token: `material3/Switch.kt:162` hands the thumb element
/// `MotionSchemeKeyTokens.FastSpatial.value()`, which is damping 0.9 / stiffness 1400
/// (`tokens/StandardMotionTokens.kt:24-25`). winia used `SpringSpec::default()` (no-bouncy, 200) for
/// both — softer than M3, and without the slight overshoot the token has.
fn switch_thumb_spec() -> crate::animation::SpringSpec {
    crate::animation::SpringSpec::spatial_fast()
}

/// Switch color set (modeled after material3 `SwitchColors`) — enabled/disabled ×
/// checked/unchecked, giving four color groups: thumb/track/border/icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwitchColors {
    pub checked_thumb: Color,
    pub checked_track: Color,
    pub checked_border: Color,
    pub checked_icon: Color,
    pub unchecked_thumb: Color,
    pub unchecked_track: Color,
    pub unchecked_border: Color,
    pub unchecked_icon: Color,
    pub disabled_checked_thumb: Color,
    pub disabled_checked_track: Color,
    pub disabled_checked_border: Color,
    pub disabled_checked_icon: Color,
    pub disabled_unchecked_thumb: Color,
    pub disabled_unchecked_track: Color,
    pub disabled_unchecked_border: Color,
    pub disabled_unchecked_icon: Color,
}

impl SwitchColors {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        checked_thumb: Color,
        checked_track: Color,
        checked_border: Color,
        checked_icon: Color,
        unchecked_thumb: Color,
        unchecked_track: Color,
        unchecked_border: Color,
        unchecked_icon: Color,
        disabled_checked_thumb: Color,
        disabled_checked_track: Color,
        disabled_checked_border: Color,
        disabled_checked_icon: Color,
        disabled_unchecked_thumb: Color,
        disabled_unchecked_track: Color,
        disabled_unchecked_border: Color,
        disabled_unchecked_icon: Color,
    ) -> Self {
        Self {
            checked_thumb,
            checked_track,
            checked_border,
            checked_icon,
            unchecked_thumb,
            unchecked_track,
            unchecked_border,
            unchecked_icon,
            disabled_checked_thumb,
            disabled_checked_track,
            disabled_checked_border,
            disabled_checked_icon,
            disabled_unchecked_thumb,
            disabled_unchecked_track,
            disabled_unchecked_border,
            disabled_unchecked_icon,
        }
    }

    /// Derives default colors from the theme (modeled after `SwitchDefaults.colors()` / `SwitchTokens` 1.4.0;
    /// disabled is the token alpha compositeOver(surface))
    pub fn from_theme(theme: &ThemeColors) -> Self {
        let transparent = Color::from_argb(0, 0, 0, 0);
        let over = |c: Color, a: f32| theme.surface.overlay(c, a);
        Self::new(
            theme.on_primary,                            // checked_thumb
            theme.primary,                               // checked_track
            transparent,                                 // checked_border
            theme.on_primary_container,                  // checked_icon
            theme.outline,                               // unchecked_thumb
            theme.surface_container_highest,             // unchecked_track
            theme.outline,                               // unchecked_border
            theme.surface_container_highest,             // unchecked_icon
            theme.surface,                               // disabled_checked_thumb (opacity 1.0)
            over(theme.on_surface, 0.12),                // disabled_checked_track
            transparent,                                 // disabled_checked_border
            over(theme.on_surface, 0.38),                // disabled_checked_icon
            over(theme.on_surface, 0.38),                // disabled_unchecked_thumb
            over(theme.surface_container_highest, 0.12), // disabled_unchecked_track
            over(theme.on_surface, 0.12),                // disabled_unchecked_border
            over(theme.surface_container_highest, 0.38), // disabled_unchecked_icon
        )
    }

    pub fn thumb_color(&self, enabled: bool, checked: bool) -> Color {
        if !enabled {
            if checked {
                self.disabled_checked_thumb
            } else {
                self.disabled_unchecked_thumb
            }
        } else if checked {
            self.checked_thumb
        } else {
            self.unchecked_thumb
        }
    }

    pub fn track_color(&self, enabled: bool, checked: bool) -> Color {
        if !enabled {
            if checked {
                self.disabled_checked_track
            } else {
                self.disabled_unchecked_track
            }
        } else if checked {
            self.checked_track
        } else {
            self.unchecked_track
        }
    }

    pub fn border_color(&self, enabled: bool, checked: bool) -> Color {
        if !enabled {
            if checked {
                self.disabled_checked_border
            } else {
                self.disabled_unchecked_border
            }
        } else if checked {
            self.checked_border
        } else {
            self.unchecked_border
        }
    }

    pub fn icon_color(&self, enabled: bool, checked: bool) -> Color {
        if !enabled {
            if checked {
                self.disabled_checked_icon
            } else {
                self.disabled_unchecked_icon
            }
        } else if checked {
            self.checked_icon
        } else {
            self.unchecked_icon
        }
    }
}

/// Switch defaults (modeled after material3 `SwitchDefaults`)
pub struct SwitchDefaults;

impl SwitchDefaults {
    pub fn switch_colors(theme: &ThemeColors) -> SwitchColors {
        SwitchColors::from_theme(theme)
    }

    pub fn shape() -> Shape {
        Shape::pill()
    }

    pub fn track_outline_width() -> f32 {
        SWITCH_TRACK_OUTLINE_WIDTH
    }

    pub fn icon_size() -> f32 {
        SWITCH_ICON_SIZE
    }
}

/// Switch component Builder (modeled after material3 `Switch(checked, onCheckedChange,
/// modifier, thumbContent, enabled, colors, interactionSource)` —
/// thumbContent maps to the build's content closure; an empty closure = no thumb content)
pub struct Switch {
    checked: bool,
    on_checked_change: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    enabled: bool,
    colors: Option<SwitchColors>,
    interaction_source: Option<MutableInteractionSource>,
    modifier: Modifier,
}

impl Switch {
    pub fn new(checked: bool) -> Self {
        Self {
            checked,
            on_checked_change: None,
            enabled: true,
            colors: None,
            interaction_source: None,
            modifier: Modifier::new(),
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_checked_change(mut self, f: impl Fn(bool) + Send + Sync + 'static) -> Self {
        self.on_checked_change = Some(Arc::new(f));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn colors(mut self, colors: SwitchColors) -> Self {
        self.colors = Some(colors);
        self
    }

    /// Injects the interaction source (hoisted — press/hover/focus states are emitted into this source)
    pub fn interaction_source(mut self, source: MutableInteractionSource) -> Self {
        self.interaction_source = Some(source);
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx, content: impl FnOnce(&mut ComposeCtx)) {
        ctx.changed(&self.checked);
        ctx.changed(&self.enabled);
        ctx.changed(&self.colors);
        let key = ctx.next_key();
        let theme = WiniaTheme::colors();
        let colors = self
            .colors
            .unwrap_or_else(|| SwitchDefaults::switch_colors(&theme));
        let interaction = self
            .interaction_source
            .unwrap_or_else(|| ctx.remember(MutableInteractionSource::new).get());
        let state = interaction.state(self.enabled);
        let checked = self.checked;
        let track_color = colors.track_color(self.enabled, checked);
        let border_color = colors.border_color(self.enabled, checked);
        let thumb_color = colors.thumb_color(self.enabled, checked);
        let icon_color = colors.icon_color(self.enabled, checked);

        // A winia addition, recorded rather than presented as a port: M3's `Switch` applies its
        // track/border/thumb colours directly (`material3/Switch.kt:145-152`, the file contains no
        // `animateColorAsState`), so this 180 ms EaseOutCubic fade is ours. The engine can animate a
        // colour on a spring now, so M3-style motion would be `SpringSpec::effects_default()` here.
        let color_spec = crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
            std::time::Duration::from_millis(180),
            crate::animation::interpolator::EaseOutCubic::new(),
        ));
        let track_color_anim = ctx.animate_color_as_state(track_color, color_spec.clone());
        let border_color_anim = ctx.animate_color_as_state(border_color, color_spec.clone());
        let thumb_color_anim = ctx.animate_color_as_state(thumb_color, color_spec);

        // Handle container position: off (2,2), on (22,2)
        let container_offset = ctx.animate_float_as_state(
            if checked {
                SWITCH_DRAG_MAX_OFFSET
            } else {
                SWITCH_DRAG_MIN_OFFSET
            },
            crate::animation::AnimationSpec::Spring(switch_thumb_spec()),
        );
        // Drag state: during drag, container_offset is overridden; after release it animates from the current position back to the target
        let drag_active = ctx.remember(|| false);
        let drag_offset = ctx.remember(|| 0.0f32);
        let drag_base = ctx.remember(|| 0.0f32);
        let drag_start_x = ctx.remember(|| 0.0f32);

        // Reads drag_active at composition time (registers a composition dependency) — drag start/end triggers recomposition,
        // recomputing the circle size target: keep 28 during drag instead of relying on the measure-pass override
        let dragging = drag_active.get();

        // Center circle size: 28×28 while pressed/dragging, 24×24 when on, 16×16 when off
        let circle_size = ctx.animate_float_as_state(
            if state.pressed || dragging {
                SWITCH_THUMB_CONTAINER_SIZE
            } else if checked {
                SWITCH_THUMB_CHECKED_SIZE
            } else {
                SWITCH_THUMB_UNCHECKED_SIZE
            },
            crate::animation::AnimationSpec::Spring(switch_thumb_spec()),
        );

        // Track: toggleable + drag; the ripple sits on the Handle container
        let track_shape = SwitchDefaults::shape();
        let mut modifier = Modifier::new()
            .size(SWITCH_TRACK_WIDTH, SWITCH_TRACK_HEIGHT)
            .background(move || track_color_anim.peek(), track_shape)
            .border(
                SWITCH_TRACK_OUTLINE_WIDTH,
                move || border_color_anim.peek(),
                track_shape,
            );
        if self.enabled
            && let Some(on_checked_change) = &self.on_checked_change
        {
            let cb = on_checked_change.clone();
            // Drag callback: the position is in track-local coordinates; the delta is not used for the offset (prevents double displacement)
            let d_active = drag_active.clone();
            let d_offset = drag_offset.clone();
            let d_base = drag_base.clone();
            let d_start_x = drag_start_x.clone();
            let anim_offset = container_offset.clone();
            let on_drag_start = move |pos: (f32, f32)| {
                let base = anim_offset.peek();
                d_base.set(base);
                d_offset.set(base);
                d_start_x.set(pos.0);
                d_active.set(true);
            };
            let d_active2 = drag_active.clone();
            let d_offset2 = drag_offset.clone();
            let d_base2 = drag_base.clone();
            let d_start_x2 = drag_start_x.clone();
            let on_drag = move |pos: (f32, f32), _delta: (f32, f32)| {
                if !d_active2.get() {
                    return;
                }
                let offset = (d_base2.get() + (pos.0 - d_start_x2.get()))
                    .clamp(SWITCH_DRAG_MIN_OFFSET, SWITCH_DRAG_MAX_OFFSET);
                d_offset2.set(offset);
            };
            let d_active3 = drag_active.clone();
            let d_offset3 = drag_offset.clone();
            let anim_offset3 = container_offset.clone();
            let checked_end = checked;
            let cb_end = on_checked_change.clone();
            let on_drag_end = move || {
                if !d_active3.get() {
                    return;
                }
                let release = d_offset3.get();
                // Animate back to the target from the release position (Animating write: recomposes but does not wake,
                // avoiding a snap back to the old target first; frames are driven by request_redraw)
                anim_offset3.as_raw().set_animating(release);
                d_active3.set(false);
                let target = release > SWITCH_DRAG_THRESHOLD;
                if target != checked_end {
                    cb_end(target);
                }
            };
            let d_active4 = drag_active.clone();
            let d_offset4 = drag_offset.clone();
            let anim_offset4 = container_offset.clone();
            let on_drag_cancel = move || {
                if !d_active4.get() {
                    return;
                }
                anim_offset4.as_raw().set_animating(d_offset4.get());
                d_active4.set(false);
            };
            modifier = modifier
                .clickable_with_source(&interaction, move || cb(!checked))
                .on_drag_start(on_drag_start)
                .on_drag(on_drag)
                .on_drag_end(on_drag_end)
                .on_drag_cancel(on_drag_cancel);
        }
        modifier = modifier.semantics(
            crate::semantics::SemanticsConfig::new()
                .role(crate::semantics::SemanticsRole::Switch)
                .merge_descendants(true)
                .state(
                    crate::semantics::SemanticsState::new()
                        .checked_bool(self.checked)
                        .enabled(self.enabled),
                ),
        );
        modifier = modifier.then(self.modifier);

        match ctx.start_restartable_group(
            key,
            modifier,
            // The container is positioned by Start + a dynamic offset: x animated, y fixed at 2
            BoxLayout::new().alignment(crate::layout::Alignment::Start),
        ) {
            GroupStatus::Skip => {}
            GroupStatus::Enter => {
                // Handle container: 28×28, with unbounded ripple; position (2,2)/(22,2)
                let da_x = drag_active.clone();
                let do_x = drag_offset.clone();
                let o1 = container_offset.clone();
                let offset_eff = move || {
                    if da_x.get() { do_x.get() } else { o1.get() }
                };
                let container = Modifier::new()
                    .size(SWITCH_THUMB_CONTAINER_SIZE, SWITCH_THUMB_CONTAINER_SIZE)
                    .offset(offset_eff, SWITCH_DRAG_MIN_OFFSET);
                let container = if self.enabled {
                    container.ripple(&interaction, theme.on_surface, false)
                } else {
                    container
                };
                let ckey = ctx.next_key();
                match ctx.start_restartable_group(
                    ckey,
                    container,
                    BoxLayout::new().alignment(crate::layout::Alignment::Center),
                ) {
                    GroupStatus::Skip => {}
                    GroupStatus::Enter => {
                        // Center circle: 16/28 dynamic size + color transition.
                        // Double safeguard: the composition-time target already includes drag_active; during the measure pass
                        // it is overridden once more (forces 28 during drag, so it does not shrink back before the target updates)
                        let da_size = drag_active.clone();
                        let cs1 = circle_size.clone();
                        let cs2 = circle_size.clone();
                        let size_eff = move || {
                            if da_size.get() {
                                SWITCH_THUMB_CONTAINER_SIZE
                            } else {
                                cs1.get()
                            }
                        };
                        let circle = Modifier::new()
                            .size(size_eff, move || cs2.get())
                            .background(move || thumb_color_anim.peek(), Shape::Circle);
                        let rkey = ctx.next_key();
                        match ctx.start_restartable_group(
                            rkey,
                            circle,
                            BoxLayout::new().alignment(crate::layout::Alignment::Center),
                        ) {
                            GroupStatus::Skip => {}
                            GroupStatus::Enter => {
                                // thumbContent: passes the icon color down (Icon tint Auto follows)
                                WiniaTheme::with_content_color(icon_color, ctx, |ctx| {
                                    content(ctx);
                                });
                            }
                        }
                        ctx.end_restartable_group();
                    }
                }
                ctx.end_restartable_group();
            }
        }
        // M3 Switch focus indicator color = Secondary (FocusIndicatorColor token)
        ctx.set_current_node_focus_color(theme.secondary);
        ctx.end_restartable_group();
    }

    pub fn get_checked(&self) -> bool {
        self.checked
    }
    pub fn get_enabled(&self) -> bool {
        self.enabled
    }
    pub fn get_colors(&self) -> Option<SwitchColors> {
        self.colors
    }
}

#[cfg(test)]
mod tests;
