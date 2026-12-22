use super::*;

pub struct TextField {
    pub(crate) value: State<TextFieldValue>,
    pub(crate) on_value_change: Box<dyn Fn(TextFieldValue) + Send + Sync>,
    /// Search action (cf. Compose IME `ImeAction.Search` → `onSearch`): fired when
    /// Enter is pressed in single-line mode. None = Enter is swallowed (status quo).
    pub(crate) on_search: Option<std::sync::Arc<dyn Fn(TextFieldValue) + Send + Sync>>,
    /// Which action the Enter/IME action key represents (Compose's `KeyboardOptions.imeAction`).
    pub(crate) ime_action: ImeAction,
    pub(crate) keyboard_type: KeyboardType,
    /// One callback per action (Compose's `KeyboardActions`).
    pub(crate) keyboard_actions: KeyboardActions,
    pub(crate) modifier: Modifier,
    pub(crate) font_size: Option<crate::unit::TextUnit>,
    /// The input's own text style (Compose's `textStyle`), merged over `typography.body_large`.
    pub(crate) text_style: Option<TextStyle>,
    /// Whether enabled (disabled: not focusable, ignores keyboard, visuals at 50% alpha — matches Compose enabled)
    pub(crate) enabled: bool,
    /// Read-only (focusable/selectable, not editable — editing keys are swallowed and do nothing, navigation keys are kept)
    pub(crate) read_only: bool,
    /// Placeholder text (shown when the value is empty — a composable content closure, e.g.
    /// `|ctx| { Text::new("Enter name").build(ctx); }`; built only when the show condition holds).
    /// The default text style is provided by TextField (LOCAL_TEXT_STYLE: on_surface_variant
    /// color + fade-in alpha) — the Text inside the closure needs no explicit style and may override it
    pub(crate) placeholder: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    /// Single-line mode (Enter is swallowed instead of inserting a newline — matches Compose singleLine)
    pub(crate) single_line: bool,
    /// Maximum line count (matches Compose maxLines, unlimited by default)
    pub(crate) max_lines: usize,
    /// Minimum line count (matches Compose minLines, default 1 — reserves space even when empty)
    pub(crate) min_lines: usize,
    /// Interaction source (None = remembered internally at build — matches Compose TextField's optional injection)
    pub(crate) interaction_source: Option<crate::input::interaction::MutableInteractionSource>,
    /// Hoisted scroll state (Compose's `scrollState`); `None` keeps the derived
    /// caret window. `Horizontal` wires on single-line fields, `Vertical` on multiline.
    pub(crate) scroll_state: Option<crate::components::text_field::TextFieldScrollState>,
    /// Error state (matches Compose isError — error colors for text/border, for state-based color lookup)
    pub(crate) is_error: bool,
    /// Container variant (None = no container visuals — bare input; Filled/Outlined align with M3)
    pub(crate) variant: Option<TextFieldVariant>,
    /// State colors (None = generated from the theme per variant — M3 defaults)
    pub(crate) colors: Option<TextFieldColors>,
    /// Container shape; `None` uses `TextFieldDefaults::shape()` (a 4 dp rounded rectangle).
    pub(crate) shape: Option<crate::graphics::Shape>,
    /// Content padding `(start, top, end, bottom)` — Compose's `contentPadding`; `None` uses the M3
    /// per-variant values. Resolved to logical pixels when the field builds.
    pub(crate) content_padding: Option<(
        crate::layout::Dimension,
        crate::layout::Dimension,
        crate::layout::Dimension,
        crate::layout::Dimension,
    )>,
    /// Floating label (floats to the container top when focused or non-empty; composable content closure — text-field-v2
    /// containerization: child nodes are positioned by TextFieldLayout, with the floating/expanded position animation controlled internally).
    /// The default text style is provided by TextField (LOCAL_TEXT_STYLE: expanded 16sp ↔ floating 12sp
    /// animated font size + on_surface_variant color) — the Text inside the closure needs no explicit size
    pub(crate) label: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    /// Where the minimized label sits (Compose's `labelPosition`). `Attached` (the default) floats
    /// the outlined label into the border cutout; `Inside` keeps it inside the container, so the
    /// outline stays continuous. A filled field is unchanged (its label is inside either way).
    pub(crate) label_position: TextFieldLabelPosition,
    /// Compose's `onTextLayout` for the input paragraph: line count, size, overflow and the
    /// baselines, fired after every measure of the input text (not of the decorated container).
    /// Runs inside the measure pass, as Compose's callback does: do not recompose from it.
    pub(crate) on_text_layout:
        Option<std::sync::Arc<dyn Fn(&crate::text::TextLayoutResult) + Send + Sync>>,
    /// The richer `onTextLayout`: the snapshot plus the borrowed paragraph for the per-line
    /// queries (`getLineForOffset`, `getCursorRect`, `getBoundingBox`, …).
    pub(crate) on_text_layout_layout: Option<
        std::sync::Arc<
            dyn Fn(&crate::text::TextLayoutResult, &crate::text::TextLayout<'_>) + Send + Sync,
        >,
    >,
    /// Supporting text (12sp, outside the container bottom)
    pub(crate) supporting_text: Option<String>,
    /// Compose's composable `supportingText` content, drawn below the container. When set it
    /// wins over `supporting_text` (the string form stays a convenience for the common case).
    pub(crate) supporting_content: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    /// Visual transformation (password masking / formatted input — matches Compose visualTransformation;
    /// None = identity)
    pub(crate) visual_transformation:
        Option<std::sync::Arc<dyn crate::text::transformation::VisualTransformation>>,
    /// Input transformation (matches Compose `inputTransformation`): rewrites or rejects a user
    /// edit before it is committed; `None` = identity.
    pub(crate) input_transformation: Option<InputTransformation>,
    /// Leading icon (M3 leadingIcon — composable content closure: vertically centered with a 12dp inset,
    /// 16dp gap to the text)
    pub(crate) leading_icon: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    /// Trailing icon (M3 trailingIcon — vertically centered, 12dp from the right)
    pub(crate) trailing_icon: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    /// Prefix (before the input text — composable content closure)
    pub(crate) prefix: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
    /// Suffix (right-aligned — composable content closure)
    pub(crate) suffix: Option<Box<dyn FnOnce(&mut ComposeCtx) + Send + Sync>>,
}

impl TextField {
    /// Create a text input field (bound to the text state only).
    ///
    /// The value-change callback is ignored by default (`|_| {}`); to observe edits (controlled updates of external
    /// state), set `.on_value_change(f)` separately.
    pub fn new(value: State<TextFieldValue>) -> Self {
        Self {
            value,
            on_value_change: Box::new(|_| {}),
            on_search: None,
            ime_action: ImeAction::Default,
            keyboard_type: KeyboardType::Text,
            keyboard_actions: KeyboardActions::new(),
            modifier: Modifier::new(),
            font_size: None,
            text_style: None,
            enabled: true,
            read_only: false,
            placeholder: None,
            single_line: false,
            max_lines: usize::MAX,
            min_lines: 1,
            interaction_source: None,
            scroll_state: None,
            is_error: false,
            // Default M3 Filled container (aligned with the material3 TextField default variant) —
            // bare input (no container visuals) is chosen explicitly with .no_container()
            variant: Some(TextFieldVariant::Filled),
            colors: None,
            shape: None,
            content_padding: None,
            label: None,
            label_position: TextFieldLabelPosition::attached(),
            on_text_layout: None,
            on_text_layout_layout: None,
            supporting_text: None,
            supporting_content: None,
            visual_transformation: None,
            input_transformation: None,
            leading_icon: None,
            trailing_icon: None,
            prefix: None,
            suffix: None,
        }
    }

    /// Value-change callback (controlled update — syncs external state after edits; new ignores by default).
    /// The argument is the edited TextFieldValue (text/selection)
    pub fn on_value_change(mut self, f: impl Fn(TextFieldValue) + Send + Sync + 'static) -> Self {
        self.on_value_change = Box::new(f);
        self
    }

    /// Search action (cf. Compose `KeyboardActions(onSearch)` with forced
    /// `ImeAction.Search`): fired with the current value when Enter is pressed in
    /// single-line mode. Multi-line Enter still inserts newline.
    /// Which action the Enter key (or an IME action report) represents. Compose's
    /// `KeyboardOptions.imeAction`.
    /// The soft-keyboard flavour this field asks for (Compose's `KeyboardOptions.keyboardType`).
    /// Winia opens no soft keyboard, so this is stored API surface today.
    pub fn keyboard_type(mut self, keyboard_type: KeyboardType) -> Self {
        self.keyboard_type = keyboard_type;
        self
    }

    pub fn ime_action(mut self, action: ImeAction) -> Self {
        self.ime_action = action;
        self
    }

    /// The callbacks the action key fires, one per action. Compose's `KeyboardActions`.
    pub fn keyboard_actions(mut self, actions: KeyboardActions) -> Self {
        self.keyboard_actions = actions;
        self
    }

    pub fn on_search(mut self, f: impl Fn(TextFieldValue) + Send + Sync + 'static) -> Self {
        self.on_search = Some(std::sync::Arc::new(f));
        self
    }

    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = self.modifier.then(modifier);
        self
    }

    /// Set the font size (accepts .sp() / .px() / f32, default 14.sp())
    /// The input's text style, merged over the typography default (Compose's `textStyle`). A field
    /// it sets wins over `font_size`, which is the narrower convenience. Its colour, when set,
    /// wins over the per-state text colours in every state (M3's `textStyle.color.takeOrElse {
    /// colors.textColor(...) }`); leave it unset to use `colors`.
    pub fn text_style(mut self, style: TextStyle) -> Self {
        self.text_style = Some(style);
        self
    }

    pub fn font_size(mut self, size: impl Into<crate::unit::TextUnit>) -> Self {
        self.font_size = Some(size.into());
        self
    }

    /// Enabled state (disabled: not focusable, ignores keyboard, visuals at 50% alpha)
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Read-only (focusable/selectable, not editable — editing keys are swallowed and do nothing, navigation keys are kept)
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Placeholder text (shown when the value is empty — composable content closure; built only when the show condition holds).
    /// The default text style is provided by TextField (LOCAL_TEXT_STYLE: on_surface_variant
    /// color + fade-in alpha) — the Text inside the closure needs no explicit style
    pub fn placeholder(
        mut self,
        placeholder: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        self.placeholder = Some(Box::new(placeholder));
        self
    }

    /// Single-line mode (Enter is swallowed instead of inserting a newline — matches Compose singleLine)
    pub fn single_line(mut self, single_line: bool) -> Self {
        self.single_line = single_line;
        if single_line {
            self.max_lines = 1;
        }
        self
    }

    /// Maximum line count (unlimited by default — matches Compose maxLines)
    pub fn max_lines(mut self, max_lines: usize) -> Self {
        self.max_lines = max_lines;
        self
    }

    /// Minimum line count (default 1 — reserves space even when empty, matches Compose minLines)
    pub fn min_lines(mut self, min_lines: usize) -> Self {
        self.min_lines = min_lines;
        self
    }

    /// Inject an interaction source (hoisted — TextField emits its focus state to this source;
    /// if not passed, one is remembered internally)
    pub fn interaction_source(
        mut self,
        source: crate::input::interaction::MutableInteractionSource,
    ) -> Self {
        self.interaction_source = Some(source);
        self
    }

    /// Hoist the field's scroll state (Compose's `scrollState`): the caller observes
    /// and drives the horizontal offset of a single-line field through this handle,
    /// and the field reconciles it to keep the caret visible. Only a `Horizontal`
    /// state on a single-line field is wired; other configurations ignore the state
    /// (multiline overflow scrolls through the ancestor scroll container).
    pub fn scroll_state(
        mut self,
        state: crate::components::text_field::TextFieldScrollState,
    ) -> Self {
        self.scroll_state = Some(state);
        self
    }

    /// Error state (matches Compose isError — text/border use the error color when set)
    pub fn is_error(mut self, is_error: bool) -> Self {
        self.is_error = is_error;
        self
    }

    /// M3 Filled container (fill + bottom indicator — aligned with the material3 TextField default)
    pub fn filled(mut self) -> Self {
        self.variant = Some(TextFieldVariant::Filled);
        self
    }

    /// M3 Outlined container (border — aligned with material3 OutlinedTextField)
    pub fn outlined(mut self) -> Self {
        self.variant = Some(TextFieldVariant::Outlined);
        self
    }

    /// No container visuals (bare input — no background/border/indicator, just text + padding).
    /// The default is Filled; `.no_container()` opts into bare input explicitly (e.g. embedded in a card/
    /// custom container where the M3 chrome is unwanted). The visual transformation (visual_transformation)
    /// is unaffected (offset_mapping is mounted via TextFieldOffsetMapping)
    pub fn no_container(mut self) -> Self {
        self.variant = None;
        self
    }

    /// State colors (None = M3 defaults generated from the theme per variant)
    /// Container shape; defaults to M3's `TextFieldDefaults.shape()` (4 dp rounded).
    pub fn shape(mut self, shape: crate::graphics::Shape) -> Self {
        self.shape = Some(shape);
        self
    }

    /// Content padding `(start, top, end, bottom)` — Compose's `contentPadding`.
    ///
    /// Replaces the M3 per-variant values entirely: 16 horizontal (12 with icons), 24/8 top/bottom
    /// for a filled field with a label, 16/16 for outlined, 8 on a bare field. The text, affixes
    /// and icons follow it; the floating label's anchor is container-space, so a custom top padding
    /// does not move it. Each edge is a `Dimension`, resolved to logical pixels when the field
    /// builds (Compose's contentPadding is static; a `State` read here is a recomposition
    /// dependency, not a re-measure).
    pub fn content_padding<
        A: Into<crate::layout::Dimension>,
        B: Into<crate::layout::Dimension>,
        C: Into<crate::layout::Dimension>,
        D: Into<crate::layout::Dimension>,
    >(
        mut self,
        padding: (A, B, C, D),
    ) -> Self {
        self.content_padding = Some((
            padding.0.into(),
            padding.1.into(),
            padding.2.into(),
            padding.3.into(),
        ));
        self
    }

    pub fn colors(mut self, colors: TextFieldColors) -> Self {
        self.colors = Some(colors);
        self
    }

    /// Floating label (floats to the container top when focused or non-empty — composable content closure, e.g.
    /// `|ctx| { Text::new("Name").font_size(16.0).build(ctx); }`；
    /// the floating/expanded position animation is controlled internally by TextFieldLayout)
    /// The default text style is provided by TextField (LOCAL_TEXT_STYLE: expanded 16sp ↔ floating
    /// 12sp animated font size + state colors) — the Text inside the closure needs no explicit size
    pub fn label(mut self, label: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.label = Some(Box::new(label));
        self
    }

    /// Where the minimized label sits (Compose's `labelPosition`). `Attached` (the default) floats
    /// the outlined label into the border cutout; `Inside` keeps it inside the container, so the
    /// outline stays continuous. A filled field is unchanged (its label is inside either way).
    pub fn label_position(mut self, position: TextFieldLabelPosition) -> Self {
        self.label_position = position;
        self
    }

    /// Compose's `onTextLayout`: called after every measure of the input text with what it laid
    /// out to. The result is the INPUT paragraph's box, not the decorated container's: line count,
    /// `did_exceed_max_lines`, the overflow flags and the first/last baselines.
    ///
    /// It runs inside the measure pass (where Compose's does), so a callback that writes a `State`
    /// this field reads would recompose during measure; read data out instead. A closure built
    /// inline is a new parameter on every rebuild; use [`Self::on_text_layout_shared`] when the
    /// field rebuilds often.
    pub fn on_text_layout(
        mut self,
        callback: impl Fn(&crate::text::TextLayoutResult) + Send + Sync + 'static,
    ) -> Self {
        self.on_text_layout = Some(std::sync::Arc::new(callback));
        self
    }

    /// The same sink, shared: build the `Arc` once (e.g. with `ctx.remember`) and the parameter
    /// stays equal across rebuilds.
    pub fn on_text_layout_shared(
        mut self,
        callback: std::sync::Arc<dyn Fn(&crate::text::TextLayoutResult) + Send + Sync>,
    ) -> Self {
        self.on_text_layout = Some(callback);
        self
    }

    /// Compose's richer `onTextLayout`: the same snapshot plus a [`crate::text::TextLayout`] for
    /// the per-line queries Compose exposes on `TextLayoutResult` (`getLineForOffset`,
    /// `getLineRange`, `getCursorRect`, `getBoundingBox`, …). Fires at the same point as
    /// [`Self::on_text_layout`] and does not replace it.
    pub fn on_text_layout_with_layout(
        mut self,
        callback: impl Fn(&crate::text::TextLayoutResult, &crate::text::TextLayout<'_>)
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.on_text_layout_layout = Some(std::sync::Arc::new(callback));
        self
    }

    /// Supporting text (12sp outside the container bottom — aligned with M3 supportingText; error color when set)
    pub fn supporting_text(mut self, text: impl Into<String>) -> Self {
        self.supporting_text = Some(text.into());
        self
    }

    /// Compose's `supportingText` as content: arbitrary composables below the container,
    /// styled by default with the bodySmall token and the supporting colour for the state
    /// (disabled > error > unfocused). When set, it wins over [`Self::supporting_text`]. Only
    /// built on a filled/outlined field, like the string form. The content is cleared from
    /// semantics (decoration for this control), so unlike the string form it does not become
    /// the error description.
    pub fn supporting_text_content(
        mut self,
        content: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        self.supporting_content = Some(Box::new(content));
        self
    }

    /// Visual transformation (matches Compose `visualTransformation`) — password masking
    /// `PasswordTransformation`, formatted input (a custom OffsetMapping).
    /// Display text ≠ edit text; caret/selection/hit-testing convert through the OffsetMapping automatically
    pub fn visual_transformation(
        mut self,
        t: impl Into<std::sync::Arc<dyn crate::text::transformation::VisualTransformation>>,
    ) -> Self {
        self.visual_transformation = Some(t.into());
        self
    }

    /// Input transformation (matches Compose `inputTransformation`): rewrite or reject the edit
    /// about to be committed. Runs for keyboard edits, pasted text and committed IME edits; a
    /// preedit is not transformed (rewriting the composing run would desynchronise the IME).
    ///
    /// The closure receives the value BEFORE the edit and a mutable candidate; return `false` to
    /// drop the edit (Compose's `revertAllChanges()`).
    pub fn input_transformation(mut self, t: InputTransformation) -> Self {
        self.input_transformation = Some(t);
        self
    }

    /// Leading icon (M3 leadingIcon — composable content closure, e.g.
    /// `|ctx| { Icon::new(...).build(ctx); }`; vertically centered with a 12dp inset,
    /// 16dp gap to the text)
    pub fn leading_icon(
        mut self,
        icon: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        self.leading_icon = Some(Box::new(icon));
        self
    }

    /// Trailing icon (M3 trailingIcon — vertically centered, 12dp from the right)
    pub fn trailing_icon(
        mut self,
        icon: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> Self {
        self.trailing_icon = Some(Box::new(icon));
        self
    }

    /// Prefix ($, ￥, etc. — before the input text, composable content closure)
    pub fn prefix(mut self, text: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.prefix = Some(Box::new(text));
        self
    }

    /// Suffix (%, kg, etc. — right-aligned, composable content closure)
    pub fn suffix(mut self, text: impl FnOnce(&mut ComposeCtx) + Send + Sync + 'static) -> Self {
        self.suffix = Some(Box::new(text));
        self
    }

    /// Component methods via macro (new key system): the scope key = the call chain (16 fields, instance isolation) —
    /// internal remember/next_key numbered at compile time (fnv(call chain, statement id, index));
    /// slot_wrap! (macro_rules — macro scanning does not descend) numbers its internal next_key at runtime
    /// (injected build statements provide a stable base)
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        // Closure/branch-only params (invisible to modifier param_eq, whose
        // KbEvent arm always compares equal): declare them so a flip forces
        // the container group to Enter and rebuild kb_handler instead of
        // Skip-reusing the stale closure (docked-filter root cause).
        ctx.changed(&self.read_only);
        ctx.changed(&self.enabled);
        ctx.changed(&self.single_line);
        ctx.changed(&self.is_error);
        // Slots and their text are closures (not comparable, deliberately: a reused closure is the
        // price of Skip), but whether a slot EXISTS changes the tree and has to be declared.
        ctx.changed(&self.label.is_some());
        ctx.changed(&self.placeholder.is_some());
        ctx.changed(&self.prefix.is_some());
        ctx.changed(&self.suffix.is_some());
        ctx.changed(&self.leading_icon.is_some());
        ctx.changed(&self.trailing_icon.is_some());
        ctx.changed(&self.on_search.is_some());
        ctx.changed(&self.ime_action);
        ctx.changed(&self.keyboard_type);
        ctx.changed(&self.keyboard_actions.any_set());
        // Layout-only parameters the chain does not carry: the paragraph's line cap (only the leaf
        // inside the group sees it) and the text size the label/placeholder styles interpolate from.
        ctx.changed(&self.max_lines);
        ctx.changed(&self.font_size);
        ctx.changed(&self.text_style);
        // A closure's IDENTITY cannot be declared (`ctx.changed` needs `PartialEq`; docs/
        // component-authoring.md section 3.2 calls out content closures as the one kind that cannot
        // be a parameter). Its PRESENCE can: a single-line Enter fires `on_search` instead of only
        // swallowing the key, so adding the callback to an otherwise unchanged field has to
        // re-enter the group or the old key handler keeps swallowing.
        let key = ctx.next_key();
        let current = self.value.get();
        let content = current.text.clone();

        let theme = WiniaTheme::colors();
        let typography = WiniaTheme::typography();
        let mut input_style = typography.body_large.clone();
        if let Some(style) = &self.text_style {
            input_style = input_style.merge(style);
        }
        if let Some(font_size) = self.font_size {
            input_style.font_size = Some(font_size);
        }
        let font_size = input_style
            .font_size
            .unwrap_or(16.0.into())
            .to_logical_px(crate::runtime::density::current_density());
        let input_line_height = text_style_line_height(&input_style, font_size);
        // The direction the field lays itself out in: an explicit modifier wins over the ambient
        // CompositionLocal, the same rule BoxLayout/Row follow.
        let direction = self
            .modifier
            .get_layout_direction()
            .unwrap_or_else(crate::layout::direction::current);
        let rtl = direction == crate::layout::LayoutDirection::Rtl;
        ctx.changed(&rtl);
        // Appearance state (M3 container) — focused is read from the interaction source during composition
        let visual = self.variant;
        // Explicit parameter > component styling > theme: the derivation lives in the styling
        // helper so a `TextFieldStyling` in scope can never be silently ignored.
        let colors = self.colors.clone().unwrap_or_else(|| {
            crate::text::field::text_field_colors_with_styles(
                &theme,
                visual.unwrap_or(TextFieldVariant::Filled),
            )
        });
        // focused: read when enabled and an interaction source exists (the disabled state has none — false directly)
        // The interaction source is resolved early (shared by the focus read and focusable — avoids the build start
        // reading None and focused staying false: external injection or internal remember)
        let interaction = if self.enabled {
            Some(self.interaction_source.clone().unwrap_or_else(|| {
                ctx.remember(crate::input::interaction::MutableInteractionSource::new)
                    .get()
            }))
        } else {
            None
        };
        let focused = interaction
            .as_ref()
            .map(|s| s.is_focused())
            .unwrap_or(false);
        // Floating label: focused or text non-empty (aligned with M3: Focused / UnfocusedNotEmpty)
        let has_label = self.label.is_some();
        let label_float = has_label
            && (self.label_position.is_always_minimized() || focused || !content.is_empty());
        // State priority disabled > error > focused > unfocused (inside `text_color`).
        let disabled = !self.enabled;
        // M3 (`TextField.kt`): `textStyle.color.takeOrElse { colors.textColor(enabled, isError,
        // focused) }` — a colour specified on the caller's text style wins in every state
        // (error and disabled included); the per-state colours only fill in when the style
        // leaves the colour unspecified. Verified against androidx-main and the compose-
        // multiplatform mirror (2026-12-10).
        let color = self
            .text_style
            .as_ref()
            .and_then(|style| style.color)
            .unwrap_or_else(|| colors.text_color(self.enabled, self.is_error, focused));

        // Placeholder / expanded label (aligned with M3 TextFieldImpl placeholderAlpha semantics):
        // - focused + empty: the placeholder shows (label floating)
        // - unfocused + empty + label present: the placeholder hides (the expanded label occupies the input slot)
        // - empty + no label: the placeholder shows
        // - non-empty: hidden
        let show_placeholder = content.is_empty()
            && self.placeholder.is_some()
            && (focused || self.label.is_none() || self.label_position.is_always_minimized());
        // Visual transformation (password masking / formatted input — matches Compose visualTransformation):
        // display text = transform(raw text); the offset mapping converts across the boundary (caret/selection drawing uses
        // original→transformed; click/drag positioning uses transformed→original).
        // ⚠ the placeholder is not transformed (shown as-is)
        let transformation = self.visual_transformation.clone().unwrap_or_else(|| {
            std::sync::Arc::new(crate::text::transformation::IdentityTransformation::new())
        });
        let transformed = transformation.filter(&content);
        let offset_mapping: std::sync::Arc<dyn crate::text::transformation::OffsetMapping> =
            transformed.offset_mapping;
        // Display text is always the transformed result (the placeholder is a closure child node — text-field-v2
        // containerization: positioned at the input slot by TextFieldLayout)
        let display_content = transformed.text.clone();
        let display_color = color;
        // Label floating animation progress (0 = expanded / 1 = floating — M3 FastSpatial 150ms).
        // ⚠ called unconditionally (toggling the label does not shift the remember keys after it); shared by the policy and
        // the render gap
        let label_progress = ctx.animate_float_as_state(
            if label_float { 1.0 } else { 0.0 },
            crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                std::time::Duration::from_millis(150),
                crate::animation::interpolator::EaseInOutCubic::new(),
            )),
        );

        // Caret blink state. The TRACKED read lives inside the container group (just before
        // the leaf): a blink flip then dirties only this field's group, whose rerun re-syncs
        // the desc caret. Reading here in the build body would register into the CALLER's
        // scope, so every flip recomposed the whole page (measured on a page with heavy
        // siblings: the window never settled while a field was focused). The content
        // signature below reads `peek()` instead: a flip changes the signature either way,
        // which is what restarts a skipped group.
        // A DRAW-LAYER handle: the caret is paint state, so a blink flip repaints the frame and
        // never recomposes anything (the value is read at paint from the node's handle).
        let cursor_visible: std::sync::Arc<std::sync::atomic::AtomicBool> = ctx
            .remember(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)))
            .get();
        let cv = cursor_visible.clone();
        // Last interaction moment (click/key) — the caret shows immediately and the blink cycle resets
        // (aligned with Compose `snapToVisibleAndAnimate`: on text/selection changes the caret
        // flashes visible and restarts the cycle; it does not vanish while typing)
        let last_blink = ctx
            .remember(|| std::sync::Arc::new(parking_lot::Mutex::new(std::time::Instant::now())))
            .get();
        let blink_started = ctx.remember(|| false);
        // Composition-lifetime coroutine scope (§3.11 fix): the blink task joins the effect lifetime —
        // ScopeState::drop aborts it automatically when the TextField is removed, instead of leaking a bare tokio::spawn.
        // ⚠ must be called unconditionally outside the if (the internal remember needs a stable composition-position key —
        // putting it in a conditional branch would misalign later remembers)
        let scope = crate::effect::remember_coroutine_scope(ctx);
        let owner_window_id = ctx.raw_window_id();
        if !blink_started.get() {
            blink_started.set(true);
            let cv2 = cv.clone();
            let last2 = last_blink.clone();
            // ⚠ focus check: the caret blinks only while focused (aligned with Compose — unfocused shows no
            // caret and triggers no recomposition). The blink task captures the interaction source — before flipping it
            // checks is_focused() and skips when unfocused (cursor_visible is not flipped →
            // no notify → no recomposition). Fix: the text_field_demo's 17 fields fully recomposed every ~500ms
            // (one blink task per field, flipping in sync).
            let interaction2 = interaction.clone();
            scope.spawn(async move {
                loop {
                    // 100ms polling (500ms phase granularity — interaction reset accuracy ±100ms)
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    // Unfocused: do not flip (the caret is invisible and no recomposition is triggered)
                    let focused_now = interaction2
                        .as_ref()
                        .map(|s| s.is_focused())
                        .unwrap_or(false);
                    if !focused_now {
                        continue;
                    }
                    let due = last2.lock().elapsed() >= std::time::Duration::from_millis(500);
                    if due {
                        // ⚠ the timer must reset after flipping — otherwise the next tick (100ms later)
                        // still sees elapsed >= 500ms and flips again → the caret strobes every 100ms
                        *last2.lock() = std::time::Instant::now();
                        let next = !cv2.load(std::sync::atomic::Ordering::Relaxed);
                        cv2.store(next, std::sync::atomic::Ordering::Relaxed);
                        crate::runtime::state::request_paint_redraw_for_window(owner_window_id);
                    }
                }
            });
        }
        // Caret immediately visible + timer reset (called after click positioning / keyboard actions)
        let blink_reset = {
            let cv2 = cv.clone();
            let last2 = last_blink.clone();
            move || {
                *last2.lock() = std::time::Instant::now();
                cv2.store(true, std::sync::atomic::Ordering::Relaxed); // paint-only: no recomposition
                crate::runtime::state::request_paint_redraw_for_window(owner_window_id);
            }
        };

        // Keyboard event handling (read_only: editing keys are swallowed; enabled=false: not registered)
        let value = self.value.clone();
        let on_change = std::sync::Arc::new(std::sync::Mutex::new(self.on_value_change));
        // Internal selection registrar — drag selection reuses the SelectionContainer drag pipeline
        // (app.rs handle_pointer_move's compute_selection depends on the node
        // registrar; TextField did not register before → drags were skipped). The selection is
        // synced back to value via set_on_change (fire_on_change when the drag ends)
        let registrar = ctx
            .remember(crate::text::selection::SelectionRegistrar::new)
            .get();
        {
            let v = value.clone();
            let mapping = offset_mapping.clone();
            let notify = on_change.clone();
            registrar.set_on_change(move |sel: &crate::text::selection::Selection| {
                if sel.start() == 0 && sel.end() == 0 && sel.text().is_empty() {
                    return;
                }
                // `Selection::empty()` is "this registrar has no selection", not "caret at 0":
                // a press elsewhere clears the registrar, and writing 0..0 here would drag this
                // field's caret to the start. A real collapsed caret arrives as a zero-width
                // selection with a POSITION (handled below), and a click at 0 already wrote 0
                // through the cursor callback.
                let before = v.get().selection.clone();
                v.update(|val| {
                    // reg space = display text (single segment, global_offset=0) — converted back
                    // to edit offsets when writing value
                    let len = val.text.len();
                    let s = mapping.transformed_to_original(sel.start()).min(len);
                    let e = mapping.transformed_to_original(sel.end()).min(len);
                    val.selection = s..e;
                });
                // A drag that moves the selection is a value change in Compose's model too.
                let after = v.get();
                if after.selection != before
                    && let Ok(cb) = notify.lock()
                {
                    cb(after);
                }
            });
        }
        // Segment registration moved to the input leaf's build site (it must use the leaf's slot_key — see the input child
        // comment). Registering with the container key here would make drag positioning / render highlight unable to find the segment
        // (the node's slot_key ≠ the container key).
        // UndoManager (remembered at the composition point — persists across frames, shared by key handling)
        let undo = ctx
            .remember(|| std::sync::Arc::new(parking_lot::Mutex::new(UndoManager::new())))
            .get();
        let kb_handler = {
            let v = value.clone();
            let cb = on_change.clone();
            let on_search = self.on_search.clone();
            let undo = undo.clone();
            let registrar = registrar.clone();
            let mapping = offset_mapping.clone();
            // What the user SEES, for the clipboard: a masked field copies the mask, not the secret.
            let display = display_content.clone();
            let blink_reset = blink_reset.clone();
            // The input filter runs BEFORE the value is written, so a rejected edit leaves the
            // field untouched (Compose `InputTransformation` / `revertAllChanges`). A caret move
            // keeps the text unchanged and is committed without asking the filter.
            let transform = self.input_transformation.clone();
            let apply_edit = {
                let v = value.clone();
                let registrar = registrar.clone();
                let mapping = mapping.clone();
                move |mut candidate: TextFieldValue| -> Option<TextFieldValue> {
                    let original = v.get();
                    if candidate.text != original.text
                        && let Some(transform) = transform.as_ref()
                    {
                        let mut buffer = TextFieldBuffer::new(original.clone(), candidate);
                        transform.transform_input(&mut buffer);
                        candidate = buffer.into_value();
                    }
                    // A rejected edit (or a no-op) leaves the field exactly as it was: no write
                    // and no onValueChange, like Compose's `revertAllChanges()`.
                    if candidate == original {
                        return None;
                    }
                    candidate.selection = clamped_selection(&candidate.text, &candidate.selection);
                    // value (edit offsets) → reg (display offsets)
                    registrar.set_selection(
                        mapping.original_to_transformed(candidate.selection.start),
                        mapping.original_to_transformed(candidate.selection.end),
                    );
                    v.set(candidate.clone());
                    Some(candidate)
                }
            };
            // Edit commit: the helper above writes the value and syncs reg (prevents build's
            // reg_leads from pulling back with a stale selection — after Preedit/keyboard deletion
            // reg keeps the old selection → spurious deletion during composition).
            macro_rules! commit {
                ($val:expr) => {{
                    drop(apply_edit($val));
                }};
            }
            // Selection-only moves (arrows, Home/End, Ctrl+A) change the value exactly as an edit
            // does, and Compose reports both through onValueChange - a controlled field that keeps
            // the selection outside the field would otherwise never hear about it.
            macro_rules! commit_and_notify {
                ($val:expr) => {{
                    if let Some(candidate) = apply_edit($val) {
                        if let Ok(cb) = cb.lock() {
                            cb(candidate);
                        }
                    }
                }};
            }
            let read_only = self.read_only;
            let single_line = self.single_line;
            let ime_action = self.ime_action;
            let keyboard_actions = self.keyboard_actions.clone();
            move |e: &crate::input::KbEvent| -> bool {
                if e.event_type != crate::input::KbEventType::KeyDown {
                    return false;
                }
                // Before any key handling: caret immediately visible + blink timer reset
                // (the caret does not vanish during user interaction — aligned with Compose snapToVisibleAndAnimate)
                blink_reset();
                let key = &e.key;
                // Desktop modifier: Ctrl (Cmd on macOS — same as Compose commonKeyMapping).
                // ⚠ Meta (⊞ Win) is folded in on macOS only — on Windows Win+Z/V/A/← are system
                // shortcuts (clipboard history / window snapping); folding them in would make editing conflict with the system
                let ctrl = e.is_ctrl_pressed || (cfg!(target_os = "macos") && e.is_meta_pressed);
                let shift = e.is_shift_pressed;
                let alt = e.is_alt_pressed;
                // Navigation keys (still allowed when read-only — matches Compose readOnly being selectable;
                // Tab must pass through — otherwise keyboard focus could never leave)
                let is_nav = matches!(
                    key,
                    winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowLeft)
                        | winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowRight)
                        | winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowUp)
                        | winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowDown)
                        | winit::keyboard::Key::Named(winit::keyboard::NamedKey::Home)
                        | winit::keyboard::Key::Named(winit::keyboard::NamedKey::End)
                        | winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab)
                );
                // Clipboard / select-all (editsText=false commands — allowed even when read_only)
                // Ctrl+A select all
                if ctrl
                    && matches!(key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("a"))
                {
                    let mut val = v.get();
                    undo.lock()
                        .push(&val.text, &val.selection, val.composing_range.clone());
                    val.selection = 0..val.text.len();
                    commit_and_notify!(val);
                    return true;
                }
                // Ctrl+C copy (read_only can copy — Compose COPY has editsText=false)
                if ctrl
                    && matches!(key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("c"))
                {
                    let val = v.get();
                    let (s, e) = (
                        val.selection.start.min(val.selection.end),
                        val.selection.start.max(val.selection.end),
                    );
                    if s != e {
                        crate::clipboard::copy_selection_text(display_slice(
                            &display,
                            mapping.as_ref(),
                            s,
                            e,
                        ));
                    }
                    return true;
                }
                // Read-only: editing keys (including Ctrl+Z/V/X/word delete) are consumed directly; navigation is kept
                if read_only && !is_nav {
                    return true;
                }
                // End the composition before keyboard edits (aligned with Compose FinishComposingTextCommand:
                // pinyin Commit arrives as per-character KbEvents — the composing text must be removed first, or it lingers
                // in the body; ending the composition is itself an edit → snapshot + notify).
                // ⚠ placed after the read_only check (read-only must not edit — ending the composition deletes text);
                // ⚠ Ctrl+A/C (copy/select-all, editsText=false) do not end the composition
                {
                    let copy_like = ctrl
                        && matches!(key, winit::keyboard::Key::Character(c)
                        if c.eq_ignore_ascii_case("a") || c.eq_ignore_ascii_case("c"));
                    if !copy_like {
                        let mut val = v.get();
                        if val.composing_range.is_some() {
                            end_composition(&mut val);
                            undo.lock().push(
                                &val.text,
                                &val.selection,
                                val.composing_range.clone(),
                            );
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                        }
                    }
                }
                // Ctrl+Z undo / Ctrl+Shift+Z, Ctrl+Y redo
                if ctrl
                    && matches!(key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("z"))
                {
                    let mut val = v.get();
                    let cur = (
                        val.text.clone(),
                        val.selection.clone(),
                        val.composing_range.clone(),
                    );
                    let restored = if shift || e.is_meta_pressed {
                        undo.lock().redo(cur)
                    } else {
                        undo.lock().undo(cur)
                    };
                    if let Some((text, sel, composing)) = restored {
                        val.text = text;
                        val.selection = sel;
                        val.composing_range = composing;
                        commit!(val.clone());
                        if let Ok(cb) = cb.lock() {
                            cb(val);
                        }
                    }
                    return true;
                }
                if ctrl
                    && matches!(key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("y"))
                {
                    let mut val = v.get();
                    let cur = (
                        val.text.clone(),
                        val.selection.clone(),
                        val.composing_range.clone(),
                    );
                    if let Some((text, sel, composing)) = undo.lock().redo(cur) {
                        val.text = text;
                        val.selection = sel;
                        val.composing_range = composing;
                        commit!(val.clone());
                        if let Ok(cb) = cb.lock() {
                            cb(val);
                        }
                    }
                    return true;
                }
                // Ctrl+X cut
                if ctrl
                    && matches!(key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("x"))
                {
                    let mut val = v.get();
                    undo.lock()
                        .push(&val.text, &val.selection, val.composing_range.clone());
                    let (s, e) = (
                        val.selection.start.min(val.selection.end),
                        val.selection.start.max(val.selection.end),
                    );
                    let range = clamped_range(&val.text, s, e);
                    if range.start != range.end {
                        crate::clipboard::copy_selection_text(display_slice(
                            &display,
                            mapping.as_ref(),
                            range.start,
                            range.end,
                        ));
                        val.text.replace_range(range.clone(), "");
                        val.selection = range.start..range.start;
                        commit!(val.clone());
                        if let Ok(cb) = cb.lock() {
                            cb(val);
                        }
                    }
                    return true;
                }
                // Ctrl+V paste (single-line: newlines become spaces — Compose single-line semantics)
                if ctrl
                    && matches!(key, winit::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("v"))
                {
                    let Some(clip) = crate::clipboard::get_text() else {
                        return true;
                    };
                    let clip = if single_line {
                        clip.replace(['\n', '\r'], " ")
                    } else {
                        clip
                    };
                    let mut val = v.get();
                    undo.lock()
                        .push(&val.text, &val.selection, val.composing_range.clone());
                    let (s, e) = (
                        val.selection.start.min(val.selection.end),
                        val.selection.start.max(val.selection.end),
                    );
                    let range = clamped_range(&val.text, s, e);
                    val.text.replace_range(range.clone(), &clip);
                    let caret = range.start + clip.len();
                    val.selection = caret..caret;
                    commit!(val.clone());
                    if let Ok(cb) = cb.lock() {
                        cb(val);
                    }
                    return true;
                }
                let mut val = v.get();
                // One clamp for the whole key: every edit below derives its range from the selection,
                // so an out-of-range or mid-character selection (a controlled parent can rewrite the
                // text at any time) degrades to a valid caret instead of panicking in replace_range.
                val.selection = clamped_selection(&val.text, &val.selection);
                // Snapshot before every key handling (aligned with Compose forceNextSnapshot:
                // both edits and moves record — identical text merges the selection). A plain
                // insert / Backspace / Delete is a typing run and merges with the previous edit
                // of the same kind; everything else records a standalone entry.
                let run_kind = match key {
                    winit::keyboard::Key::Character(c) if ctrl && c.eq_ignore_ascii_case("h") => {
                        Some(UndoRunKind::DeleteBackward)
                    }
                    winit::keyboard::Key::Character(_) if !ctrl && !alt => {
                        Some(UndoRunKind::Insert)
                    }
                    winit::keyboard::Key::Named(winit::keyboard::NamedKey::Backspace) if !ctrl => {
                        Some(UndoRunKind::DeleteBackward)
                    }
                    winit::keyboard::Key::Named(winit::keyboard::NamedKey::Delete)
                        if !ctrl && !alt =>
                    {
                        Some(UndoRunKind::DeleteForward)
                    }
                    _ => None,
                };
                {
                    let mut undo = undo.lock();
                    match run_kind {
                        Some(kind) => undo.push_typing(
                            &val.text,
                            &val.selection,
                            val.composing_range.clone(),
                            kind,
                        ),
                        None => {
                            undo.push(&val.text, &val.selection, val.composing_range.clone());
                        }
                    }
                }
                // Word-level moves (Ctrl+←/→; Shift extends the selection)
                match key {
                    winit::keyboard::Key::Named(named) if ctrl => match named {
                        winit::keyboard::NamedKey::ArrowLeft => {
                            let target = word_prev(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.min(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::ArrowRight => {
                            let target = word_next(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.max(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        // Compose PREV_PARAGRAPH / NEXT_PARAGRAPH (Ctrl+Arrow, Shift extends).
                        winit::keyboard::NamedKey::ArrowUp => {
                            let target = paragraph_prev(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.min(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::ArrowDown => {
                            let target = paragraph_next(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.max(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::Backspace => {
                            if val.selection.start != val.selection.end {
                                let (s, e) = (
                                    val.selection.start.min(val.selection.end),
                                    val.selection.start.max(val.selection.end),
                                );
                                val.text.replace_range(s..e, "");
                                val.selection = s..s;
                            } else {
                                let prev = word_prev(&val.text, val.selection.start);
                                if prev < val.selection.start {
                                    val.text.replace_range(prev..val.selection.start, "");
                                    val.selection = prev..prev;
                                }
                            }
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::Delete => {
                            if val.selection.start != val.selection.end {
                                let (s, e) = (
                                    val.selection.start.min(val.selection.end),
                                    val.selection.start.max(val.selection.end),
                                );
                                val.text.replace_range(s..e, "");
                                val.selection = s..s;
                            } else {
                                let next = word_next(&val.text, val.selection.start);
                                if next > val.selection.start {
                                    val.text.replace_range(val.selection.start..next, "");
                                    val.selection = val.selection.start..val.selection.start;
                                }
                            }
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::Home => {
                            // Ctrl+Home: text start (aligned with the PREV_PARAGRAPH approximation)
                            val.selection = 0..0;
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::End => {
                            val.selection = val.text.len()..val.text.len();
                            commit_and_notify!(val);
                            return true;
                        }
                        _ => {}
                    },
                    _ => {}
                }
                match key {
                    winit::keyboard::Key::Named(named) => match named {
                        winit::keyboard::NamedKey::Backspace => {
                            // Compose DELETE_PREV_CHAR: the selection, or one grapheme back
                            // (Ctrl+H is the same command and shares this helper).
                            delete_prev_char(&mut val);
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::Delete => {
                            // Compose Alt+Delete is DELETE_TO_LINE_END; plain Delete is
                            // DELETE_NEXT_CHAR. Both delete a selection first.
                            if alt {
                                delete_to_line_end(&mut val);
                            } else {
                                delete_next_char(&mut val);
                            }
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::Enter => {
                            // The action key: Compose fires `KeyboardActions.<imeAction>` and never
                            // edits the text; only `Default`/`None` keep the editing behaviour. A
                            // single-line field swallows the key even when no handler is set, which is
                            // what `on_search` alone used to do.
                            if single_line || ime_action.fires_a_callback() {
                                if let Some(handler) = keyboard_actions.handler_for(ime_action) {
                                    handler();
                                    return true;
                                }
                                if let Some(search) = on_search.clone() {
                                    search(v.get());
                                }
                                return true;
                            }
                            let change = TextChange::Inserted {
                                index: val.selection.start,
                                text: "\n".into(),
                            };
                            change.apply_to(&mut val);
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::ArrowLeft => {
                            let base = if shift {
                                val.selection.end
                            } else {
                                val.selection.start.min(val.selection.end)
                            };
                            let prev = val
                                .text
                                .as_str()
                                .grapheme_indices(true)
                                .map(|(i, _)| i)
                                .rev()
                                .find(|&pos| pos < base);
                            if let Some(prev) = prev {
                                if shift {
                                    val.selection = extend_toward(&val.selection, prev);
                                } else {
                                    val.selection = prev..prev;
                                }
                                commit_and_notify!(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::ArrowRight => {
                            let base = if shift {
                                val.selection.end
                            } else {
                                val.selection.start.max(val.selection.end)
                            };
                            let next = val
                                .text
                                .as_str()
                                .grapheme_indices(true)
                                .map(|(i, _)| i)
                                .find(|&pos| pos > base);
                            if let Some(next) = next
                                && next <= val.text.len()
                            {
                                if shift {
                                    val.selection = extend_toward(&val.selection, next);
                                } else {
                                    val.selection = next..next;
                                }
                                commit_and_notify!(val);
                            }
                            return true;
                        }
                        winit::keyboard::NamedKey::Home => {
                            // Line start (aligned with Compose LINE_START — unmodified Home)
                            let target = line_start(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.min(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::End => {
                            // Line end (aligned with Compose LINE_END)
                            let target = line_end(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.max(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::ArrowUp => {
                            // Single line: pass through to the framework's arrow-key focus navigation (matches Compose
                            // single-line fields: Up/Down do not move the caret and focus can leave)
                            if single_line {
                                return false;
                            }
                            // Approximation without layout info: move to the previous line's start (\n-separated)
                            let target = caret_prev_line(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.min(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::ArrowDown => {
                            if single_line {
                                return false;
                            }
                            // Approximation: move to the next line's start; on the last line, stay in place
                            let target = caret_next_line(
                                &val.text,
                                if shift {
                                    val.selection.end
                                } else {
                                    val.selection.start.min(val.selection.end)
                                },
                            );
                            if shift {
                                val.selection = extend_toward(&val.selection, target);
                            } else {
                                val.selection = target..target;
                            }
                            commit_and_notify!(val);
                            return true;
                        }
                        winit::keyboard::NamedKey::Tab => {
                            // Pass through to framework focus navigation (aligned with Compose: single-line TAB is not consumed)
                            return false;
                        }
                        _ => {}
                    },
                    winit::keyboard::Key::Character(c) => {
                        // Compose Ctrl+H is DELETE_PREV_CHAR, the same command as Backspace.
                        if ctrl && c.eq_ignore_ascii_case("h") {
                            delete_prev_char(&mut val);
                            commit!(val.clone());
                            if let Ok(cb) = cb.lock() {
                                cb(val);
                            }
                            return true;
                        }
                        // Ctrl/Alt combos do not insert characters (unmapped commands pass through — Compose semantics)
                        if ctrl || alt {
                            return false;
                        }
                        if c.is_empty() {
                            return false;
                        }
                        let change = TextChange::Inserted {
                            index: val.selection.start,
                            text: c.to_string(),
                        };
                        change.apply_to(&mut val);
                        commit!(val.clone());
                        if let Ok(cb) = cb.lock() {
                            cb(val);
                        }
                        return true;
                    }
                    _ => {}
                }
                false
            }
        };

        // M3 container visuals + text content. Padding by variant (M3 specs):
        // - Filled + label: top 24 (floating label band 8..24) + bottom 8 (Filled's vertical
        //   padding spec is 8dp; text starts below the label)
        // - Outlined + label: 16 on all sides (the label straddles the border and takes no in-container space —
        //   Outlined has no vertical padding spec; text is vertically centered)
        // - No label: 16 on all sides (vertical centering approximation)
        // - No container visuals: keep 8 (backward compatible)
        // ═══ text-field-v2 containerization: the container modifier (background/indicator/border/padding)
        // + the input child (text/caret/selection/IME) + closure children (icons/label/
        // placeholder/prefix/suffix) — laid out by role by the TextFieldLayout policy ═══
        // M3 specs（m3.material.io/components/text-fields/specs）：
        // - Horizontal padding: 16 without icons / 12 with (icons vertically centered, 16 gap to the text)
        // - Filled + label: text top 24 (label floating band 8..24, label top 8) + bottom 8
        // - Filled without label: top 16 + bottom 8
        // - Outlined: 16 on all sides (the label straddles the border and takes no in-container space)
        let has_leading_icon = self.leading_icon.is_some();
        let has_trailing_icon = self.trailing_icon.is_some();
        // The supporting strip's height (4 dp gap + one body_small line). It sits BELOW the
        // container, so the container's own minimum stays 56 and the strip is added once.
        let supporting_h = (self.supporting_text.is_some() || self.supporting_content.is_some())
            .then(|| {
                4.0 + typography
                    .body_small
                    .line_height
                    .map(|height| height.to_logical_px(crate::runtime::density::current_density()))
                    .unwrap_or_else(|| {
                        typography
                            .body_small
                            .font_size
                            .unwrap_or(12.0.into())
                            .to_logical_px(crate::runtime::density::current_density())
                            * 1.4
                    })
            })
            .unwrap_or(0.0);
        // Everything the container body composes from state that is NOT a visual parameter. The
        // container group compares this (through the chain) instead of `ctx.changed`, because the
        // changed list lands on the component's own scope group; without it a Skip would freeze the
        // painted text, the caret position, the composing underline and the blink.
        let content_signature = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            display_content.hash(&mut hasher);
            current.selection.start.hash(&mut hasher);
            current.selection.end.hash(&mut hasher);
            match &current.composing_range {
                Some(range) => {
                    1u8.hash(&mut hasher);
                    range.start.hash(&mut hasher);
                    range.end.hash(&mut hasher);
                }
                None => 0u8.hash(&mut hasher),
            }
            // The caret's visibility is NOT part of the signature: it is a draw-layer value.
            focused.hash(&mut hasher);
            // Not part of the modifier chain: a dynamic label position must still restart the
            // container group, or the label would keep its old float offset.
            self.label_position.hash(&mut hasher);
            // Same for the layout sinks: a changed callback is a changed parameter (the Text leaf
            // re-measures); without this the container group would keep the old closure.
            self.on_text_layout
                .as_ref()
                .map(|callback| std::sync::Arc::as_ptr(callback) as *const () as usize)
                .hash(&mut hasher);
            self.on_text_layout_layout
                .as_ref()
                .map(|callback| std::sync::Arc::as_ptr(callback) as *const () as usize)
                .hash(&mut hasher);
            // The hoisted scroll state is not a visual parameter, but swapping the
            // handle must restart the container group (the leaf's element changes).
            match &self.scroll_state {
                Some(state) => {
                    1u8.hash(&mut hasher);
                    state.offset.state_id().hash(&mut hasher);
                }
                None => 0u8.hash(&mut hasher),
            }
            show_placeholder.hash(&mut hasher);
            hasher.finish()
        };
        // The field as ONE accessibility control: an edit box whose name comes from its label (the
        // merge absorbs the label Text), whose value is the displayed text, and whose error is the
        // supporting message it already draws. Declared BEFORE the caller's modifier so a caller's
        // own semantics can override, per docs/component-authoring.md §9.
        let field_state = {
            let mut state = crate::semantics::SemanticsState::new()
                .enabled(self.enabled)
                .read_only(self.read_only)
                .editable_text(display_content.as_str());
            if self.is_error
                && let Some(message) = self.supporting_text.as_deref()
            {
                state = state.error(message.to_owned());
            }
            state
        };
        let field_semantics = crate::semantics::SemanticsConfig::new()
            .role(crate::semantics::SemanticsRole::TextField)
            .merge_descendants(true)
            .state(field_state);
        let container_modifier = Modifier::new()
            .semantics(field_semantics)
            .then(self.modifier);
        // M3 padding (TextFieldLayout uses pad_top/bottom to derive the icon container's centring anchor).
        // A caller's content_padding replaces the defaults; `Dimension` is resolved once here so the
        // layout policy sees the same logical pixels the padding step does.
        let (mut pad_top, mut pad_bottom) = (8.0, 8.0);
        let (mut pad_start, mut pad_end) = (8.0, 8.0);
        let custom_padding = self.content_padding.map(|(start, top, end, bottom)| {
            (
                start.to_logical_px(),
                top.to_logical_px(),
                end.to_logical_px(),
                bottom.to_logical_px(),
            )
        });
        // The identity mapping is rebuilt every frame (a fresh `Arc` per `filter` call), so mounting it
        // would make the container chain unequal to itself on every pass and defeat Skip. The element
        // treats `None` as identity, and `offset_mapping_for_node` falls back the same way.
        let visual_offset_mapping: Option<
            std::sync::Arc<dyn crate::text::transformation::OffsetMapping>,
        > = if self.visual_transformation.is_some() {
            Some(offset_mapping.clone())
        } else {
            None
        };
        let container_modifier = if let Some(variant) = visual {
            let pad_h = if has_leading_icon || has_trailing_icon {
                12.0
            } else {
                16.0
            };
            (pad_start, pad_end) = (pad_h, pad_h);
            (pad_top, pad_bottom) = match variant {
                TextFieldVariant::Filled if self.label.is_some() => (24.0, 8.0),
                TextFieldVariant::Filled => (16.0, 8.0),
                _ => (16.0, 16.0),
            };
            if let Some((start, top, end, bottom)) = custom_padding {
                pad_start = start;
                pad_top = top;
                pad_end = end;
                pad_bottom = bottom;
            }
            // The minimum is the INNER content box: the padding steps come after it and add their
            // own space around. Reserving the supporting strip here (before the padding) is what
            // makes the field 56 + strip tall instead of 56 + padding + strip.
            // A MinHeight step BEFORE the padding is an OUTER floor (padding deflates what follows
            // and is added back afterwards), so this is the whole field: M3's 56 (or the min_lines
            // content plus its padding) and the supporting strip once.
            let mut field_min = 56.0f32;
            if self.min_lines > 1 {
                field_min =
                    field_min.max(self.min_lines as f32 * input_line_height + pad_top + pad_bottom);
            }
            let inner_min = field_min + supporting_h;
            // The default follows the VARIANT: M3 squares a filled field's bottom edge and rounds
            // all four corners of an outlined one.
            let shape = self.shape.unwrap_or_else(|| match visual {
                Some(TextFieldVariant::Outlined) => {
                    crate::components::TextFieldDefaults::outlined_shape()
                }
                _ => crate::components::TextFieldDefaults::filled_shape(),
            });
            // Supporting text: 12sp outside the container bottom (M3 supporting color)
            // Composable content wins over the string form (see `supporting_text_content`):
            // the string is not also drawn by the pass.
            let supporting_visual = if self.supporting_content.is_some() {
                None
            } else {
                self.supporting_text
                    .as_ref()
                    .map(|s| crate::modifier::SupportingVisual {
                        content: s.clone(),
                        font_size: typography
                            .body_small
                            .font_size
                            .unwrap_or(12.0.into())
                            .to_logical_px(crate::runtime::density::current_density()),
                        font_weight: typography.body_small.font_weight.unwrap_or_default(),
                        font_style: typography.body_small.font_style.unwrap_or_default(),
                        letter_spacing: typography
                            .body_small
                            .letter_spacing
                            .map(|u| u.to_logical_px(crate::runtime::density::current_density()))
                            .unwrap_or(0.0),
                        line_height: typography.body_small.line_height.map(|height| {
                            height.to_logical_px(crate::runtime::density::current_density())
                        }),
                        color: if disabled {
                            colors.disabled_supporting
                        } else if self.is_error {
                            colors.error_supporting
                        } else {
                            colors.supporting
                        },
                    })
            };
            // The indicator colour follows M3's `FastEffects` spring — see `text_field_colour_spec`,
            // which also records where winia animates a different object than Compose does.
            let indicator_anim = ctx.animate_color_as_state(
                colors.indicator_color(self.enabled, self.is_error, focused),
                crate::animation::AnimationSpec::Spring(text_field_colour_spec()),
            );
            // The indicator width (1 → 2 dp) follows M3's small-move spatial spring
            // (`fastSpatial`, damping 0.9 / stiffness 1400), not a tween: the border and filled
            // indicator grow with the slight overshoot the token specifies.
            let focus_progress = ctx.animate_float_as_state(
                if focused { 1.0 } else { 0.0 },
                crate::animation::AnimationSpec::Spring(
                    crate::animation::SpringSpec::spatial_fast(),
                ),
            );
            // The M3 minimum (280x56) is the FIELD's box, so it sits OUTSIDE the padding: padding is
            // a chain step (`SizeStep::Padding`), and a minimum inside it would be deflated by the
            // padding and then have the padding added back on top (312x80 instead of 280x56).
            container_modifier
                .min_width(280.0)
                .min_height(inner_min)
                .padding_sides(pad_start, pad_top, pad_end, pad_bottom)
                .text_field_visual(
                    variant,
                    shape,
                    colors.clone(),
                    colors.container_color(self.enabled, self.is_error, focused),
                    self.enabled,
                    self.read_only,
                    if self.is_error {
                        colors.error_cursor
                    } else {
                        colors.cursor
                    },
                    indicator_anim,
                    focus_progress,
                    visual_offset_mapping.clone(),
                    supporting_visual,
                )
                .text_field_content_signature(content_signature)
        } else {
            // Bare TextField (no variant): there is no TextFieldVisual mount point — offset_mapping
            // mounts on the container (a TextFieldOffsetMapping element; offset_mapping_for_node walks
            // up the parent chain to find it), otherwise the visual_transformation display/edit
            // offset conversion cannot be found at click positioning / caret rendering (display offsets written straight into selection overflow)
            let (start, top, end, bottom) = custom_padding.unwrap_or((8.0, 8.0, 8.0, 8.0));
            // The policy centres the label/icons in the PAINTED box; it needs the same insets the
            // padding step applies, otherwise a custom top padding moves the text but not the slots.
            pad_top = top;
            pad_bottom = bottom;
            let chain = container_modifier
                .min_height(self.min_lines as f32 * input_line_height + top + bottom)
                .padding_sides(start, top, end, bottom);
            let chain = if visual_offset_mapping.is_some() {
                chain.text_field_offset_mapping(offset_mapping.clone())
            } else {
                chain
            };
            chain.text_field_content_signature(content_signature)
        };

        // Input child modifier: text + click positioning + role marker.
        // ⚠ focus/keyboard live on the **container** (focus semantics: clicking anywhere on the container focuses — padding/
        // icon areas hit too, matching Compose's whole-container interactivity); the input child's on_press
        // positions the caret (clicking the text area)
        let fr = ctx.remember(crate::modifier::FocusRequester::new).get();
        let input_modifier = Modifier::new()
            .text_field_slot(TextFieldSlotRole::Input)
            // The edit box's VALUE is the field's text state, not a child label: without this the
            // input leaf's own text joins the merged name ("Amount 12").
            .clear_and_set_semantics(crate::semantics::SemanticsConfig::new())
            .text_content_full(
                display_content,
                font_size,
                display_color,
                input_style.font_weight.unwrap_or_default(),
                input_style.font_style.unwrap_or_default(),
                if self.single_line { 1 } else { self.max_lines },
                // A physical value on purpose: the render path's nowrap-alignment shift still treats
                // Start/End as left, so resolve here rather than at paint time.
                if rtl {
                    crate::text::TextAlign::Right
                } else {
                    crate::text::TextAlign::Left
                },
                crate::text::TextOverflow::Clip,
                // A single-line field never wraps: with `max_lines = 1` a wrapped paragraph drops
                // every line after the first, so long text vanished and its caret had no position.
                // Compose's singleLine is nowrap (the horizontal window is a separate problem).
                if self.single_line {
                    false
                } else {
                    input_style.soft_wrap.unwrap_or(true)
                },
                input_style
                    .letter_spacing
                    .map(|u| u.to_logical_px(crate::runtime::density::current_density()))
                    .unwrap_or(0.0),
                input_style
                    .line_height
                    .map(|height| height.to_logical_px(crate::runtime::density::current_density())),
                // The style's optional payloads the plain signature does not carry: family,
                // decoration, shadow, brush. Every one defaults to "nothing", so an unset
                // `text_style` composes exactly what it did before.
                crate::modifier::TextExtras {
                    on_text_layout: self.on_text_layout.clone(),
                    on_text_layout_layout: self.on_text_layout_layout.clone(),
                    font_family: input_style.font_family.clone(),
                    underline: input_style
                        .decoration
                        .map(|d| d.underline)
                        .unwrap_or(false),
                    line_through: input_style
                        .decoration
                        .map(|d| d.line_through)
                        .unwrap_or(false),
                    shadow: input_style.shadow,
                    brush: input_style.brush.clone(),
                    font_feature_settings: input_style.font_feature_settings.clone(),
                    ..Default::default()
                },
            );
        // Mount the hoisted scroll state on the input leaf (horizontal for single-line,
        // vertical for multiline — the render pass and pointer hit-testing read it there).
        let input_modifier = if let Some(state) = &self.scroll_state
            && ((self.single_line
                && state.orientation == crate::scroll::overscroll::Orientation::Horizontal)
                || (!self.single_line
                    && state.orientation == crate::scroll::overscroll::Orientation::Vertical))
        {
            input_modifier.text_field_scroll(state.clone())
        } else {
            input_modifier
        };
        let input_modifier = if interaction.is_some() {
            let fr_click = fr.clone();
            input_modifier.on_press(move |_| {
                fr_click.request_focus();
            })
        } else {
            input_modifier
        };
        // Focus/keyboard live on the container (clicking anywhere on it focuses — the whole container is interactive, matching
        // Compose BasicTextField's interactionSource + focus semantics)
        let container_modifier = if let Some(interaction) = interaction.as_ref() {
            let fr_click = fr.clone();
            container_modifier
                .focusable_with_source(interaction)
                .focus_requester(&fr)
                .on_press(move |_| {
                    fr_click.request_focus();
                })
                .on_key_event(kb_handler)
        } else {
            container_modifier
        };

        // Compose alignment: the string supportingText is M3 TextField decoration —
        // BasicTextField has no such parameter — so on a bare field it neither draws (the
        // visual only exists in the variant branch) nor reserves strip height here.
        // Composable supporting content stays on bare fields (the decorationBox analogue):
        // the policy measures the slot and parks it below the input either way.
        let layout_supporting_h = if visual.is_none() && self.supporting_content.is_none() {
            0.0
        } else {
            supporting_h
        };

        // ═══ Container group: closure children + the input child ═══
        let container_status = ctx.start_restartable_group(
            key,
            container_modifier,
            TextFieldLayout::new(
                label_progress.clone(),
                visual,
                self.label_position,
                pad_top,
                pad_bottom,
                layout_supporting_h,
                input_line_height,
                direction,
                self.scroll_state.clone().filter(|state| {
                    !self.single_line
                        && state.orientation == crate::scroll::overscroll::Orientation::Vertical
                }),
            ),
        );
        // Skip reuses last frame's children; the signature above decides when that is safe.
        if matches!(
            container_status,
            crate::runtime::composer::GroupStatus::Enter
        ) {
            // Closure child wrapper (role marker + Box stacking — content is built by the closure).
            // Each slot provides M3 default styles (LOCAL_TEXT_STYLE / LOCAL_CONTENT_COLOR
            // passed via CompositionLocal — components inside the closure default to M3 spec; explicit parameters override):
            // - prefix/suffix: 16sp + affix color (38% when disabled)
            // - leading/trailing icon: content color = on_surface_variant (38% when disabled;
            //   trailing uses the error color in the error state)
            // ⚠ every slot uses an **explicit ctx.key** (not the shared sequence stream): toggling show_placeholder
            // (the if branch inserting/removing remember+group) shifts later next_key indices —
            // slot group keys drift → wrong cached state is reused (the placeholder measures 0×0 and renders invisible)
            macro_rules! slot_wrap {
                ($role:expr, $content:expr) => {{
                    ctx.key($role, |ctx| {
                        let sk = ctx.next_key();
                        // Every slot except the label is decoration for this control: prefix/suffix/
                        // placeholder text and the icons must not end up in the edit box's NAME (the
                        // label names it). `clear_and_set_semantics` with an empty config removes the
                        // slot and its subtree from the tree, per semantics rule 2.
                        let mut slot_modifier = Modifier::new().text_field_slot($role);
                        if $role != TextFieldSlotRole::Label {
                            slot_modifier = slot_modifier
                                .clear_and_set_semantics(crate::semantics::SemanticsConfig::new());
                        }
                        let status = ctx.start_restartable_group(
                            sk,
                            slot_modifier,
                            crate::layout::BoxLayout::new(),
                        );
                        if matches!(status, crate::runtime::composer::GroupStatus::Enter) {
                            match $role {
                                TextFieldSlotRole::Prefix | TextFieldSlotRole::Suffix => {
                                    let affix_color = if !self.enabled {
                                        colors.disabled_affix
                                    } else {
                                        colors.affix
                                    };
                                    let mut style = typography.body_large.clone();
                                    style.color = Some(affix_color);
                                    ProvideTextStyle(style, ctx, $content);
                                }
                                TextFieldSlotRole::Leading | TextFieldSlotRole::Trailing => {
                                    let icon_color = if !self.enabled {
                                        if $role == TextFieldSlotRole::Leading {
                                            colors.leading_icon_disabled
                                        } else {
                                            colors.trailing_icon_disabled
                                        }
                                    } else if $role == TextFieldSlotRole::Trailing && self.is_error
                                    {
                                        colors.trailing_icon_error
                                    } else {
                                        colors.leading_icon_focused
                                    };
                                    crate::theme::WiniaTheme::with_content_color(
                                        icon_color,
                                        ctx,
                                        |c| $content(c),
                                    );
                                }
                                TextFieldSlotRole::Supporting => {
                                    let supporting_color = if !self.enabled {
                                        colors.disabled_supporting
                                    } else if self.is_error {
                                        colors.error_supporting
                                    } else {
                                        colors.supporting
                                    };
                                    let mut style = typography.body_small.clone();
                                    style.color = Some(supporting_color);
                                    ProvideTextStyle(style, ctx, $content);
                                }
                                _ => $content(ctx),
                            }
                        }
                        ctx.end_restartable_group();
                    });
                }};
            }
            if let Some(icon) = self.leading_icon {
                slot_wrap!(TextFieldSlotRole::Leading, icon);
            }
            if let Some(label) = self.label {
                ctx.key(TextFieldSlotRole::Label, |ctx| {
                    let sk = ctx.next_key();
                    let status = ctx.start_restartable_group(
                        sk,
                        Modifier::new().text_field_slot(TextFieldSlotRole::Label),
                        crate::layout::BoxLayout::new(),
                    );
                    if matches!(status, crate::runtime::composer::GroupStatus::Enter) {
                        // The M3 default label style is provided via LOCAL_TEXT_STYLE (inside the closure the Text's default
                        // size = expanded 16sp ↔ floating 12sp animated interpolation; color = state color):
                        // - `label_progress.get()` registers a composition dependency inside the group — the animation advances →
                        //   the group recomposes → the closure reruns → current() reads the new size (the size animation)
                        // - an explicit .font_size()/.color() on the Text inside the closure overrides it
                        let p = label_progress.get();
                        let label_color = colors.label_color(self.enabled, self.is_error, focused);
                        let label_style = interpolate_text_style(
                            &typography.body_large,
                            &typography.body_small,
                            p,
                            label_color,
                        );
                        ProvideTextStyle(label_style, ctx, label);
                    }
                    ctx.end_restartable_group();
                });
            }
            // Placeholder builds regardless of container variant (bare no_container fields
            // need it too — e.g. SearchBar input). Previously gated on has_visual (v2
            // containerization oversight); the block is self-contained (own key + alpha).
            if let Some(ph) = self.placeholder {
                // M3 placeholderAlpha: fade-in **and fade-out**, both ways (150ms) — the alpha target
                // follows the shown state (1 shown / 0 hidden); the build condition = showing or fading out
                // (alpha > 0) — still built during the fade-out (transparency lowering); once alpha
                // reaches zero the node is removed.
                // ⚠ remember + push + the group are all wrapped in an explicit ctx.key — the remember
                // key base is pinned to the role hash (it does not drift with the per-frame sequence stream — measured:
                // a label-less field (always shown) created a fresh alpha State every frame → the animation
                // restarted from 0 every frame, never finished → endless recomposition)
                ctx.key(TextFieldSlotRole::Placeholder, |ctx| {
                    let alpha = ctx.remember(|| 0.0f32);
                    crate::animation::push_animatable(
                        alpha.clone(),
                        if show_placeholder { 1.0 } else { 0.0 },
                        crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                            std::time::Duration::from_millis(150),
                            crate::animation::interpolator::EaseOutCubic::new(),
                        )),
                    );
                    // Build condition: alpha.get() registers the dependency — the fade-out advances → recompose →
                    // the condition re-evaluates (at alpha=0 building stops and the node is removed)
                    let alpha_now = alpha.get();
                    if show_placeholder || alpha_now > 0.001 {
                        let sk = ctx.next_key();
                        let status = ctx.start_restartable_group(
                            sk,
                            Modifier::new()
                                .text_field_slot(TextFieldSlotRole::Placeholder)
                                // A hint, not a name: it must not join the merged edit box.
                                .clear_and_set_semantics(crate::semantics::SemanticsConfig::new()),
                            crate::layout::BoxLayout::new(),
                        );
                        if matches!(status, crate::runtime::composer::GroupStatus::Enter) {
                            // M3 default placeholder style: 16sp + on_surface_variant
                            // (38% when disabled) + fade-in/fade-out alpha
                            let a = alpha.get();
                            let pc = if !self.enabled {
                                colors.disabled_placeholder
                            } else {
                                colors.placeholder
                            };
                            let mut style = typography.body_large.clone();
                            style.color = Some(crate::graphics::Color::from_argb(
                                (255.0 * a) as u8,
                                pc.r,
                                pc.g,
                                pc.b,
                            ));
                            ProvideTextStyle(style, ctx, ph);
                        }
                        ctx.end_restartable_group();
                    }
                });
            }
            // M3 keeps prefix/suffix hidden while the label sits in the input position: drawing both put
            // the affix on top of the label (measured: "$Amount"). They appear once the label floats
            // (focused or non-empty), or always when there is no label.
            let affix_visible = !has_label || label_float;
            if affix_visible && let Some(prefix) = self.prefix {
                slot_wrap!(TextFieldSlotRole::Prefix, prefix);
            }
            // The caret's visibility is a draw-layer value: no composition reads the blink state,
            // so a flip repaints the frame and never reruns this group.
            let cursor_visible_now = cursor_visible.load(std::sync::atomic::Ordering::Relaxed);
            // Input child (the former leaf logic) — pinned by an explicit ctx.key (toggling show_placeholder
            // does not shift the key stream — the input node/caret state is not rebuilt on structural changes)
            ctx.key(TextFieldSlotRole::Input, |ctx| {
                let input_key = ctx.next_key();
                ctx.start_leaf(input_key, input_modifier);
                // The leaf carries the draw-layer caret handle: paint reads it live, so a blink
                // flip repaints without recomposing.
                ctx.set_current_node_cursor_visual(cursor_visible.clone());
                ctx.set_current_node_selection_color(
                    crate::text::selection::LOCAL_TEXT_SELECTION_COLORS
                        .current()
                        .background,
                );

                // Register this segment (display text — reg space = display; when content changes, register
                // updates text/length in sync).
                // ⚠ must use the **input leaf's slot_key** (input_key), not the container key: rendering
                // highlight (selected_range(node.slot_key)) and drag positioning
                // (segment_info(node.slot_key)) both query by the leaf's slot_key —
                // registered on the container key they would find nothing → the selection never shows / drags cannot start
                registrar.register(input_key, &transformed.text);

                // Set the caret position and callbacks (desc channel — captured during composition, applied to the node at materialization)
                ctx.set_current_node_cursor_and_callback(
                    // The caret sits at the ACTIVE end (selection.end in stored order).
                    current.selection.end,
                    cursor_visible_now,
                    Box::new({
                        let v = value.clone();
                        let blink_reset = blink_reset.clone();
                        move |idx| {
                            blink_reset(); // click positioning: caret immediately visible + timer reset
                            v.update(|val| {
                                val.selection.start = idx;
                                val.selection.end = idx;
                            });
                        }
                    }),
                );
                // Show the focus marker: focus lives on the container (after interaction moved to the container this node's focused=false) —
                // the renderer uses this marker to draw the caret/selection (the composition-time focus state is available via the interaction source)
                ctx.set_current_node_display_focused(focused);
                // Registered onto the node (app.rs drag-selection positioning depends on node.registrar)
                ctx.set_current_node_registrar(registrar.clone());
                // Focus ring color: theme primary (captured during composition — CompositionLocal is exited by render time)
                ctx.set_current_node_focus_color(crate::theme::WiniaTheme::colors().primary);
                // IME composition underline color: theme primary (captured during composition — Phase 4.2: the render phase
                // cannot read CompositionLocal, or the underline falls back to the default color under custom themes)
                ctx.set_current_node_composing_color(crate::theme::WiniaTheme::colors().primary);
                // IME preedit callback (legacy style — modifies the text content directly). A disabled or read-only field
                // registers none: Compose starts no input session for either, and the framework enables
                // the IME from the presence of this callback (`windows.rs`), so gating here keeps the
                // keyboard closed as well as the text immutable.
                if self.enabled && !self.read_only {
                    let v = value.clone();
                    let registrar = registrar.clone();
                    let mapping = offset_mapping.clone();
                    let undo = undo.clone();
                    let notify = on_change.clone();
                    ctx.set_current_node_ime_callback(Box::new(move |text, cursor| {
                        let mut val = v.get();
                        // First Preedit (entering a new composition, none before): delete the user's selection
                        // (replacement semantics — removed immediately when typing pinyin over a selection, Compose behavior);
                        // a composition update (composing already active) does not delete (the composing text replaces itself)
                        let first_preedit = val.composing_range.is_none();
                        // §5.2: a first Preedit entering a new composition — snapshot **before modifying** (including the current composing
                        // =None state), so Ctrl+Z can revert to before the composition input. Composition updates do not push
                        // (identical-text merging absorbs caret changes — avoids an undo entry per frame during composition).
                        if first_preedit {
                            undo.lock().push(
                                &val.text,
                                &val.selection,
                                val.composing_range.clone(),
                            );
                        }
                        // Delete the old composing range (composition update — collapse the selection, guard against overflow)
                        end_composition(&mut val);
                        if first_preedit && val.selection.start != val.selection.end {
                            let (s, e) = (
                                val.selection.start.min(val.selection.end),
                                val.selection.start.max(val.selection.end),
                            );
                            let range = clamped_range(&val.text, s, e);
                            if range.start != range.end {
                                val.text.replace_range(range.clone(), "");
                            }
                            val.selection = range.start..range.start;
                        }
                        // Insert the new preedit text
                        if !text.is_empty() {
                            // P2 (review): pos comes from the selection — an undo restore/registrar pull-back can land
                            // off a character boundary; align before insert_str (guards against panic)
                            let pos = val
                                .text
                                .floor_char_boundary(val.selection.start.min(val.text.len()));
                            val.text.insert_str(pos, text);
                            let new_len = text.len();
                            val.composing_range = Some(pos..(pos + new_len));
                            // Caret within the composition: **always a single point** (start == end) — the IME's cursor
                            // may be a range selected within the composition (pinyin candidate state); adopting it would make selection
                            // non-zero-width → the renderer hides the caret and delete/replace semantics get tangled. In Compose
                            // the composition's selected state is expressed by the composing underline
                            let caret = if let Some((start, end)) = cursor {
                                // §5.3: the IME cursor is a **byte index** (the winit contract) and can land
                                // inside a multibyte character (CJK/emoji) — align to char boundaries so selection
                                // does not sit off a character boundary (later replace/drain/caret rendering would go wrong)
                                val.text
                                    .floor_char_boundary((pos + start.max(end)).min(val.text.len()))
                            } else {
                                pos + new_len
                            };
                            val.selection = caret..caret;
                        } else {
                            val.composing_range = None;
                        }
                        // Sync reg (prevents build's reg_leads from pulling back with a stale selection — after Preedit
                        // deletes the selection / composition, reg keeping the old selection would cause spurious deletion during composition;
                        // value (edit offsets) → reg (display offsets))
                        registrar.set_selection(
                            mapping.original_to_transformed(val.selection.start),
                            mapping.original_to_transformed(val.selection.end),
                        );
                        // Compose reports composition through `onValueChange`: a controlled observer
                        // has to see the preedit, not only the text that survives a commit.
                        v.set(val.clone());
                        (notify.lock().unwrap())(val);
                    }));
                }
                // IME committed edits (Commit and DeleteSurrounding). Preedit is handled above; this
                // callback applies the edit to committed text and keeps the selection/registrar in sync.
                // A READ-ONLY field still registers it: Compose keeps a read-only field selectable, and
                // this is the channel the caret moves through (`MoveVisual`/`SetSelection` are not edits).
                // The text-changing arms are refused below, and `set_text_node_by_id` walks to the
                // container's visual to refuse an accessibility SetText. A DISABLED field registers
                // none at all.
                if self.enabled {
                    let v = value.clone();
                    let registrar = registrar.clone();
                    let mapping = offset_mapping.clone();
                    let undo = undo.clone();
                    let notify = on_change.clone();
                    let read_only = self.read_only;
                    let transform = self.input_transformation.clone();
                    let blink_reset = blink_reset.clone();
                    ctx.set_current_node_ime_edit_callback(Box::new(move |edit| {
                        // Read-only keeps selection and caret movement and refuses every edit.
                        if read_only
                            && !matches!(
                                &edit,
                                crate::layout::node::ImeEdit::MoveVisual { .. }
                                    | crate::layout::node::ImeEdit::SetSelection { .. }
                            )
                        {
                            return;
                        }
                        let mut val = v.get();
                        let original = val.clone();
                        // A caret move is not an edit: it must not create an undo entry.
                        if !matches!(
                            &edit,
                            crate::layout::node::ImeEdit::MoveVisual { .. }
                                | crate::layout::node::ImeEdit::SetSelection { .. }
                        ) {
                            undo.lock().push(
                                &val.text,
                                &val.selection,
                                val.composing_range.clone(),
                            );
                        }
                        if val.composing_range.is_some() {
                            end_composition(&mut val);
                        }
                        val.apply_ime_edit(&edit);
                        // Committed IME text is user input: a filter can rewrite or revert it, and a
                        // reverted edit writes nothing.
                        if val.text != original.text
                            && let Some(transform) = transform.as_ref()
                        {
                            let mut buffer = TextFieldBuffer::new(original.clone(), val);
                            transform.transform_input(&mut buffer);
                            val = buffer.into_value();
                        }
                        if val == original {
                            return;
                        }
                        // An accepted change (caret move, selection extension, committed text) snaps
                        // the caret visible and restarts its blink cycle, as Compose does. Navigation
                        // keys arrive here through MoveVisual before the field's own key handler runs.
                        blink_reset();
                        val.selection = clamped_selection(&val.text, &val.selection);
                        registrar.set_selection(
                            mapping.original_to_transformed(val.selection.start),
                            mapping.original_to_transformed(val.selection.end),
                        );
                        v.set(val.clone());
                        // A committed edit is a value change: report it the same way typing does.
                        // This is also what an accessibility SetText (UIA Value.SetValue) needs — the
                        // write goes through this callback, so the observer must hear about it.
                        (notify.lock().unwrap())(val);
                    }));
                }
                // Sync composing_range to the node (the renderer draws the underline from it)
                ctx.sync_composing_range(current.composing_range.clone());
                // Two-way selection sync:
                // - during a drag reg leads (app.rs compute_selection writes reg directly, value not yet updated) —
                //   on recomposition (blink flips or otherwise), if reg ≠ value, reg is pulled back to value,
                //   otherwise build overwrites reg with the stale value → the drag selection resets with every caret blink
                // - otherwise (click/keyboard/external) value → reg (the registrar renders the highlight)
                let reg_sel = registrar.selected_range(input_key);
                let val_nonzero = current.selection.start != current.selection.end;
                let (vs, ve) = (current.selection.start, current.selection.end);
                // reg space = display offsets — comparing/converting with value (edit offsets) must go through the mapping
                let (vts, vte) = (
                    offset_mapping.original_to_transformed(vs),
                    offset_mapping.original_to_transformed(ve),
                );
                // reg leads when it holds a real selection (non-zero width) — including when value is still a single point (mid-drag,
                // value not yet updated after click positioning): value must be pulled back then, or the `_` branch
                // would overwrite the drag selection with the single point (the selection vanishes with every blink flip)
                let reg_forward = registrar.selection_is_forward();
                let reg_leads = match &reg_sel {
                    Some(r) if r.start < r.end => match val_nonzero {
                        true => {
                            let (ras, rae) = if reg_forward {
                                (r.start, r.end)
                            } else {
                                (r.end, r.start)
                            };
                            (ras, rae) != (vts, vte)
                        }
                        false => true,
                    },
                    _ => false,
                };
                if reg_leads {
                    if let Some(r) = reg_sel {
                        let (s, e) = (r.start, r.end);
                        value.update(|val| {
                            let len = val.text.len();
                            let s = offset_mapping.transformed_to_original(s).min(len);
                            let e = offset_mapping.transformed_to_original(e).min(len);
                            val.selection = if reg_forward { s..e } else { e..s };
                        });
                    }
                } else {
                    registrar.set_selection(vts, vte);
                }
                // End of the input node
                ctx.end_node();
            });
            // Suffix / trailing icon (right-aligned)
            if affix_visible && let Some(suffix) = self.suffix {
                slot_wrap!(TextFieldSlotRole::Suffix, suffix);
            }
            if let Some(icon) = self.trailing_icon {
                slot_wrap!(TextFieldSlotRole::Trailing, icon);
            }
            // Composable supporting content (below the container; the policy parks it).
            if let Some(content) = self.supporting_content {
                slot_wrap!(TextFieldSlotRole::Supporting, content);
            }
        }
        // End of the container group
        ctx.end_restartable_group();
    }
}

/// Up-key caret target: the previous line's start (a `\n`-separated approximation — used when no layout info exists;
/// the first line returns 0). `\n` (ASCII) is located by byte — a pos off a character boundary does not panic.
pub(crate) fn caret_prev_line(text: &str, pos: usize) -> usize {
    let bytes = text.as_bytes();
    let pos = pos.min(bytes.len());
    bytes[..pos]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0)
}

/// Down-key caret target: the next line's start; on the last line, stay in place.
/// `\n` (ASCII) is located by byte — a pos off a character boundary does not panic.
pub(crate) fn caret_next_line(text: &str, pos: usize) -> usize {
    let bytes = text.as_bytes();
    let pos = pos.min(bytes.len());
    bytes[pos..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| pos + i + 1)
        .unwrap_or(pos)
}

impl Default for TextField {
    fn default() -> Self {
        Self::new(State::new(TextFieldValue::new("")))
    }
}
