//! Chips — input / filter / action chip components (aligned with the Jetpack Compose material3 Chip family)
//!
//! One entry point `Chip` plus variant constructors (`Chip::filter()` etc. — mirroring material3's
//! AssistChip/FilterChip/InputChip/SuggestionChip family):
//! - `Chip::assist(label, on_click)`: smart/automated actions (optional leading/trailing icon)
//! - `Chip::filter(selected, label, on_click)`: filtering (toggles with `selected`)
//! - `Chip::input(selected, label, on_click)`: entering information (leading/avatar/trailing)
//! - `Chip::suggestion(label, on_click)`: suggested actions (optional icon)
//!
//! Visuals (M3 specs): container height 32dp, 8dp corner radius, 18dp icon; horizontal padding 16 without icon /
//! 8 with icon; 8 between elements. Assist/Suggestion: transparent + 1dp outline border +
//! onSurfaceVariant label + primary icon; Filter/Input: selected = secondaryContainer
//! + onSecondaryContainer + 0 border, unselected = transparent + outline border.

use crate::graphics::Shape;
use crate::modifier::Modifier;
use crate::runtime::composer::{ComposeCtx, GroupStatus};

// ═══════════════════════════════════════════════════════════
// ChipColors — non-selectable colour set (Assist/Suggestion)
// ═══════════════════════════════════════════════════════════

/// Chip colour set (Assist/Suggestion — non-selectable; mirrors material3's ChipColors).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipColors {
    pub container: crate::graphics::Color,
    pub label: crate::graphics::Color,
    pub leading_icon: crate::graphics::Color,
    pub trailing_icon: crate::graphics::Color,
    pub disabled_container: crate::graphics::Color,
    pub disabled_label: crate::graphics::Color,
    /// The disabled leading icon — material3's `disabledLeadingIconContentColor`
    /// (`ChipsTokens.DisabledLeadingIconColor` = `OnSurface`, at the disabled opacity).
    pub disabled_leading_icon: crate::graphics::Color,
    /// The disabled trailing icon — `disabledTrailingIconContentColor`.
    pub disabled_trailing_icon: crate::graphics::Color,
}

impl ChipColors {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        container: crate::graphics::Color,
        label: crate::graphics::Color,
        leading_icon: crate::graphics::Color,
        trailing_icon: crate::graphics::Color,
        disabled_container: crate::graphics::Color,
        disabled_label: crate::graphics::Color,
        disabled_leading_icon: crate::graphics::Color,
        disabled_trailing_icon: crate::graphics::Color,
    ) -> Self {
        Self {
            container,
            label,
            leading_icon,
            trailing_icon,
            disabled_container,
            disabled_label,
            disabled_leading_icon,
            disabled_trailing_icon,
        }
    }

    /// A copy with some slots replaced — material3's `ChipColors.copy(..)`.
    ///
    /// `None` means "keep the source value", the role Compose gives `Color.Unspecified`. winia's
    /// `Color` has no unspecified variant, so the absence is carried by the `Option` instead of by a
    /// sentinel colour a caller could legitimately want to paint — the same contract
    /// `CheckboxColors::copy` uses (`docs/checkbox.md` section 5).
    #[allow(clippy::too_many_arguments)]
    pub fn copy(
        &self,
        container: Option<crate::graphics::Color>,
        label: Option<crate::graphics::Color>,
        leading_icon: Option<crate::graphics::Color>,
        trailing_icon: Option<crate::graphics::Color>,
        disabled_container: Option<crate::graphics::Color>,
        disabled_label: Option<crate::graphics::Color>,
        disabled_leading_icon: Option<crate::graphics::Color>,
        disabled_trailing_icon: Option<crate::graphics::Color>,
    ) -> Self {
        Self {
            container: container.unwrap_or(self.container),
            label: label.unwrap_or(self.label),
            leading_icon: leading_icon.unwrap_or(self.leading_icon),
            trailing_icon: trailing_icon.unwrap_or(self.trailing_icon),
            disabled_container: disabled_container.unwrap_or(self.disabled_container),
            disabled_label: disabled_label.unwrap_or(self.disabled_label),
            disabled_leading_icon: disabled_leading_icon.unwrap_or(self.disabled_leading_icon),
            disabled_trailing_icon: disabled_trailing_icon.unwrap_or(self.disabled_trailing_icon),
        }
    }
}

// ═══════════════════════════════════════════════════════════
// SelectableChipColors — selectable colour set (Filter/Input)
// ═══════════════════════════════════════════════════════════

/// Selectable chip colour set (Filter/Input — selected/unselected two-state;
/// mirrors material3's SelectableChipColors).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectableChipColors {
    pub container: crate::graphics::Color,
    pub label: crate::graphics::Color,
    pub leading_icon: crate::graphics::Color,
    pub trailing_icon: crate::graphics::Color,
    pub selected_container: crate::graphics::Color,
    pub selected_label: crate::graphics::Color,
    pub selected_leading_icon: crate::graphics::Color,
    pub selected_trailing_icon: crate::graphics::Color,
    pub disabled_container: crate::graphics::Color,
    pub disabled_label: crate::graphics::Color,
    pub disabled_selected_container: crate::graphics::Color,
    /// The disabled leading icon — `disabledLeadingIconColor` (Compose's selectable set has it per
    /// state; winia keeps ONE disabled icon pair, taken when the chip is disabled either way).
    pub disabled_leading_icon: crate::graphics::Color,
    /// The disabled trailing icon — `disabledTrailingIconColor`.
    pub disabled_trailing_icon: crate::graphics::Color,
}

impl SelectableChipColors {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        container: crate::graphics::Color,
        label: crate::graphics::Color,
        leading_icon: crate::graphics::Color,
        trailing_icon: crate::graphics::Color,
        selected_container: crate::graphics::Color,
        selected_label: crate::graphics::Color,
        selected_leading_icon: crate::graphics::Color,
        selected_trailing_icon: crate::graphics::Color,
        disabled_container: crate::graphics::Color,
        disabled_label: crate::graphics::Color,
        disabled_selected_container: crate::graphics::Color,
        disabled_leading_icon: crate::graphics::Color,
        disabled_trailing_icon: crate::graphics::Color,
    ) -> Self {
        Self {
            container,
            label,
            leading_icon,
            trailing_icon,
            selected_container,
            selected_label,
            selected_leading_icon,
            selected_trailing_icon,
            disabled_container,
            disabled_label,
            disabled_selected_container,
            disabled_leading_icon,
            disabled_trailing_icon,
        }
    }

    /// A copy with some slots replaced — material3's `SelectableChipColors.copy(..)`.
    ///
    /// `None` means "keep the source value" (Compose's `Color.Unspecified`), the same contract
    /// [`ChipColors::copy`] and `CheckboxColors::copy` use.
    #[allow(clippy::too_many_arguments)]
    pub fn copy(
        &self,
        container: Option<crate::graphics::Color>,
        label: Option<crate::graphics::Color>,
        leading_icon: Option<crate::graphics::Color>,
        trailing_icon: Option<crate::graphics::Color>,
        selected_container: Option<crate::graphics::Color>,
        selected_label: Option<crate::graphics::Color>,
        selected_leading_icon: Option<crate::graphics::Color>,
        selected_trailing_icon: Option<crate::graphics::Color>,
        disabled_container: Option<crate::graphics::Color>,
        disabled_label: Option<crate::graphics::Color>,
        disabled_selected_container: Option<crate::graphics::Color>,
        disabled_leading_icon: Option<crate::graphics::Color>,
        disabled_trailing_icon: Option<crate::graphics::Color>,
    ) -> Self {
        Self {
            container: container.unwrap_or(self.container),
            label: label.unwrap_or(self.label),
            leading_icon: leading_icon.unwrap_or(self.leading_icon),
            trailing_icon: trailing_icon.unwrap_or(self.trailing_icon),
            selected_container: selected_container.unwrap_or(self.selected_container),
            selected_label: selected_label.unwrap_or(self.selected_label),
            selected_leading_icon: selected_leading_icon.unwrap_or(self.selected_leading_icon),
            selected_trailing_icon: selected_trailing_icon.unwrap_or(self.selected_trailing_icon),
            disabled_container: disabled_container.unwrap_or(self.disabled_container),
            disabled_label: disabled_label.unwrap_or(self.disabled_label),
            disabled_selected_container: disabled_selected_container
                .unwrap_or(self.disabled_selected_container),
            disabled_leading_icon: disabled_leading_icon.unwrap_or(self.disabled_leading_icon),
            disabled_trailing_icon: disabled_trailing_icon.unwrap_or(self.disabled_trailing_icon),
        }
    }
}

// ═══════════════════════════════════════════════════════════
// Stylings — one per colour set (`docs/component-authoring.md` §6.1)
// ═══════════════════════════════════════════════════════════

/// The mutable view a [`ChipStyling`] writes into; starts from the theme's derivation.
///
/// The non-selectable chip's set: assist / suggestion and their elevated forms. Its outline colour
/// travels with it because it is derived from the theme too — a styling that recolours the container
/// usually wants the 1 dp outline to follow, and the two disabled roles are separate slots.
pub struct ChipStylingScope {
    pub theme: crate::theme::ThemeColors,
    /// Whether the palette in scope is dark (see `ButtonStylingScope::is_dark`).
    pub is_dark: bool,
    pub colors: ChipColors,
    /// The 1 dp outline of the enabled, unselected chip — `Outline` for assist/suggestion. An elevated
    /// variant draws no outline, so this only matters if the caller adds one.
    pub border: crate::graphics::Color,
    /// The disabled outline — `OnSurface` at `DISABLED_OUTLINE_OPACITY`.
    pub disabled_border: crate::graphics::Color,
}

impl ChipStylingScope {
    pub fn container(&mut self, color: crate::graphics::Color) {
        self.colors.container = color;
    }
    pub fn label(&mut self, color: crate::graphics::Color) {
        self.colors.label = color;
    }
    pub fn leading_icon(&mut self, color: crate::graphics::Color) {
        self.colors.leading_icon = color;
    }
    pub fn trailing_icon(&mut self, color: crate::graphics::Color) {
        self.colors.trailing_icon = color;
    }
    /// The disabled pair, which travel together in every M3 role table: the container and the label.
    /// The two disabled ICON slots stay separate (`disabled_leading_icon` / `disabled_trailing_icon`).
    pub fn disabled(&mut self, container: crate::graphics::Color, label: crate::graphics::Color) {
        self.colors.disabled_container = container;
        self.colors.disabled_label = label;
    }
    pub fn disabled_leading_icon(&mut self, color: crate::graphics::Color) {
        self.colors.disabled_leading_icon = color;
    }
    pub fn disabled_trailing_icon(&mut self, color: crate::graphics::Color) {
        self.colors.disabled_trailing_icon = color;
    }
    /// The enabled outline colour.
    pub fn border(&mut self, color: crate::graphics::Color) {
        self.border = color;
    }
    /// The disabled outline colour.
    pub fn disabled_border(&mut self, color: crate::graphics::Color) {
        self.disabled_border = color;
    }
    /// Replace the whole set at once.
    pub fn colors(&mut self, colors: ChipColors) {
        self.colors = colors;
    }
}

/// One styling for the non-selectable chip class.
pub type ChipStyling = crate::components::component_styles::Styling<ChipStylingScope>;

/// The mutable view a [`SelectableChipStyling`] writes into; starts from the theme's derivation.
///
/// The selectable chip's set: filter / input and the elevated filter. It is a SEPARATE class from
/// [`ChipStylingScope`] because it carries the `selected` half — a caller restyling a filter chip's
/// selected fill must not touch what a suggestion chip paints.
pub struct SelectableChipStylingScope {
    pub theme: crate::theme::ThemeColors,
    pub is_dark: bool,
    pub colors: SelectableChipColors,
    /// The 1 dp outline of the enabled, unselected chip — `Outline variant`.
    pub border: crate::graphics::Color,
    /// The disabled outline — `OnSurface` at `DISABLED_OUTLINE_OPACITY`.
    pub disabled_border: crate::graphics::Color,
}

impl SelectableChipStylingScope {
    pub fn container(&mut self, color: crate::graphics::Color) {
        self.colors.container = color;
    }
    pub fn label(&mut self, color: crate::graphics::Color) {
        self.colors.label = color;
    }
    pub fn leading_icon(&mut self, color: crate::graphics::Color) {
        self.colors.leading_icon = color;
    }
    pub fn trailing_icon(&mut self, color: crate::graphics::Color) {
        self.colors.trailing_icon = color;
    }
    /// The selected pair: the fill and its label. `selected` also detaches the outline, which is the
    /// variant rule and not a colour.
    pub fn selected(&mut self, container: crate::graphics::Color, label: crate::graphics::Color) {
        self.colors.selected_container = container;
        self.colors.selected_label = label;
    }
    pub fn selected_leading_icon(&mut self, color: crate::graphics::Color) {
        self.colors.selected_leading_icon = color;
    }
    pub fn selected_trailing_icon(&mut self, color: crate::graphics::Color) {
        self.colors.selected_trailing_icon = color;
    }
    /// The disabled-unselected pair.
    pub fn disabled(&mut self, container: crate::graphics::Color, label: crate::graphics::Color) {
        self.colors.disabled_container = container;
        self.colors.disabled_label = label;
    }
    /// The disabled-SELECTED fill (`OnSurface` at 12 % by default); the label stays the disabled one.
    pub fn disabled_selected_container(&mut self, color: crate::graphics::Color) {
        self.colors.disabled_selected_container = color;
    }
    pub fn disabled_leading_icon(&mut self, color: crate::graphics::Color) {
        self.colors.disabled_leading_icon = color;
    }
    pub fn disabled_trailing_icon(&mut self, color: crate::graphics::Color) {
        self.colors.disabled_trailing_icon = color;
    }
    /// The enabled outline colour.
    pub fn border(&mut self, color: crate::graphics::Color) {
        self.border = color;
    }
    /// The disabled outline colour.
    pub fn disabled_border(&mut self, color: crate::graphics::Color) {
        self.disabled_border = color;
    }
    /// Replace the whole set at once.
    pub fn colors(&mut self, colors: SelectableChipColors) {
        self.colors = colors;
    }
}

/// One styling for the selectable chip class (filter / input).
pub type SelectableChipStyling =
    crate::components::component_styles::Styling<SelectableChipStylingScope>;

/// Everything the non-selectable chip resolves from the theme plus the styling: its colour set, and
/// the two outline colours the enabled/disabled split reads.
///
/// The outline travels WITH the colours because it is derived from the theme too — `Outline` when
/// enabled, `OnSurface` at 12 % when not. Its WIDTH is a variant rule (flat 1 dp, elevated none,
/// selected none for the selectable set) and stays with the variant, not here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipVisual {
    pub colors: ChipColors,
    pub border: crate::graphics::Color,
    pub disabled_border: crate::graphics::Color,
}

/// The non-selectable chip's appearance for `theme` and `variant`, with the [`ChipStyling`] in scope
/// applied on top when there is one.
///
/// This is the ONE place the precedence (explicit parameter > styling > theme) is decided for this
/// class, so `Chip::build` must resolve through it — calling `ChipDefaults::assist_chip_colors`
/// directly would silently ignore every styling.
pub fn chip_visual_with_styles(
    theme: &crate::theme::ThemeColors,
    variant: ChipVariant,
) -> ChipVisual {
    let colors = match variant {
        ChipVariant::ElevatedAssist => ChipDefaults::elevated_assist_chip_colors(theme),
        ChipVariant::ElevatedSuggestion => ChipDefaults::elevated_suggestion_chip_colors(theme),
        ChipVariant::Suggestion => ChipDefaults::suggestion_chip_colors(theme),
        _ => ChipDefaults::assist_chip_colors(theme),
    };
    let mut visual = ChipVisual {
        colors,
        border: theme.outline,
        disabled_border: ChipDefaults::disabled_outline(theme),
    };
    let styles = crate::components::component_styles::current_component_styles();
    if let Some(styling) = styles.get::<ChipStyling>() {
        let mut scope = ChipStylingScope {
            theme: *theme,
            is_dark: crate::components::component_styles::palette_is_dark(theme),
            colors: visual.colors,
            border: visual.border,
            disabled_border: visual.disabled_border,
        };
        styling.apply(&mut scope);
        visual.colors = scope.colors;
        visual.border = scope.border;
        visual.disabled_border = scope.disabled_border;
    }
    visual
}

/// Everything the selectable chip resolves from the theme plus the styling, mirroring [`ChipVisual`]
/// for the `selected` half. Its outline when enabled is `Outline variant`, not `Outline`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectableChipVisual {
    pub colors: SelectableChipColors,
    pub border: crate::graphics::Color,
    pub disabled_border: crate::graphics::Color,
}

/// The selectable chip's appearance, with the [`SelectableChipStyling`] in scope applied on top.
pub fn selectable_chip_visual_with_styles(
    theme: &crate::theme::ThemeColors,
    variant: ChipVariant,
) -> SelectableChipVisual {
    let colors = match variant {
        ChipVariant::ElevatedFilter => ChipDefaults::elevated_selectable_chip_colors(theme),
        ChipVariant::Input => ChipDefaults::input_chip_colors(theme),
        _ => ChipDefaults::selectable_chip_colors(theme),
    };
    let mut visual = SelectableChipVisual {
        colors,
        border: theme.outline_variant,
        disabled_border: ChipDefaults::disabled_outline(theme),
    };
    let styles = crate::components::component_styles::current_component_styles();
    if let Some(styling) = styles.get::<SelectableChipStyling>() {
        let mut scope = SelectableChipStylingScope {
            theme: *theme,
            is_dark: crate::components::component_styles::palette_is_dark(theme),
            colors: visual.colors,
            border: visual.border,
            disabled_border: visual.disabled_border,
        };
        styling.apply(&mut scope);
        visual.colors = scope.colors;
        visual.border = scope.border;
        visual.disabled_border = scope.disabled_border;
    }
    visual
}

// ═══════════════════════════════════════════════════════════
// ChipDefaults — default values (aligned with the M3 specs tokens)
// ═══════════════════════════════════════════════════════════

pub struct ChipDefaults;

impl ChipDefaults {
    pub const HEIGHT: f32 = 32.0; // Container height 32dp
    pub const CORNER_RADIUS: f32 = 8.0; // Shape 8dp corner radius
    pub const PADDING_NO_ICON: f32 = 16.0; // Horizontal padding 16dp without icon
    pub const PADDING_WITH_ICON: f32 = 8.0; // Horizontal padding 8dp with icon
    /// The specs page's input chip diagram: "left padding for avatar 4dp, right padding for avatar 8dp"
    /// (the avatar sits closer to the leading edge than an icon does).
    pub const INPUT_AVATAR_LEFT_PADDING: f32 = 4.0;
    pub const ELEMENT_GAP: f32 = 8.0; // 8dp gap between elements
    pub const BORDER_WIDTH: f32 = 1.0; // 1dp border
    pub const AVATAR_SIZE: f32 = 24.0; // InputChip avatar 24dp
    /// The specs page: "avatar shape 12dp corner radius" — a rounded square, NOT a circle.
    pub const AVATAR_CORNER_RADIUS: f32 = 12.0;
    /// `FlatDisabledOutlineOpacity` / `FlatDisabledUnselectedOutlineOpacity` /
    /// `DisabledUnselectedOutlineOpacity` — every flat chip's disabled outline is `OnSurface` at 12 %.
    pub const DISABLED_OUTLINE_OPACITY: f32 = 0.12;
    /// `FlatDisabledSelectedContainerOpacity` (filter) / `DisabledSelectedContainerOpacity` (input) — a
    /// disabled SELECTED chip's container is `OnSurface` at 12 %, the same value as its outline.
    pub const DISABLED_SELECTED_CONTAINER_OPACITY: f32 = 0.12;
    /// `InputChipTokens.DisabledAvatarOpacity` — a disabled input chip's avatar is drawn at 38 %.
    /// Compose wraps the avatar in a `graphicsLayer { alpha = … }` for exactly this
    /// (`Chip.kt:1205-1215`); winia painted it at full opacity.
    pub const DISABLED_AVATAR_OPACITY: f32 = 0.38;

    /// The disabled outline's colour: `OnSurface` at `DISABLED_OUTLINE_OPACITY`.
    pub fn disabled_outline(theme: &crate::theme::ThemeColors) -> crate::graphics::Color {
        let alpha = (255.0 * Self::DISABLED_OUTLINE_OPACITY).round() as u8;
        crate::graphics::Color::from_argb(
            alpha,
            theme.on_surface.r,
            theme.on_surface.g,
            theme.on_surface.b,
        )
    }
    /// How long a chip fades between its container colours. A winia addition: M3's `Chip.kt` applies the colour
    /// directly. The shadow's gate reads this same animation (see `Chip::build`), so a chip whose container is
    /// transparent — or still on its way to being filled — shows no shadow.
    pub const CONTAINER_FADE_MILLIS: u64 = 180;
    /// The container alpha at which a shadow may be drawn at all. Below it the chip's background reads as
    /// transparent, and a shadow behind a transparent fill looks like a smudge rather than a lift.
    const SHADOW_OPAQUE_ALPHA: u8 = 250;

    /// `AssistChipDefaults.assistChipColors()` — the specs page's assist chip color roles: transparent
    /// container, label **On surface**, leading icon Primary, trailing icon On surface variant.
    ///
    /// A disabled chip's label and BOTH icons take `OnSurface` at the disabled opacity:
    /// `ChipsTokens.DisabledLabelTextColor` / `DisabledLeadingIconColor` / `DisabledTrailingIconColor`
    /// are all the `OnSurface` role.
    pub fn assist_chip_colors(theme: &crate::theme::ThemeColors) -> ChipColors {
        let disabled_on_surface = crate::graphics::Color::from_argb(
            97,
            theme.on_surface.r,
            theme.on_surface.g,
            theme.on_surface.b,
        );
        ChipColors {
            container: crate::graphics::Color::TRANSPARENT,
            label: theme.on_surface,
            leading_icon: theme.primary,
            trailing_icon: theme.on_surface_variant,
            disabled_container: crate::graphics::Color::TRANSPARENT,
            disabled_label: disabled_on_surface,
            disabled_leading_icon: disabled_on_surface,
            disabled_trailing_icon: disabled_on_surface,
        }
    }

    /// `SuggestionChipDefaults.suggestionChipColors()` — the same as the assist chip except that the label is
    /// **On surface variant** (the specs page lists that role for the suggestion chip).
    pub fn suggestion_chip_colors(theme: &crate::theme::ThemeColors) -> ChipColors {
        ChipColors {
            label: theme.on_surface_variant,
            ..Self::assist_chip_colors(theme)
        }
    }

    /// Selectable (Filter/Input) default colours: unselected **transparent + outline variant border**
    /// + onSurfaceVariant; selected secondaryContainer (fill) + onSecondaryContainer
    /// + 0 border (a fill means no border)
    pub fn selectable_chip_colors(theme: &crate::theme::ThemeColors) -> SelectableChipColors {
        let disabled_on_surface = crate::graphics::Color::from_argb(
            97,
            theme.on_surface.r,
            theme.on_surface.g,
            theme.on_surface.b,
        );
        SelectableChipColors {
            container: crate::graphics::Color::TRANSPARENT,
            label: theme.on_surface_variant,
            leading_icon: theme.primary,
            trailing_icon: theme.on_surface_variant,
            selected_container: theme.secondary_container,
            selected_label: theme.on_secondary_container,
            selected_leading_icon: theme.on_secondary_container,
            selected_trailing_icon: theme.on_secondary_container,
            disabled_container: crate::graphics::Color::TRANSPARENT,
            disabled_label: disabled_on_surface,
            // Both disabled icons are `OnSurface` at the disabled opacity — `FilterChipTokens` /
            // `InputChipTokens` `DisabledLeadingIconColor` / `DisabledTrailingIconColor`.
            disabled_leading_icon: disabled_on_surface,
            disabled_trailing_icon: disabled_on_surface,
            // A disabled SELECTED container is `OnSurface` at 12 % — `FlatDisabledSelectedContainerColor` /
            // `FlatDisabledSelectedContainerOpacity` (filter) and `DisabledSelectedContainerColor` /
            // `DisabledSelectedContainerOpacity` (input). winia painted 38 % here.
            disabled_selected_container: crate::graphics::Color::from_argb(
                (255.0 * Self::DISABLED_SELECTED_CONTAINER_OPACITY).round() as u8,
                theme.on_surface.r,
                theme.on_surface.g,
                theme.on_surface.b,
            ),
        }
    }

    /// `InputChipDefaults.inputChipColors()` — the filter chip's colours with one difference: the specs page
    /// gives an input chip's leading icon the **Primary** role, and `InputChipTokens.SelectedLeadingIconColor`
    /// says the same, so it stays Primary when the chip is selected (a filter chip's turns On secondary
    /// container).
    pub fn input_chip_colors(theme: &crate::theme::ThemeColors) -> SelectableChipColors {
        SelectableChipColors {
            selected_leading_icon: theme.primary,
            ..Self::selectable_chip_colors(theme)
        }
    }

    pub fn shape() -> Shape {
        Shape::RoundedRect {
            corner_radius: Self::CORNER_RADIUS,
        }
    }

    /// The elevated variants' container (`SurfaceContainerLow`, the specs page's "surface container low
    /// (optional)" role) and the disabled colours they come with.
    pub fn elevated_assist_chip_colors(theme: &crate::theme::ThemeColors) -> ChipColors {
        ChipColors {
            container: theme.surface_container_low,
            disabled_container: crate::graphics::Color::from_argb(
                31,
                theme.on_surface.r,
                theme.on_surface.g,
                theme.on_surface.b,
            ),
            ..Self::assist_chip_colors(theme)
        }
    }

    pub fn elevated_suggestion_chip_colors(theme: &crate::theme::ThemeColors) -> ChipColors {
        ChipColors {
            label: theme.on_surface_variant,
            ..Self::elevated_assist_chip_colors(theme)
        }
    }

    pub fn elevated_selectable_chip_colors(
        theme: &crate::theme::ThemeColors,
    ) -> SelectableChipColors {
        SelectableChipColors {
            container: theme.surface_container_low,
            disabled_container: crate::graphics::Color::from_argb(
                31,
                theme.on_surface.r,
                theme.on_surface.g,
                theme.on_surface.b,
            ),
            ..Self::selectable_chip_colors(theme)
        }
    }
}

// ═══════════════════════════════════════════════════════════
// ChipElevation — shadow elevations (six interaction states)
// ═══════════════════════════════════════════════════════════

/// A chip's shadow elevation per interaction state, in dp — material3's `ChipElevation` /
/// `SelectableChipElevation`, taken from the token LEVELS (`ElevationTokens`: Level0 0, Level1 1, Level2 3,
/// Level3 6, Level4 8).
///
/// winia draws a shadow ONLY while the container is opaque (see `Chip::build`): a chip whose background is
/// transparent shows nothing, whatever its token value says, because a shadow behind a transparent fill reads as
/// a smudge rather than a lift.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipElevation {
    pub default: f32,
    pub pressed: f32,
    pub focused: f32,
    pub hovered: f32,
    pub dragged: f32,
    pub disabled: f32,
}

impl ChipElevation {
    pub fn new(
        default: f32,
        pressed: f32,
        focused: f32,
        hovered: f32,
        dragged: f32,
        disabled: f32,
    ) -> Self {
        Self {
            default,
            pressed,
            focused,
            hovered,
            dragged,
            disabled,
        }
    }

    /// `assistChipElevation()` / `suggestionChipElevation()` / `inputChipElevation()`: flat (Level0) in every
    /// state, lifted to Level4 (8 dp) only while DRAGGED.
    pub fn flat() -> Self {
        Self::new(0.0, 0.0, 0.0, 0.0, 8.0, 0.0)
    }

    /// `filterChipElevation()`: like `flat()`, plus `FlatSelectedHoverContainerElevation` = Level1 (1 dp) on
    /// hover. It only shows while the chip is filled — an unselected filter chip's container is transparent.
    pub fn hover_lifting() -> Self {
        Self::new(0.0, 0.0, 0.0, 1.0, 8.0, 0.0)
    }

    /// The `Elevated*` variants: `ElevatedContainerElevation` Level1 (1 dp) at rest, pressed and focused,
    /// Level2 (3 dp) hovered, Level0 disabled, Level4 (8 dp) dragged.
    pub fn elevated() -> Self {
        Self::new(1.0, 1.0, 1.0, 3.0, 8.0, 0.0)
    }

    /// The elevation for a state snapshot, latest interaction first — the order the Button and Card use, since
    /// `animateElevation` resolves it from the last interaction.
    pub fn for_state(&self, state: &crate::input::interaction::ComponentState) -> f32 {
        if !state.enabled {
            self.disabled
        } else if state.dragged {
            self.dragged
        } else if state.pressed {
            self.pressed
        } else if state.hovered {
            self.hovered
        } else if state.focused {
            self.focused
        } else {
            self.default
        }
    }

    /// Every state is zero.
    pub fn is_flat(&self) -> bool {
        self.default <= 0.0
            && self.pressed <= 0.0
            && self.focused <= 0.0
            && self.hovered <= 0.0
            && self.dragged <= 0.0
            && self.disabled <= 0.0
    }

    /// What a chip actually paints: its state's elevation, or NOTHING while the container reads as transparent.
    ///
    /// A shadow behind a transparent fill looks like a smudge rather than a lift, so the alpha decides:
    /// `container_alpha` is the container colour the renderer is showing right now, which during the selection
    /// fade is the interpolated one — the transparent-to-filled direction therefore shows no shadow until the
    /// fill has arrived, and the filled-to-transparent direction drops it as soon as the fill starts leaving.
    pub fn shadow_for(
        state: &crate::input::interaction::ComponentState,
        container_alpha: u8,
        elevation: &ChipElevation,
    ) -> f32 {
        if Self::shadow_is_gated(container_alpha) {
            0.0
        } else {
            elevation.for_state(state)
        }
    }

    /// Whether the transparency rule above is what keeps the shadow down at this container alpha.
    ///
    /// The animation needs it to tell its two ways DOWN apart, because they want different specs: a fall the
    /// gate causes has to be this frame (the fill the shadow stood behind is already leaving), while a fall an
    /// interaction causes is Compose's outgoing spec. `shadow_for` is built on this, so the threshold exists
    /// once.
    pub fn shadow_is_gated(container_alpha: u8) -> bool {
        container_alpha < ChipDefaults::SHADOW_OPAQUE_ALPHA
    }
}

// ═══════════════════════════════════════════════════════════
// ChipVariant — variants
// ═══════════════════════════════════════════════════════════

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipVariant {
    /// Assist action (AssistChip)
    Assist,
    /// Filled + elevated assist chip (ElevatedAssistChip)
    ElevatedAssist,
    /// Filter (FilterChip)
    Filter,
    /// Filled + elevated filter chip (ElevatedFilterChip)
    ElevatedFilter,
    /// Input information (InputChip)
    Input,
    /// Suggestion (SuggestionChip)
    Suggestion,
    /// Filled + elevated suggestion chip (ElevatedSuggestionChip)
    ElevatedSuggestion,
}

impl ChipVariant {
    /// Filter and input chips carry a `selected` state.
    pub fn is_selectable(self) -> bool {
        matches!(
            self,
            ChipVariant::Filter | ChipVariant::ElevatedFilter | ChipVariant::Input
        )
    }

    /// The `Elevated*` variants: `SurfaceContainerLow` container and no outline by default.
    pub fn is_elevated(self) -> bool {
        matches!(
            self,
            ChipVariant::ElevatedAssist
                | ChipVariant::ElevatedFilter
                | ChipVariant::ElevatedSuggestion
        )
    }
}

// ═══════════════════════════════════════════════════════════
// Chip — unified entry point (variant decided by the constructor)
// ═══════════════════════════════════════════════════════════

/// The Chip component (mirrors material3's AssistChip/FilterChip/InputChip/SuggestionChip).
///
/// Construct with `Chip::assist/filter/input/suggestion`; visuals and defaults per variant:
/// - Assist/Suggestion: non-selectable (ChipColors) — `colors(ChipColors)`
/// - Filter/Input: selectable (SelectableChipColors) — `selectable_colors(...)`
pub struct Chip {
    variant: ChipVariant,
    selected: bool,
    label: Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>,
    on_click: std::sync::Arc<dyn Fn() + Send + Sync>,
    modifier: Modifier,
    enabled: bool,
    leading_icon: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    trailing_icon: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    avatar: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    shape: Shape,
    /// Non-selectable colour set (used by assist/suggestion)
    flat_colors: Option<ChipColors>,
    /// Selectable colour set (used by filter/input)
    selectable_colors: Option<SelectableChipColors>,
    /// Shadow elevation (`None` = the variant's token default; `ChipElevation?` upstream).
    elevation: Option<ChipElevation>,
    /// A caller-supplied interaction source (`interactionSource: MutableInteractionSource?` upstream). When it
    /// is absent the component remembers one of its own.
    interaction_source: Option<crate::input::interaction::MutableInteractionSource>,
    /// A caller-supplied border, overriding the variant's own (`border: BorderStroke?` / `ChipBorder?`
    /// upstream — every one of the seven entry points takes one).
    border: Option<ChipBorder>,
    /// The spacing between the chip's children inside its `Row` — material3's `horizontalArrangement`
    /// (`horizontalArrangement: Arrangement.Horizontal` upstream, `ChipDefaults::ELEMENT_GAP` = 8 dp when
    /// the caller says nothing).
    gap: Option<f32>,
}

/// A chip border — the material3 `BorderStroke` counterpart, what every `border` parameter upstream
/// resolves to. The shape comes from [`Chip::shape`], so this is just a width and a colour.
///
/// `width <= 0.0` means NO border, which is how Compose's `border = null` is spelled here: the modifier
/// is not attached at all, rather than attached with width 0 (a zero-width stroke still paints and leaves
/// a visible seam — see `build_chip`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipBorder {
    pub width: f32,
    pub color: crate::graphics::Color,
}

impl ChipBorder {
    pub fn new(width: f32, color: crate::graphics::Color) -> Self {
        Self { width, color }
    }

    /// No border at all — Compose's `border = null`.
    pub fn none() -> Self {
        Self {
            width: 0.0,
            color: crate::graphics::Color::TRANSPARENT,
        }
    }
}

impl Chip {
    /// Assist action chip (mirrors AssistChip)
    pub fn assist(
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::Assist, false, label, on_click)
    }

    /// Filled + elevated assist chip (mirrors ElevatedAssistChip)
    pub fn elevated_assist(
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::ElevatedAssist, false, label, on_click)
    }

    /// Filter chip (mirrors FilterChip) — toggles with `selected`
    pub fn filter(
        selected: bool,
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::Filter, selected, label, on_click)
    }

    /// Filled + elevated filter chip (mirrors ElevatedFilterChip)
    pub fn elevated_filter(
        selected: bool,
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::ElevatedFilter, selected, label, on_click)
    }

    /// Input chip (mirrors InputChip) — toggles with `selected` + avatar/trailing close button
    pub fn input(
        selected: bool,
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::Input, selected, label, on_click)
    }

    /// Suggestion chip (mirrors SuggestionChip)
    pub fn suggestion(
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::Suggestion, false, label, on_click)
    }

    /// Filled + elevated suggestion chip (mirrors ElevatedSuggestionChip)
    pub fn elevated_suggestion(
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::new(ChipVariant::ElevatedSuggestion, false, label, on_click)
    }

    fn new(
        variant: ChipVariant,
        selected: bool,
        label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            variant,
            selected,
            label: Box::new(label),
            on_click: std::sync::Arc::new(on_click),
            modifier: Modifier::new(),
            enabled: true,
            leading_icon: None,
            trailing_icon: None,
            avatar: None,
            shape: ChipDefaults::shape(),
            flat_colors: None,
            selectable_colors: None,
            elevation: None,
            interaction_source: None,
            border: None,
            gap: None,
        }
    }

    /// Append to the modifier chain, as every other component's setter does (`Button`, `Card`,
    /// `Badge`, …). Assigning (`self.modifier = m`) REPLACED: two calls kept only the last one, so a
    /// caller composing a chain across two `.modifier(..)` calls silently lost the first — measured
    /// `fill_max_width` then `fill_max_height`: `fill_w=false fill_h=true`.
    pub fn modifier(mut self, m: Modifier) -> Self {
        self.modifier = self.modifier.then(m);
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn shape(mut self, s: Shape) -> Self {
        self.shape = s;
        self
    }
    /// Non-selectable colour set (Assist/Suggestion)
    pub fn colors(mut self, c: ChipColors) -> Self {
        self.flat_colors = Some(c);
        self
    }
    /// Selectable colour set (Filter/Input)
    pub fn selectable_colors(mut self, c: SelectableChipColors) -> Self {
        self.selectable_colors = Some(c);
        self
    }
    /// Shadow elevation (`ChipElevation?`; `ChipElevation::flat()` removes it in the states that can show one).
    pub fn elevation(mut self, e: ChipElevation) -> Self {
        self.elevation = Some(e);
        self
    }
    /// A caller-supplied interaction source (`interactionSource: MutableInteractionSource?`), so a test or a
    /// parent component can put a state in place before the first composition — the same parameter every other
    /// clickable in winia exposes.
    pub fn interaction_source(
        mut self,
        source: crate::input::interaction::MutableInteractionSource,
    ) -> Self {
        self.interaction_source = Some(source);
        self
    }
    pub fn leading_icon(mut self, f: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.leading_icon = Some(Box::new(f));
        self
    }
    pub fn trailing_icon(
        mut self,
        f: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        self.trailing_icon = Some(Box::new(f));
        self
    }
    /// Avatar (InputChip — 24dp, 12dp corner radius)
    pub fn avatar(mut self, f: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.avatar = Some(Box::new(f));
        self
    }
    /// Suggestion icon (SuggestionChip's icon — equivalent to leading)
    pub fn icon(mut self, f: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.leading_icon = Some(Box::new(f));
        self
    }

    /// Override the border — material3's `border: BorderStroke?` / `ChipBorder?`, which every one of the
    /// seven entry points takes. Without it the border comes from the variant: `Outline` for a flat
    /// assist/suggestion chip, `Outline variant` for an unselected filter/input chip, and nothing for a
    /// selected chip or an `Elevated*` one.
    ///
    /// [`ChipBorder::none`] removes the border (`border = null` upstream).
    pub fn border(mut self, border: ChipBorder) -> Self {
        self.border = Some(border);
        self
    }

    /// The spacing between the chip's children — material3's `horizontalArrangement`
    /// (`horizontalArrangement: Arrangement.Horizontal` upstream; its default factory is
    /// `horizontalArrangement(spacing)`, which is what this takes). Default
    /// [`ChipDefaults::ELEMENT_GAP`] (8 dp), the specs page's gap between an icon and the label.
    ///
    /// Compose's arrangement also carries a DISTRIBUTION (`Start`, `Center`, …); a chip's children are
    /// always packed along the main axis and the container is sized to them, so only the spacing can
    /// change what gets painted. That is why this is a `f32` rather than an `Arrangement`.
    pub fn horizontal_arrangement(mut self, spacing: f32) -> Self {
        self.gap = Some(spacing.max(0.0));
        self
    }

    pub fn build(self, ctx: &mut ComposeCtx) {
        let theme = crate::theme::WiniaTheme::colors();
        let sel = self.selected;
        // Colour roles come from the M3 specs page (m3.material.io/components/chips/specs), one list per
        // variant: an assist chip's label is `On surface` and a suggestion chip's is `On surface variant`;
        // assist and suggestion outline with `Outline` while filter and input use `Outline variant`.
        //
        // A DISABLED chip's outline is `OnSurface` at 12 % — `FlatDisabledOutlineColor` /
        // `FlatDisabledOutlineOpacity` (assist, suggestion), `FlatDisabledUnselectedOutlineColor` / `…Opacity`
        // (filter) and `DisabledUnselectedOutlineColor` / `…Opacity` (input) — not the enabled role's colour.
        // Both outline colours come back from the `*_visual_with_styles` helpers below, with the colours they
        // belong beside.
        // The LEADING and TRAILING icons take different colour slots — M3 lists them separately in every
        // variant's color-role table (assist: leading Primary, trailing On surface variant). Both used to be
        // fed `icon_color`, so the three `trailing_icon` slots on the two colour structs were written by
        // `ChipDefaults` and then never read: a trailing icon painted the leading colour.
        //
        // The theme derivation and the styling in scope meet in ONE place per class
        // (`chip_visual_with_styles` / `selectable_chip_visual_with_styles`) — `docs/component-authoring.md`
        // §6.1: resolving through anything else would silently ignore every styling. The nesting is the
        // documented precedence, explicit parameter > styling > theme, with the explicit
        // `.colors(..)` / `.selectable_colors(..)` on the outside.
        let (
            container,
            label_color,
            leading_icon_color,
            trailing_icon_color,
            border_w,
            border_color,
        ) = match self.variant {
            ChipVariant::Assist
            | ChipVariant::ElevatedAssist
            | ChipVariant::Suggestion
            | ChipVariant::ElevatedSuggestion => {
                let visual = chip_visual_with_styles(&theme, self.variant);
                let c = self.flat_colors.unwrap_or(visual.colors);
                // A disabled chip reads its two icon colours from the DEDICATED slots (Compose's
                // `disabledLeadingIconContentColor` / `disabledTrailingIconContentColor`), which is what
                // lets a caller override them independently. Both default to `OnSurface` at the disabled
                // opacity, so the pixels are unchanged from when this reused `disabled_label`.
                let (container, label, leading, trailing) = if self.enabled {
                    (c.container, c.label, c.leading_icon, c.trailing_icon)
                } else {
                    (
                        c.disabled_container,
                        c.disabled_label,
                        c.disabled_leading_icon,
                        c.disabled_trailing_icon,
                    )
                };
                // A flat assist or suggestion chip outlines with `Outline`; the elevated variants carry no
                // outline by default. Disabled swaps in the 12 % `OnSurface` role above.
                let w = if self.variant.is_elevated() {
                    0.0
                } else {
                    ChipDefaults::BORDER_WIDTH
                };
                let colour = if self.enabled {
                    visual.border
                } else {
                    visual.disabled_border
                };
                (container, label, leading, trailing, w, colour)
            }
            ChipVariant::Filter | ChipVariant::ElevatedFilter | ChipVariant::Input => {
                let visual = selectable_chip_visual_with_styles(&theme, self.variant);
                let c = self.selectable_colors.unwrap_or(visual.colors);
                let (container, label, leading, trailing) = if !self.enabled {
                    // A disabled chip keeps its selected/unselected distinction: selected fills with the 12 %
                    // `OnSurface` role, unselected stays transparent and carries the outline instead. winia
                    // used the transparent one for both, so a disabled selected chip lost its fill entirely.
                    let container = if sel {
                        c.disabled_selected_container
                    } else {
                        c.disabled_container
                    };
                    (
                        container,
                        c.disabled_label,
                        c.disabled_leading_icon,
                        c.disabled_trailing_icon,
                    )
                } else if sel {
                    (
                        c.selected_container,
                        c.selected_label,
                        c.selected_leading_icon,
                        c.selected_trailing_icon,
                    )
                } else {
                    (c.container, c.label, c.leading_icon, c.trailing_icon)
                };
                // A selected chip draws no outline; unselected draws 1 dp of `Outline variant` (or the disabled
                // role above), and the elevated variants carry none by default.
                let w = if sel || self.variant.is_elevated() {
                    0.0
                } else {
                    ChipDefaults::BORDER_WIDTH
                };
                let colour = if self.enabled {
                    visual.border
                } else {
                    visual.disabled_border
                };
                (container, label, leading, trailing, w, colour)
            }
        };
        // A caller-supplied border WINS over the variant's own — material3's `border` parameter, which
        // every one of the seven entry points takes (`border: BorderStroke?` on Chip, `ChipBorder?` on
        // assist/suggestion). `ChipBorder::none()` is Compose's `border = null`: width 0 detaches the
        // modifier entirely in `build_chip`.
        let (border_w, border_color) = match self.border {
            Some(b) => (b.width.max(0.0), b.color),
            None => (border_w, border_color),
        };
        // Horizontal padding per the specs: 16dp without icon, 8dp with icon; 4dp left / 8dp right when an InputChip carries an avatar.
        let pad = match self.variant {
            ChipVariant::Input => {
                let left = if self.avatar.is_some() {
                    ChipDefaults::INPUT_AVATAR_LEFT_PADDING
                } else if self.leading_icon.is_some() {
                    ChipDefaults::PADDING_WITH_ICON
                } else {
                    ChipDefaults::PADDING_NO_ICON
                };
                let right = if self.trailing_icon.is_some() {
                    ChipDefaults::PADDING_WITH_ICON
                } else {
                    ChipDefaults::PADDING_NO_ICON
                };
                (left, right)
            }
            _ => {
                let has_icon = self.leading_icon.is_some() || self.trailing_icon.is_some();
                let p = if has_icon {
                    ChipDefaults::PADDING_WITH_ICON
                } else {
                    ChipDefaults::PADDING_NO_ICON
                };
                (p, p)
            }
        };
        let on_click = if self.enabled {
            Some(self.on_click.clone())
        } else {
            None
        };
        let leading = self.leading_icon;
        let trailing = self.trailing_icon;
        let avatar = self.avatar;
        let label = self.label;
        let gap = self.gap.unwrap_or(ChipDefaults::ELEMENT_GAP);
        // `InputChipTokens.DisabledAvatarOpacity`: a disabled input chip's avatar drops to 38 %. Compose
        // wraps the avatar in `graphicsLayer { alpha = … }` (`Chip.kt:1205-1215`); winia painted it at
        // full opacity, so a disabled chip's avatar looked enabled.
        let avatar_alpha = if self.enabled {
            1.0
        } else {
            ChipDefaults::DISABLED_AVATAR_OPACITY
        };

        // Shadow: `ChipElevation` resolves per interaction state (token level converted to dp), rising and
        // falling with the same `elevation_spec_for_pair` pairing rule as Button/Card; **but only drawn while the container is opaque** — behind a
        // transparent background a shadow reads as a dirty smudge, not elevation (explicit user request). The container colour animates, so "is it transparent" asks about the animated colour itself,
        // which also gives the transition behaviour: the shadow disappears immediately when the colour turns transparent, and reappears only after the colour has settled.
        let elevation = self.elevation.unwrap_or_else(|| match self.variant {
            ChipVariant::ElevatedAssist
            | ChipVariant::ElevatedFilter
            | ChipVariant::ElevatedSuggestion => ChipElevation::elevated(),
            // Only the FLAT filter chip reaches this arm: `ElevatedFilter` is matched above, and naming it
            // here too was an unreachable pattern the compiler reported on every build. The values are the
            // reference's either way — `filterChipElevation` lifts 1 dp on hover, `elevatedFilterChipElevation`
            // is the `Elevated*` set.
            ChipVariant::Filter => ChipElevation::hover_lifting(),
            _ => ChipElevation::flat(),
        });
        let container_anim = ctx.animate_color_as_state(
            container,
            crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                std::time::Duration::from_millis(ChipDefaults::CONTAINER_FADE_MILLIS),
                crate::animation::interpolator::EaseOutCubic::new(),
            )),
        );
        let interaction = self.interaction_source.clone().unwrap_or_else(|| {
            ctx.remember(crate::input::interaction::MutableInteractionSource::new)
                .get()
        });
        let state = interaction.state(self.enabled);
        let last_kind: crate::runtime::state::Backchannel<
            Option<crate::animation::ElevationInteraction>,
        > = ctx.remember_backchannel(|| None);
        let last_shadow: crate::runtime::state::Backchannel<f32> = ctx.remember_backchannel(|| 0.0);
        let elevation_anim = if elevation.is_flat() {
            None
        } else {
            // Reading the animated colour is what makes this build run on every colour frame, so the gate
            // releases on the frame the fill lands. `ChipElevation::shadow_for` holds the rule.
            let shown_colour = container_anim.get();
            let wanted = ChipElevation::shadow_for(&state, shown_colour.a, &elevation);
            let shown = last_shadow.peek();
            let to = state.elevation_interaction();
            let from = if state.enabled {
                last_kind.peek()
            } else {
                None
            };
            // The tracker records the CURRENT interaction on every change, so `from` is the kind the last
            // target came from — the half `elevation_spec_for_pair` keys its outgoing curve on. It matters for
            // a fall an interaction causes, and for a rise that carries no interaction kind (a lift caused by
            // the container becoming opaque), where the stale kind would otherwise pick the hover-outgoing
            // curve.
            last_kind.set(to);
            // Two different things push a chip's shadow down, and they want different specs:
            //  * the container going transparent under it — that has to be this frame: the fill the shadow
            //    stood behind is already leaving, and a lift with nothing under it reads as a smudge.
            //  * an interaction letting go — Compose's outgoing spec, 120–150 ms, the same pair rule Button
            //    and Card use (`material3/internal/Elevation.kt:51-61`). Keying every fall on `wanted <=
            //    shown` made hover-out a cut on a chip and a fade on the Button beside it.
            let spec = if wanted <= shown && ChipElevation::shadow_is_gated(shown_colour.a) {
                crate::animation::AnimationSpec::Snap(crate::animation::SnapSpec::default())
            } else {
                crate::animation::elevation_spec_for_pair(from, to).unwrap_or(
                    crate::animation::AnimationSpec::Snap(crate::animation::SnapSpec::default()),
                )
            };
            last_shadow.set(wanted);
            Some(ctx.animate_float_as_state(wanted, spec))
        };
        // The 48 dp touch target, as its OWN node around the visual box — Compose gets it from the clickable
        // `Surface` every variant is built on (`Chip.kt:3209`, `:3258`, `:3317`), whose `Box` applies
        // `Modifier.minimumInteractiveComponentSize()` for the clickable overloads
        // (`material3/Surface.kt:225`; the node is at `material3/InteractiveComponentSize.kt:98-140`). So a
        // chip reserves 48 dp on both axes with its 32 dp box centred inside, and it does so whether or not
        // it is enabled: `Surface` applies the modifier unconditionally on the `onClick` overloads.
        //
        // A wrapper node rather than one more element on the chip's own chain, for two reasons:
        //  * winia decides a chain's size across the whole chain, so a `minimum_interactive_size` next to
        //    `min_height(32)` is not what decides the box here — measured on a `Stack`, the two orderings
        //    both resolved 48, but on the chip's chain the 32 dp box must stay the VISUAL size, and a single
        //    node cannot be both 48 (touch) and 32 (paint).
        //  * the renderer insets a grown node's paint back to `minimum_interactive_content`, which it only
        //    publishes when the chain carries a FULLY declared size pair (`measure/engine.rs:1380-1385`).
        //    A chip's width follows its label, so `fixed_size()` is `None` and nothing would be published —
        //    `paint_rect` would be the whole node and the container would be painted as a 48 dp block.
        //    Keeping the growth on an outer node leaves the chip's own box the thing that paints.
        //
        // The parameters are staged HERE, before the wrapper's group starts, because that group's content is
        // where `build_chip` runs: if the wrapper Skips, the inner group never enters and no colour change
        // reaches it no matter what the inner group declares. `build_chip` keeps its own declarations for the
        // inner group's sake (a Clean inner slot with equal params would otherwise stay on the old colours).
        //
        // `container` and `border_color` are declared for the same reason the content colours are — and
        // because a CLASS STYLING is global rather than a field of this builder. Without them a styling that
        // moves the container colour would be invisible: the wrapper's group compares only what is declared
        // here, finds nothing changed, Skips, and the chip keeps painting the fill it composed with.
        ctx.changed(&container);
        ctx.changed(&border_color);
        ctx.changed(&label_color);
        ctx.changed(&leading_icon_color);
        ctx.changed(&trailing_icon_color);
        ctx.changed(&gap);
        ctx.changed(&self.enabled);
        // The wrapper IS the node a parent measures, so it takes the parent-data half of the caller's chain
        // (`weight`, `align`, …) while the visual half stays on the chip's own box — the same division
        // `Button` and `Card` make, and for the same reason: a `Row` reads its DIRECT child's modifier. A
        // weighted chip would otherwise collapse to its touch target.
        let (parent_data, visual) = self.modifier.split_parent_data();
        let wrapper = parent_data.then(Modifier::new().minimum_interactive_component_size());
        crate::layout::components::build_container(
            ctx,
            wrapper,
            // `propagate_min_constraints`: the wrapper IS the measured node, so a parent that FORCES a width
            // on the chip has to get a box that width — the inner box keeps hugging its content otherwise,
            // and the ripple, the outline and the fill would stop agreeing on how wide the chip is.
            crate::layout::BoxLayout::new()
                .alignment(crate::layout::Alignment::Center)
                .propagate_min_constraints(true),
            |ctx| {
                build_chip(
                    ctx,
                    visual.padding_start(pad.0).padding_end(pad.1),
                    self.enabled,
                    container_anim,
                    interaction,
                    elevation_anim,
                    border_color,
                    border_w,
                    self.shape,
                    label_color,
                    leading_icon_color,
                    trailing_icon_color,
                    gap,
                    on_click,
                    // material3's roles: `Chip.kt:3209` gives the non-selectable chip `Role.Button`, and the
                    // selectable one `Role.Checkbox` (`:3258`, `:3317`, whose `Surface(selected = …)` publishes the
                    // selected state beside the role).
                    {
                        let mut config = crate::semantics::SemanticsConfig::new()
                            .role(if self.variant.is_selectable() {
                                crate::semantics::SemanticsRole::Checkbox
                            } else {
                                crate::semantics::SemanticsRole::Button
                            })
                            .merge_descendants(true)
                            .state(crate::semantics::SemanticsState::new().enabled(self.enabled));
                        if self.variant.is_selectable() {
                            config =
                                config.state(crate::semantics::SemanticsState::new().selected(sel));
                        }
                        config
                    },
                    move |ctx| {
                        // The `Row` is a restartable group of its own, and it compares only its OWN parameters
                        // (spacing, alignment) — none of which move when a colour does. Without these declarations
                        // the Row Skips, its content never runs, and neither `with_content_color` call below is
                        // even reached: the glyphs keep the tint they composed with. Measured with a probe that
                        // counted the leading-icon closure across three frames, with only `leading_icon` moving:
                        // before these two lines it ran ONCE (`seen=["101,143"]` on every frame); after them it
                        // re-ran and read the caller's new colour (`seen=["101,143","200,20"]`).
                        //
                        // The label colour does not need to be here — `ProvideContentColorTextStyle` sits in the
                        // outer group, and the outer group already declares `content_color` — but the two icon
                        // colours do, because their providers live inside THIS closure.
                        ctx.changed(&leading_icon_color);
                        ctx.changed(&trailing_icon_color);
                        // ⚠ The Row must be explicitly centred on the cross axis (the default Alignment::Start is top-aligned) —
                        // with an icon (18dp) the text would be top-aligned instead of vertically centred
                        crate::layout::components::Row::new()
                            .spacing(gap)
                            .alignment(crate::layout::Alignment::Center)
                            .build(ctx, |ctx| {
                                // The avatar takes PRECEDENCE over a leading icon, and only ONE of them is drawn:
                                // material3's `leadingContent` is
                                // `avatar != null -> avatar // An avatar takes precedence` (`Chip.kt:3528`).
                                // winia rendered both when a caller set them together, side by side — two leading
                                // slots where the reference has one. Measured before this: `icons painted = 2`.
                                match (avatar, leading) {
                                    (Some(av), _) => {
                                        // avatar 24dp, 12dp corner radius (specs: "avatar shape 12dp corner radius" — a rounded square, not a circle)
                                        crate::layout::components::Stack::new()
                                            .modifier(
                                                Modifier::new()
                                                    .size(
                                                        ChipDefaults::AVATAR_SIZE,
                                                        ChipDefaults::AVATAR_SIZE,
                                                    )
                                                    .clip(Shape::RoundedRect {
                                                        corner_radius:
                                                            ChipDefaults::AVATAR_CORNER_RADIUS,
                                                    })
                                                    // `graphicsLayer { alpha = … }` for the disabled case, as
                                                    // Compose does (`Chip.kt:1210`). `.alpha()` is a no-op at 1.0.
                                                    .alpha(avatar_alpha),
                                            )
                                            .build(ctx, |c| av(c));
                                    }
                                    (None, Some(ic)) => {
                                        crate::theme::WiniaTheme::with_content_color(
                                            leading_icon_color,
                                            ctx,
                                            |c| ic(c),
                                        );
                                    }
                                    (None, None) => {}
                                }
                                crate::theme::WiniaTheme::with_content_color(
                                    label_color,
                                    ctx,
                                    |c| label(c),
                                );
                                if let Some(ic) = trailing {
                                    crate::theme::WiniaTheme::with_content_color(
                                        trailing_icon_color,
                                        ctx,
                                        |c| ic(c),
                                    );
                                }
                            });
                    },
                );
            },
        );
    }
}

// ═══════════════════════════════════════════════════════════
// Internal shared chip container (shared by the 4 variants)
// ═══════════════════════════════════════════════════════════

/// Shared chip container: 32dp tall + shape background + border + clickable/ripple +
/// horizontal content layout (vertically centred).
#[allow(clippy::too_many_arguments)]
fn build_chip(
    ctx: &mut ComposeCtx,
    modifier: Modifier,
    enabled: bool,
    container_anim: crate::runtime::state::State<crate::graphics::Color>,
    interaction: crate::input::interaction::MutableInteractionSource,
    elevation_anim: Option<crate::runtime::state::State<f32>>,
    border_color: crate::graphics::Color,
    border_width: f32,
    shape: Shape,
    content_color: crate::graphics::Color,
    leading_icon_color: crate::graphics::Color,
    trailing_icon_color: crate::graphics::Color,
    gap: f32,
    on_click: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    semantics: crate::semantics::SemanticsConfig,
    content: impl FnOnce(&mut ComposeCtx),
) {
    // `start_restartable_group` compares a WHITELIST of parameters (`docs/component-authoring.md` §3.2) —
    // nothing is compared automatically. The three content colours are provided INSIDE the group through
    // `ProvideContentColorTextStyle`, so the modifier chain cannot carry them and every one of them has to be
    // declared here or a Clean slot Skips past the change.
    //
    // Declared BEFORE `next_key`, as `split_button` does (`ctx.changed(&direction); let key = …`): the
    // declaration has to land on the slot the group is about to start.
    //
    // Measured before this existed: a caller that moved only `leading_icon` (or only `trailing_icon`) saw the
    // glyph keep its old tint forever — 101,85,143 stayed 101,85,143 while the caller asked for (200,10,20).
    // The label colour moved by luck rather than design: an ENABLED chip attaches the ripple, whose colour is a
    // static `Dyn` that does enter `param_eq`, so the group re-entered for the label's sake and the icon change
    // rode along. A DISABLED chip attaches no ripple at all, so nothing pulled the group in and even the label
    // colour stayed stale.
    ctx.changed(&content_color);
    ctx.changed(&leading_icon_color);
    ctx.changed(&trailing_icon_color);
    // The `Row`'s spacing is built inside the content closure, but the closure only runs when THIS group
    // enters — so a spacing change has to be declared here as well, or `horizontal_arrangement(..)` on a
    // live chip would be ignored.
    ctx.changed(&gap);
    let key = ctx.next_key();
    // The background accepts a dynamic colour (`impl Into<BackgroundColor>`) evaluated per paint:
    // an animation tick advances the State and requests a redraw, so the renderer reads the latest
    // interpolated value. Passing `bg_anim.get()` — the VALUE — would freeze it at build time.
    let bg = container_anim.clone();
    let mut m = Modifier::new()
        .min_height(ChipDefaults::HEIGHT)
        .background(move || bg.peek(), shape);
    // ⚠ With a fill colour (selected/secondaryContainer etc.) the border must disappear (M3 semantics) —
    // at border_width=0 the border modifier is **not attached** (a 0-width line still gets drawn and is visible)
    if border_width > 0.0 {
        m = m.border(border_width, border_color, shape);
    }
    // The shadow goes through a graphics_layer dynamic closure: the animated value is read every frame at render time, and the shape follows the chip shape.
    if let Some(anim) = elevation_anim {
        m = m.graphics_layer(move || crate::graphics::GraphicsLayerParams {
            shadow_elevation: anim.peek(),
            shadow_shape: Some(shape),
            ..Default::default()
        });
    }
    if enabled && let Some(cb) = on_click {
        let cb2 = cb.clone();
        m = m
            .clickable_with_source(&interaction, move || cb2())
            .ripple_with_shape(&interaction, content_color, true, shape);
    }
    // Accessibility: one element per chip (its label and icons are inside it), with the role the variant
    // carries and the state a reader needs — `selected` for a selectable chip, `enabled` for all of them.
    m = m.semantics(semantics);
    m = m.then(modifier);
    match ctx.start_restartable_group(
        key,
        m,
        crate::layout::BoxLayout::new().alignment(crate::layout::Alignment::Center),
    ) {
        GroupStatus::Skip => {}
        GroupStatus::Enter => {
            // The content colour and the label style in ONE call — they always travel together, and
            // one site is one slot position instead of two that have to agree about ordering.
            crate::components::text::ProvideContentColorTextStyle(
                content_color,
                crate::theme::WiniaTheme::typography().label_large,
                ctx,
                content,
            );
        }
    }
    ctx.end_restartable_group();
}

#[cfg(test)]
mod tests;
