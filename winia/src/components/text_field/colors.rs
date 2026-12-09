use super::*;

// ═══════════════════════════════════════════════════════════
// TextField container visuals (aligned with material3 TextField/OutlinedTextField appearance)
// ═══════════════════════════════════════════════════════════

/// M3 default disabled degradation: base color × alpha (disabled color = onSurface @ alpha)
pub(crate) fn alpha(c: crate::graphics::Color, a: f32) -> crate::graphics::Color {
    crate::graphics::Color::from_argb((c.a as f32 * a) as u8, c.r, c.g, c.b)
}

impl TextFieldColors {
    /// M3 FilledTextField default colors (defaultTextFieldColors — 1.4.0 tokens):
    /// text onSurface (error → error), container surfaceContainerHighest (disabled → onSurface
    /// 12%, error → errorContainer), indicator/label by state, disabled text onSurface@38%,
    /// cursor primary (error → error)
    pub fn filled_from_theme(theme: &crate::theme::ThemeColors) -> Self {
        Self {
            text: theme.on_surface,
            focused_text: theme.on_surface,
            disabled_text: alpha(theme.on_surface, 0.38),
            error_text: theme.error,
            container: theme.surface_container_highest,
            focused_container: theme.surface_container_highest,
            disabled_container: alpha(theme.on_surface, 0.12),
            error_container: theme.error_container,
            cursor: theme.primary,
            error_cursor: theme.error,
            indicator_focused: theme.primary,
            indicator_unfocused: theme.on_surface_variant,
            indicator_disabled: alpha(theme.on_surface, 0.38),
            indicator_error: theme.error,
            label_focused: theme.primary,
            label_unfocused: theme.on_surface_variant,
            label_disabled: alpha(theme.on_surface, 0.38),
            label_error: theme.error,
            placeholder: theme.on_surface_variant,
            disabled_placeholder: alpha(theme.on_surface, 0.38),
            supporting: theme.on_surface_variant,
            disabled_supporting: alpha(theme.on_surface, 0.38),
            error_supporting: theme.error,
            leading_icon_focused: theme.on_surface_variant,
            leading_icon_disabled: alpha(theme.on_surface, 0.38),
            trailing_icon_focused: theme.on_surface_variant,
            trailing_icon_disabled: alpha(theme.on_surface, 0.38),
            trailing_icon_error: theme.error,
            affix: theme.on_surface_variant,
            disabled_affix: alpha(theme.on_surface, 0.38),
        }
    }

    /// M3 OutlinedTextField default colors (defaultOutlinedTextFieldColors):
    /// transparent container, border unfocused outline / disabled onSurface@12%, the rest same as Filled
    pub fn outlined_from_theme(theme: &crate::theme::ThemeColors) -> Self {
        let mut c = Self::filled_from_theme(theme);
        c.container = crate::graphics::Color::TRANSPARENT;
        c.focused_container = crate::graphics::Color::TRANSPARENT;
        c.disabled_container = crate::graphics::Color::TRANSPARENT;
        c.error_container = crate::graphics::Color::TRANSPARENT;
        c.indicator_unfocused = theme.outline;
        c.indicator_disabled = alpha(theme.on_surface, 0.12);
        c
    }

    /// State resolution (priority disabled > error > focused > unfocused — same as M3)
    pub fn indicator_color(
        &self,
        enabled: bool,
        is_error: bool,
        focused: bool,
    ) -> crate::graphics::Color {
        if !enabled {
            self.indicator_disabled
        } else if is_error {
            self.indicator_error
        } else if focused {
            self.indicator_focused
        } else {
            self.indicator_unfocused
        }
    }

    /// The input text colour for the state (disabled > error > focused > unfocused — M3's order).
    pub fn text_color(
        &self,
        enabled: bool,
        is_error: bool,
        focused: bool,
    ) -> crate::graphics::Color {
        if !enabled {
            self.disabled_text
        } else if is_error {
            self.error_text
        } else if focused {
            self.focused_text
        } else {
            self.text
        }
    }

    /// The container fill for the state (disabled > error > focused > unfocused — M3's order).
    pub fn container_color(
        &self,
        enabled: bool,
        is_error: bool,
        focused: bool,
    ) -> crate::graphics::Color {
        if !enabled {
            self.disabled_container
        } else if is_error {
            self.error_container
        } else if focused {
            self.focused_container
        } else {
            self.container
        }
    }

    pub fn label_color(
        &self,
        enabled: bool,
        is_error: bool,
        focused: bool,
    ) -> crate::graphics::Color {
        if !enabled {
            self.label_disabled
        } else if is_error {
            self.label_error
        } else if focused {
            self.label_focused
        } else {
            self.label_unfocused
        }
    }
}
