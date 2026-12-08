use super::*;

// ── TabRowDefaults ──

/// TabRow defaults and colors.
pub struct TabRowDefaults;

impl TabRowDefaults {
    /// Container color (PrimaryNavigationTabTokens.ContainerColor = Surface)
    pub fn container_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.surface
    }

    /// Primary content color (PrimaryNavigationTabTokens.ActiveLabelTextColor = Primary)
    pub fn primary_content_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.primary
    }

    /// Secondary content color (SecondaryNavigationTabTokens.ActiveLabelTextColor = OnSurface)
    pub fn secondary_content_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.on_surface
    }

    /// Divider color (DividerTokens.Color = OutlineVariant)
    pub fn divider_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.outline_variant
    }

    /// Primary indicator color (PrimaryNavigationTabTokens.ActiveIndicatorColor = Primary)
    pub fn primary_indicator_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.primary
    }

    /// Secondary indicator color (same as Primary but without shape)
    pub fn secondary_indicator_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.primary
    }

    /// Primary indicator shape (ActiveIndicatorShape = RoundedCornerShape(3dp))
    pub fn primary_indicator_shape() -> Shape {
        Shape::RoundedRect { corner_radius: 3.0 }
    }

    /// Secondary indicator shape (square corners, full width)
    pub fn secondary_indicator_shape() -> Shape {
        Shape::Rectangle
    }

    /// Selected Tab content color (Primary selected = Primary, Secondary selected = OnSurface)
    /// ⚠ Tab::build currently resolves the selected color via `self.selected_content_color.unwrap_or(content_color)`
    /// (the contentColor injected by TabRow), not via this function—kept for future scrollable/custom use.
    pub fn selected_content_color(theme: &crate::theme::ThemeColors, is_primary: bool) -> Color {
        if is_primary {
            theme.primary
        } else {
            theme.on_surface
        }
    }

    /// Unselected Tab content color (InactiveLabelTextColor = OnSurfaceVariant)
    pub fn unselected_content_color(theme: &crate::theme::ThemeColors) -> Color {
        theme.on_surface_variant
    }

    /// Tab text style (LabelTextFont = TitleSmall = 14.0/20.0)
    pub fn label_text_style() -> crate::text::TextStyle {
        let mut s = WiniaTheme::typography().title_small;
        s.text_align = Some(TextAlign::Center);
        s
    }
}
