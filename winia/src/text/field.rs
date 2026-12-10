//! The text field's container payload — what the `Modifier` chain carries and the renderer reads.
//!
//! `ModifierElement::TextFieldVisual` holds a `TextFieldVisual` payload, so the variant, the slot
//! roles, the colour set and the three render-time queries all have to be visible below the
//! component. The component keeps `TextField`, `TextFieldDefaults` and the constructors that turn a
//! `WiniaTheme` into a `TextFieldColors` — the design-system half.

/// Container shape — material3's `TextField` (filled) or `OutlinedTextField`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFieldVariant {
    /// A filled container with a bottom indicator (M3 `FilledTextField`, top corners 4 dp).
    Filled,
    /// No fill, an outline instead (M3 `OutlinedTextField`, all corners 4 dp).
    Outlined,
}

/// Compose material3's `TextFieldLabelPosition`: where the minimized label sits. `Attached` is
/// the legacy position (deprecated upstream): it renders as the border cutout on an outlined
/// field and as `Inside` on a filled one, so winia's default matches Compose's per-variant
/// defaults (Filled → Inside, Outlined → Cutout) without a separate default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextFieldLabelPosition {
    /// Legacy attached position: the minimized label rides the border and cuts a gap in it on
    /// outlined fields. `always_minimize` keeps it minimized even unfocused-and-empty (the
    /// placeholder can then show alongside); the alignments place the minimized/expanded label.
    Attached {
        always_minimize: bool,
        minimized_alignment: crate::layout::Alignment,
        expanded_alignment: crate::layout::Alignment,
    },
    /// The label stays inside the container; the outline stays continuous. A filled field looks the
    /// same in both positions because its label is already inside the container.
    Inside {
        is_always_minimized: bool,
        minimized_alignment: crate::layout::Alignment,
        expanded_alignment: crate::layout::Alignment,
    },
}

impl Default for TextFieldLabelPosition {
    fn default() -> Self {
        Self::attached()
    }
}

impl TextFieldLabelPosition {
    /// The legacy attached position with Compose's defaults (minimize only on focus/text, labels
    /// start-aligned).
    pub fn attached() -> Self {
        Self::Attached {
            always_minimize: false,
            minimized_alignment: crate::layout::Alignment::Start,
            expanded_alignment: crate::layout::Alignment::Start,
        }
    }

    /// The inside position with Compose's defaults.
    pub fn inside() -> Self {
        Self::Inside {
            is_always_minimized: false,
            minimized_alignment: crate::layout::Alignment::Start,
            expanded_alignment: crate::layout::Alignment::Start,
        }
    }

    /// Whether the label stays minimized even when the field is unfocused and empty.
    pub fn is_always_minimized(&self) -> bool {
        match self {
            Self::Attached { always_minimize, .. } => *always_minimize,
            Self::Inside {
                is_always_minimized, ..
            } => *is_always_minimized,
        }
    }

    /// Horizontal alignment of the minimized label within the text box.
    pub fn minimized_alignment(&self) -> crate::layout::Alignment {
        match self {
            Self::Attached {
                minimized_alignment, ..
            }
            | Self::Inside {
                minimized_alignment, ..
            } => *minimized_alignment,
        }
    }

    /// Horizontal alignment of the expanded (unfocused, empty) label within the text box.
    pub fn expanded_alignment(&self) -> crate::layout::Alignment {
        match self {
            Self::Attached {
                expanded_alignment, ..
            }
            | Self::Inside {
                expanded_alignment, ..
            } => *expanded_alignment,
        }
    }

    /// Whether this is the inside position (no border cutout).
    pub fn is_inside(&self) -> bool {
        matches!(self, Self::Inside { .. })
    }
}

/// M3 `TextFieldDefaults`: the shape and colour sets a field starts from.
pub struct TextFieldDefaults;

impl TextFieldDefaults {
    /// `TextFieldDefaults.shape` (`material3/TextFieldDefaults.kt`, `FilledShape`): M3's filled shape
    /// — 4 dp on the TOP corners only, so the field's bottom edge squares up against its indicator.
    pub fn shape() -> crate::graphics::Shape {
        Self::filled_shape()
    }

    /// The filled variant's container shape (M3 `FilledShape`).
    pub fn filled_shape() -> crate::graphics::Shape {
        crate::graphics::Shape::TopRoundedRect { radius: 4.0 }
    }

    /// The outlined variant's shape (M3 `OutlinedTextFieldDefaults.shape`): 4 dp on all corners.
    pub fn outlined_shape() -> crate::graphics::Shape {
        crate::graphics::Shape::RoundedRect { corner_radius: 4.0 }
    }

    /// `TextFieldDefaults.colors()` for the filled variant.
    pub fn filled_colors(theme: &crate::theme::ThemeColors) -> TextFieldColors {
        TextFieldColors::filled_from_theme(theme)
    }

    /// `TextFieldDefaults.colors()` for the outlined variant.
    pub fn outlined_colors(theme: &crate::theme::ThemeColors) -> TextFieldColors {
        TextFieldColors::outlined_from_theme(theme)
    }
}

// ── Component styling (docs/component-authoring.md section 6.1) ──

/// What a styling may change for a text field: the palette in scope plus the resolved
/// [`TextFieldColors`]. Mutating `colors` is the whole scope; a caller who wants a different
/// container, indicator or label colour sets it here instead of passing a whole colour set to one
/// field.
pub struct TextFieldStylingScope {
    pub theme: crate::theme::ThemeColors,
    /// Whether the palette in scope is dark, the usual branch inside a styling.
    pub is_dark: bool,
    pub colors: TextFieldColors,
}

impl TextFieldStylingScope {
    /// The container fill, focused or not (the Filled variant only; Outlined stays transparent).
    pub fn container(&mut self, color: crate::graphics::Color) {
        self.colors.container = color;
        self.colors.focused_container = color;
    }

    /// The input text colour, focused or not (both roles move together).
    pub fn text(&mut self, color: crate::graphics::Color) {
        self.colors.text = color;
        self.colors.focused_text = color;
    }

    /// The caret colour (the error caret keeps its own token).
    pub fn cursor(&mut self, color: crate::graphics::Color) {
        self.colors.cursor = color;
    }

    /// The bottom indicator or the outline, in its focused state.
    pub fn indicator(&mut self, color: crate::graphics::Color) {
        self.colors.indicator_focused = color;
        self.colors.indicator_unfocused = color;
    }

    /// The label in its focused state.
    pub fn label(&mut self, color: crate::graphics::Color) {
        self.colors.label_focused = color;
    }
}

pub type TextFieldStyling = crate::components::component_styles::Styling<TextFieldStylingScope>;

/// The colour set a field of `variant` builds with: the theme derivation with the styling in scope
/// applied on top. `TextField::build` resolves through this, so a styling is never silently ignored.
pub fn text_field_colors_with_styles(
    theme: &crate::theme::ThemeColors,
    variant: TextFieldVariant,
) -> TextFieldColors {
    let mut colors = match variant {
        TextFieldVariant::Filled => TextFieldColors::filled_from_theme(theme),
        TextFieldVariant::Outlined => TextFieldColors::outlined_from_theme(theme),
    };
    let styles = crate::components::component_styles::current_component_styles();
    if let Some(styling) = styles.get::<TextFieldStyling>() {
        let mut scope = TextFieldStylingScope {
            theme: *theme,
            is_dark: crate::components::component_styles::palette_is_dark(theme),
            colors,
        };
        styling.apply(&mut scope);
        colors = scope.colors;
    }
    colors
}

/// The M3 text-field state colours, matching `TextFieldDefaults.colors`.
///
/// Precedence: disabled > error > focused > unfocused.
#[derive(Debug, Clone, PartialEq)]
pub struct TextFieldColors {
    /// The input text colour when unfocused (M3 `unfocusedTextColor`).
    pub text: crate::graphics::Color,
    /// The input text colour when focused (M3 `focusedTextColor`).
    pub focused_text: crate::graphics::Color,
    pub disabled_text: crate::graphics::Color,
    /// The input text colour in the error state (M3 `errorTextColor`).
    pub error_text: crate::graphics::Color,
    /// Container fill when unfocused (used by `Filled`; `Outlined` stays transparent).
    pub container: crate::graphics::Color,
    /// Container fill when focused (M3 `focusedContainerColor`).
    pub focused_container: crate::graphics::Color,
    /// Container fill when disabled (M3 `disabledContainerColor`).
    pub disabled_container: crate::graphics::Color,
    /// Container fill in the error state (M3 `errorContainerColor`).
    pub error_container: crate::graphics::Color,
    /// The caret, when the field is not in error (see `error_cursor`).
    pub cursor: crate::graphics::Color,
    pub error_cursor: crate::graphics::Color,
    /// The bottom indicator or the outline.
    pub indicator_focused: crate::graphics::Color,
    pub indicator_unfocused: crate::graphics::Color,
    pub indicator_disabled: crate::graphics::Color,
    pub indicator_error: crate::graphics::Color,
    /// label
    pub label_focused: crate::graphics::Color,
    pub label_unfocused: crate::graphics::Color,
    pub label_disabled: crate::graphics::Color,
    pub label_error: crate::graphics::Color,
    /// placeholder
    pub placeholder: crate::graphics::Color,
    pub disabled_placeholder: crate::graphics::Color,
    /// Supporting text.
    pub supporting: crate::graphics::Color,
    pub disabled_supporting: crate::graphics::Color,
    pub error_supporting: crate::graphics::Color,
    /// The leading icon (onSurfaceVariant when idle, 38% when disabled, unchanged in error).
    pub leading_icon_focused: crate::graphics::Color,
    pub leading_icon_disabled: crate::graphics::Color,
    /// The trailing icon, which turns error-coloured in the error state.
    pub trailing_icon_focused: crate::graphics::Color,
    pub trailing_icon_disabled: crate::graphics::Color,
    pub trailing_icon_error: crate::graphics::Color,
    /// Prefix and suffix text (onSurfaceVariant, 38% when disabled).
    pub affix: crate::graphics::Color,
    pub disabled_affix: crate::graphics::Color,
}

/// What a child of the text-field container is for. `TextFieldLayout`'s policy places each role,
/// and the build order is fixed: leading -> label -> placeholder -> prefix -> input -> suffix ->
/// trailing, skipping whatever a given field does not carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextFieldSlotRole {
    /// The leading icon (M3's `leadingIcon`: 12 dp in, vertically centred, 16 dp from the text).
    Leading,
    /// The floating/expanded label; the policy interpolates its position.
    Label,
    /// Placeholder text, built only while the value is empty.
    Placeholder,
    /// The prefix, drawn before the text starts.
    Prefix,
    /// The input area — text, caret, selection and IME. The only interactive child.
    Input,
    /// The suffix, right aligned.
    Suffix,
    /// The trailing icon (12 dp from the right, vertically centred).
    Trailing,
    /// Composable supporting content below the container (Compose's `supportingText` when the
    /// caller supplies content instead of a plain string). The layout policy parks it 4 dp
    /// below the container bottom, aligned with the input text start.
    Supporting,
}

/// Walk up from a text-field input leaf to its `OffsetMapping`.
///
/// The `TextFieldVisual` element (which carries `offset_mapping`) sits on the CONTAINER's
/// modifier, not on the input leaf. Asking the leaf alone answers `None`, and the caller then
/// treats a DISPLAY offset as an EDITING offset: it writes it into the selection (where a 3-byte
/// mask character makes `replace_range` panic past the end) or draws the caret in the wrong
/// place. So this follows the `parent_id` chain up to the first `TextFieldVisual`; a bare
/// `TextField` with no variant carries a `TextFieldOffsetMapping` element instead.
pub(crate) fn offset_mapping_for_node(
    nodes: &[crate::layout::node::LayoutNode],
    root: usize,
    idx: usize,
) -> Option<std::sync::Arc<dyn crate::text::transformation::OffsetMapping>> {
    use crate::modifier::ModifierElement;
    let mut cur = Some(idx);
    while let Some(i) = cur {
        for el in nodes[i].modifier.elements() {
            match el {
                ModifierElement::TextFieldVisual { offset_mapping, .. }
                    if offset_mapping.is_some() =>
                {
                    return offset_mapping.clone();
                }
                ModifierElement::TextFieldOffsetMapping { offset_mapping } => {
                    return Some(offset_mapping.clone());
                }
                _ => {}
            }
        }
        cur = nodes[i]
            .parent_id
            .and_then(|pid| crate::layout::node::find_node_by_id(nodes, root, pid));
    }
    None
}

/// Walk up from a text-field input leaf to the container's caret colour.
///
/// `cursor_color` lives on the container's `TextFieldVisual`, where the theme resolves primary vs
/// error at compose time. The input leaf carries nothing, so looking there alone falls back to the
/// text colour — not the M3 caret. Same walk as [`offset_mapping_for_node`].
pub(crate) fn text_field_visual_color(
    nodes: &[crate::layout::node::LayoutNode],
    root: usize,
    idx: usize,
) -> Option<crate::graphics::Color> {
    use crate::modifier::ModifierElement;
    let mut cur = Some(idx);
    while let Some(i) = cur {
        for el in nodes[i].modifier.elements() {
            if let ModifierElement::TextFieldVisual { cursor_color, .. } = el {
                return Some(*cursor_color);
            }
        }
        cur = nodes[i]
            .parent_id
            .and_then(|pid| crate::layout::node::find_node_by_id(nodes, root, pid));
    }
    None
}

/// Whether a text field's node should draw a caret, along the same parent chain [`text_field_visual_color`]
/// walks: material3's `showCursor = enabled && !readOnly && …`
/// (`foundation/text/CoreTextField.kt`). A read-only field keeps its focus — it stays selectable and
/// copyable — but shows no caret, where winia drew one whenever the field had focus.
///
/// Defaults to `true` when no visual element is found, which is the bare (variant-less) field: it has no
/// `readOnly` to consult, and has always drawn its caret.
pub(crate) fn text_field_show_cursor(
    nodes: &[crate::layout::node::LayoutNode],
    root: usize,
    idx: usize,
) -> bool {
    use crate::modifier::ModifierElement;
    let mut cur = Some(idx);
    while let Some(i) = cur {
        for el in nodes[i].modifier.elements() {
            if let ModifierElement::TextFieldVisual {
                enabled, read_only, ..
            } = el
            {
                return *enabled && !*read_only;
            }
        }
        cur = nodes[i]
            .parent_id
            .and_then(|pid| crate::layout::node::find_node_by_id(nodes, root, pid));
    }
    true
}
