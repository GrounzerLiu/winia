use super::*;

/// The order the input field's three fields appear in, read off the pattern
/// (`DateInputFormat`'s pattern is always exactly one `yyyy`, one `MM` and one
/// `dd`, so the order is the only thing the locale actually decides).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateInputFieldOrder {
    /// `dd/MM/yyyy` — the pattern en-GB and most of Europe use.
    DayMonthYear,
    /// `MM/dd/yyyy` — the pattern en-US uses.
    MonthDayYear,
    /// `yyyy/MM/dd` — the pattern ja-JP and zh-CN use.
    YearMonthDay,
}

/// How the input field writes and reads a date: a pattern over `d`, `M` and `y` plus the one
/// character separating them (`DateInputFormat`, `CalendarModel.kt:277`).
///
/// material3 derives this from the platform locale's best date-time pattern for the `yMd`
/// skeleton. winia has no locale database, so like [`CalendarLocale`]'s names this is data —
/// [`CalendarLocale::default`] is en-US (`MM/dd/yyyy`), and a caller wanting another ordering
/// builds one with [`DateInputFormat::from_pattern`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateInputFormat {
    pattern_with_delimiters: String,
    delimiter: char,
}

impl Default for DateInputFormat {
    fn default() -> Self {
        // The en-US best pattern for the `yMd` skeleton: `MM/dd/yyyy`.
        Self::from_pattern("MM/dd/yyyy").expect("MM/dd/yyyy is a valid input pattern")
    }
}

impl DateInputFormat {
    /// Build a format from a locale pattern such as `M/d/yyyy`, `dd.MM.yyyy` or `yyyy/MM/dd`.
    ///
    /// Cleans the pattern the way material3 does (`datePatternAsInputFormat`,
    /// `CalendarModel.kt:296-315`): drop everything that is not a `d`, `M` or `y` field or a
    /// `/ - .` delimiter, widen each field to two digits for day and month and four for year, and
    /// take the delimiter from the first separator that survives.
    ///
    /// A run of the same letter is **one** field however wide the locale wrote it, so this takes a
    /// locale pattern (`M/d/yyyy`) and an already-normalized one (`MM/dd/yyyy`) alike — a
    /// deviation from Compose's regex, whose `d{1,2}` counts characters and would read the
    /// normalized form as two day fields. Returns `None` when what is left is not exactly one day,
    /// one month and one year, or when no delimiter is present: a pattern without a separator has
    /// nowhere to put one, and the visual transformation keys off the two delimiter offsets.
    ///
    /// Not ported: Compose's `.replace("My", "M/y")` for the Kako locale, whose pattern spells one
    /// combined year-month field. winia has no locale database, so no locale needs it yet.
    pub fn from_pattern(pattern: &str) -> Option<Self> {
        const DELIMITERS: [char; 3] = ['/', '-', '.'];
        let delimiter = pattern.chars().find(|c| DELIMITERS.contains(c))?;

        let mut pattern_with_delimiters = String::with_capacity(10);
        let mut fields: Vec<char> = Vec::with_capacity(3);
        let mut chars = pattern.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                'd' | 'M' | 'y' => {
                    while chars.peek() == Some(&c) {
                        chars.next();
                    }
                    fields.push(c);
                    pattern_with_delimiters.push_str(match c {
                        'd' => "dd",
                        'M' => "MM",
                        _ => "yyyy",
                    });
                }
                c if DELIMITERS.contains(&c) => pattern_with_delimiters.push(c),
                _ => {}
            }
        }
        let names_each_field_once = fields.len() == 3
            && fields.contains(&'d')
            && fields.contains(&'M')
            && fields.contains(&'y');
        if !names_each_field_once {
            return None;
        }
        let delimiter_count = pattern_with_delimiters
            .chars()
            .filter(|c| DELIMITERS.contains(c))
            .count();
        if delimiter_count != 2
            || pattern_with_delimiters.starts_with(delimiter)
            || pattern_with_delimiters.ends_with(delimiter)
        {
            return None;
        }
        Some(Self {
            pattern_with_delimiters,
            delimiter,
        })
    }

    /// The pattern as the field displays it in its placeholder, `MM/dd/yyyy`.
    pub fn pattern_with_delimiters(&self) -> &str {
        &self.pattern_with_delimiters
    }

    /// The separator, `/` or `-` or `.`.
    pub fn delimiter(&self) -> char {
        self.delimiter
    }

    /// The same pattern with the separators dropped, `MMddyyyy`. This is what the field
    /// actually holds; the separators exist only in the transformed text
    /// (`DateInputFormat.patternWithoutDelimiters`, `CalendarModel.kt:279`).
    pub fn pattern_without_delimiters(&self) -> String {
        self.pattern_with_delimiters.replace(self.delimiter, "")
    }

    /// The digit count a full entry has, always 8.
    pub fn pattern_length(&self) -> usize {
        self.pattern_without_delimiters().len()
    }

    /// Which field comes first, taken from where each letter sits in the pattern.
    pub fn field_order(&self) -> DateInputFieldOrder {
        let pattern = self.pattern_without_delimiters();
        let day = pattern.find('d').unwrap_or(0);
        let month = pattern.find('M').unwrap_or(0);
        if day < month {
            DateInputFieldOrder::DayMonthYear
        } else if pattern.find('y').unwrap_or(0) < day {
            DateInputFieldOrder::YearMonthDay
        } else {
            DateInputFieldOrder::MonthDayYear
        }
    }

    /// The index of the first delimiter in [`DateInputFormat::pattern_with_delimiters`], which
    /// the visual transformation uses to decide where the first separator goes.
    pub fn first_delimiter_offset(&self) -> usize {
        self.pattern_with_delimiters
            .find(self.delimiter)
            .expect("a format is built from a pattern that had a delimiter")
    }

    /// The index of the last delimiter in [`DateInputFormat::pattern_with_delimiters`].
    pub fn last_delimiter_offset(&self) -> usize {
        self.pattern_with_delimiters
            .rfind(self.delimiter)
            .expect("a format is built from a pattern that had a delimiter")
    }
}

/// Writes the format's delimiters into a date entry as it is typed, so the field shows
/// `03/01/2024` while what it holds is the eight digits `03012024`
/// (`DateVisualTransformation`, `DateInput.kt:392-439`).
///
/// The delimiters are inserted as the user types and are never part of the stored text, which is
/// why the offsets have to be translated both ways: a caret sitting after the fifth displayed
/// character is after the fourth typed one.
#[derive(Clone, Debug)]
pub struct DateVisualTransformation {
    /// Where the first delimiter goes in the delimited pattern, `MM/dd/yyyy` → 2.
    first_delimiter_offset: usize,
    /// Where the second goes, `MM/dd/yyyy` → 5.
    second_delimiter_offset: usize,
    /// The digit count, always 8.
    date_format_length: usize,
    delimiter: char,
}

impl DateVisualTransformation {
    /// A transformation for `format`.
    pub fn new(format: &DateInputFormat) -> Self {
        Self {
            first_delimiter_offset: format.first_delimiter_offset(),
            second_delimiter_offset: format.last_delimiter_offset(),
            date_format_length: format.pattern_length(),
            delimiter: format.delimiter(),
        }
    }
}

impl VisualTransformation for DateVisualTransformation {
    fn filter(&self, text: &str) -> TransformedText {
        // A longer entry is cut at a full field's width, which is the same width the field's
        // `onValueChange` accepts; the two never disagree, so this is belt and braces.
        let trimmed = if text.len() > self.date_format_length {
            &text[..self.date_format_length]
        } else {
            text
        };
        let mut transformed = String::with_capacity(self.date_format_length + 2);
        for (index, c) in trimmed.chars().enumerate() {
            transformed.push(c);
            if index + 1 == self.first_delimiter_offset || index + 2 == self.second_delimiter_offset
            {
                transformed.push(self.delimiter);
            }
        }
        TransformedText {
            text: transformed,
            offset_mapping: Arc::new(DateOffsetMapping {
                first_delimiter_offset: self.first_delimiter_offset,
                second_delimiter_offset: self.second_delimiter_offset,
                date_format_length: self.date_format_length,
            }),
        }
    }
}

/// Moves a caret between the digits a date entry holds and the digits it shows
/// (`DateVisualTransformation`'s offset translator, `DateInput.kt:401-421`).
#[derive(Clone, Copy, Debug)]
struct DateOffsetMapping {
    first_delimiter_offset: usize,
    second_delimiter_offset: usize,
    date_format_length: usize,
}

impl OffsetMapping for DateOffsetMapping {
    fn original_to_transformed(&self, offset: usize) -> usize {
        if offset < self.first_delimiter_offset {
            offset
        } else if offset < self.second_delimiter_offset {
            offset + 1
        } else if offset <= self.date_format_length {
            offset + 2
        } else {
            // Past a full entry there is nothing more to show; clamp rather than run off the end.
            self.date_format_length + 2
        }
    }

    /// Deliberate deviation from `DateInput.kt:413-420`, and the whole point of the round-trip
    /// test. Compose's branches are `<= firstDelimiterOffset - 1` and `<= secondDelimiterOffset - 1`,
    /// which is one too tight: for `MM/dd/yyyy` it sends displayed offset 5 — the caret just after
    /// `01` — back to 3, while its own forward map puts typed offset 4 at displayed 5. Typing the
    /// day therefore moves the caret one character back as soon as the caret crosses the second
    /// delimiter. Using `<= firstDelimiterOffset` and `<= secondDelimiterOffset` makes each side
    /// the inverse of the other for every position, and puts both sides of a delimiter — which is
    /// zero-width in the stored text — on the same offset, which is where a caret there belongs.
    ///
    /// Forward is unchanged; it already inverts correctly.
    fn transformed_to_original(&self, offset: usize) -> usize {
        if offset <= self.first_delimiter_offset {
            offset
        } else if offset <= self.second_delimiter_offset {
            offset - 1
        } else if offset <= self.date_format_length + 1 {
            offset - 2
        } else {
            self.date_format_length
        }
    }
}

/// Material Icons `edit` (24 dp) — the mode toggle while the calendar is showing
/// (`DisplayModeToggleButton`, `DatePicker.kt:1413`).
pub const EDIT_PATH: &str = "M3 17.25V21h3.75L17.81 9.94l-3.75-3.75L3 17.25zM20.71 7.04a.996.996 0 0 0 0-1.41l-2.34-2.34a.996.996 0 0 0-1.41 0l-1.83 1.83 3.75 3.75 1.83-1.83z";

/// Material Icons `date_range` (24 dp) — the mode toggle while the text field is showing
/// (`DatePicker.kt:1420`).
pub const DATE_RANGE_PATH: &str = "M9 11H7v2h2v-2zm4 0h-2v2h2v-2zm4 0h-2v2h2v-2zm2-7h-1V2h-2v2H8V2H6v2H5c-1.11 0-1.99.9-1.99 2L3 20a2 2 0 0 0 2 2h14c1.1 0 2-.9 2-2V6c0-1.1-.9-2-2-2zm0 16H5V9h14v11z";

/// The input field's padding, 24 dp at each end (`InputTextFieldPadding`, `DateInput.kt:441`).
pub const INPUT_TEXT_FIELD_PADDING: f32 = 24.0;

/// How long the entry field waits before taking focus for itself, material3's
/// `MotionTokens.DurationMedium2` (`DateInput.kt:259-266`). Long enough for the picker's own
/// entrance motion to have finished, so the caret does not arrive mid-animation.
pub const MODAL_MODE_SWITCH_FOCUS_DELAY_MS: u64 = 300;

/// The test tag on the date entry field, so a UI test can click and type into it without having to
/// find the field by its geometry.
pub const INPUT_FIELD_TEST_TAG: &str = "date-picker-input-field";

/// Test tag on the start-date field in range input mode.
pub const RANGE_START_INPUT_TEST_TAG: &str = "date-range-start-input-field";

/// Test tag on the end-date field in range input mode.
pub const RANGE_END_INPUT_TEST_TAG: &str = "date-range-end-input-field";

/// The test tag on the mode toggle in the header.
pub const MODE_TOGGLE_TEST_TAG: &str = "date-picker-mode-toggle";

/// The bottom padding the field carries only while no error is showing, so an error appearing as
/// supporting text does not make the container jump (`InputTextNonErroneousBottomPadding`,
/// `DateInput.kt:445`).
pub const INPUT_TEXT_NON_ERROROUS_BOTTOM_PADDING: f32 = 16.0;

/// The modal date picker's text entry half: one outlined field that takes the date as digits and
/// offers the locale's pattern as its placeholder (`DateInputContent`, `DateInput.kt:59-113`).
///
/// The field holds the eight digits with no delimiters — [`DateVisualTransformation`] is what puts
/// them on screen — and [`DatePickerState::validate_date_input`] is what decides whether an entry
/// may become the selection. An entry that is not complete, or that fails a check, leaves the
/// selection empty rather than committing something the field itself calls wrong.
#[composable]
pub fn date_input_content(ctx: &mut ComposeCtx, state: &DatePickerState) {
    let colors = date_picker_colors_with_styles(&WiniaTheme::colors());
    date_input_content_with_colors(ctx, state, &colors);
}

/// [`date_input_content`] painted with the caller's resolved [`DatePickerColors`].
#[composable]
pub fn date_input_content_with_colors(
    ctx: &mut ComposeCtx,
    state: &DatePickerState,
    colors: &DatePickerColors,
) {
    let model = state.calendar_model().clone();
    let selected = state.selected_date_millis();
    let year_range = state.year_range();
    let selectable = state.selectable_dates();
    ctx.changed(colors);
    ctx.changed(&selected);
    let validate_state = state.clone();
    let on_select_state = state.clone();
    let _ = (year_range, selectable);
    let field_box = Modifier::new()
        .fill_max_width()
        .padding_start(INPUT_TEXT_FIELD_PADDING)
        .padding_end(INPUT_TEXT_FIELD_PADDING)
        .padding_top(10.0);
    // Wrap the field in a padding Box instead of attaching padding directly onto TextField:
    // TextField places `self.modifier` INSIDE its own `min_width(280)` and border chrome, so
    // padding there inflates the outlined border to 328 dp while keeping it flush left.
    Stack::new().modifier(field_box).build(ctx, |ctx| {
        date_input_text_field(
            ctx,
            DateInputFieldSpec {
                label: DATE_INPUT_LABEL,
                test_tag: INPUT_FIELD_TEST_TAG,
                selected_millis: selected,
                model,
                auto_focus: true,
                clear_on_external_none: true,
                colors: colors.clone(),
                validate: Arc::new(move |parsed| validate_state.validate_date_input(parsed)),
                on_select: Arc::new(move |millis| on_select_state.set_selected_date_millis(millis)),
                modifier: Modifier::new().fill_max_width(),
            },
        );
    });
}

/// Configuration for one shared outlined date-entry text field (`DateInputTextField`,
/// `DateInput.kt:115-266`).
struct DateInputFieldSpec {
    label: &'static str,
    test_tag: &'static str,
    selected_millis: Option<i64>,
    model: CalendarModel,
    auto_focus: bool,
    clear_on_external_none: bool,
    colors: DatePickerColors,
    validate: Arc<dyn Fn(Option<CalendarDate>) -> String + Send + Sync>,
    on_select: Arc<dyn Fn(Option<i64>) + Send + Sync>,
    modifier: Modifier,
}

/// Shared outlined date-entry field used by single-date and date-range input modes.
#[composable]
fn date_input_text_field(ctx: &mut ComposeCtx, spec: DateInputFieldSpec) {
    let format = spec.model.date_input_format().clone();
    let pattern = format.pattern_with_delimiters().to_uppercase();
    let selected = spec.selected_millis;

    ctx.changed(&spec.colors);
    ctx.changed(&pattern);
    ctx.changed(&selected);

    let text: State<TextFieldValue> = ctx.remember(|| TextFieldValue::new(""));
    let error: State<String> = ctx.remember(String::new);
    let had_external_selection = ctx.remember(|| false);
    let last_written = ctx.remember(|| None::<i64>);
    let clear_on_external_none = spec.clear_on_external_none;

    // Sync external selection changes into the text field without resetting the caret on local edits.
    let effect_selected = selected;
    let effect_model = spec.model.clone();
    let effect_format = format.clone();
    let effect_text = text.clone();
    let effect_error = error.clone();
    let effect_last_written = last_written.clone();
    let effect_had_external = had_external_selection.clone();
    LaunchedEffect::new(selected).build(ctx, move |_scope| async move {
        if effect_last_written.peek() == effect_selected {
            return;
        }
        effect_last_written.set(effect_selected);
        let Some(millis) = effect_selected else {
            if clear_on_external_none && effect_had_external.peek() {
                effect_had_external.set(false);
                effect_text.set(TextFieldValue::new(""));
                effect_error.set(String::new());
            }
            return;
        };
        effect_had_external.set(true);
        effect_text.set(TextFieldValue::new(
            effect_model.format_with_pattern(millis, &effect_format),
        ));
        effect_error.set(String::new());
    });

    let focus = ctx.remember(crate::modifier::FocusRequester::new).get();
    if spec.auto_focus {
        let effect_focus = focus.clone();
        LaunchedEffect::new(()).build(ctx, move |_scope| async move {
            tokio::time::sleep(std::time::Duration::from_millis(
                MODAL_MODE_SWITCH_FOCUS_DELAY_MS,
            ))
            .await;
            effect_focus.request_focus();
        });
    }

    let on_value_change_model = spec.model.clone();
    let on_value_change_format = format.clone();
    let on_value_change_text = text.clone();
    let on_value_change_error = error.clone();
    let on_value_change_last = last_written.clone();
    let on_value_change_had_external = had_external_selection.clone();
    let on_value_change_validate = spec.validate.clone();
    let on_value_change_select = spec.on_select.clone();

    let message = error.get();
    let is_error = !message.trim().is_empty();

    let cached_transformation: Arc<dyn VisualTransformation> = ctx
        .remember(|| Arc::new(DateVisualTransformation::new(&format)) as Arc<dyn VisualTransformation>)
        .get();

    let field_semantics = if is_error {
        crate::semantics::SemanticsConfig::new()
            .state(crate::semantics::SemanticsState::new().error(message.clone()))
    } else {
        crate::semantics::SemanticsConfig::new()
    };

    let label_text = spec.label;
    let label_pattern = pattern.clone();
    let mut field = TextField::new(text.clone())
        .outlined()
        .single_line(true)
        .visual_transformation(cached_transformation)
        .label(move |ctx| {
            Text::new(label_text)
                .modifier(
                    Modifier::new().semantics(
                        crate::semantics::SemanticsConfig::new()
                            .content_description(format!("{label_text}, {label_pattern}")),
                    ),
                )
                .build(ctx);
        })
        .placeholder(move |ctx| {
            Text::new(pattern.clone())
                .modifier(Modifier::new().clear_and_set_semantics(crate::semantics::SemanticsConfig::new()))
                .build(ctx);
        })
        .on_value_change(move |value| {
            let raw = value.text.as_str();
            let width = on_value_change_format.pattern_length();
            if raw.len() > width || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return;
            }
            let digits = raw.to_string();
            on_value_change_text.set(value);
            if digits.is_empty() || digits.len() < width {
                on_value_change_error.set(String::new());
                on_value_change_last.set(None);
                on_value_change_had_external.set(false);
                on_value_change_select(None);
                return;
            }
            let parsed = on_value_change_model.parse(&digits, &on_value_change_format);
            let message = on_value_change_validate(parsed);
            on_value_change_error.set(message.clone());
            let millis = if message.is_empty() {
                parsed.map(|d| d.start_of_day_millis())
            } else {
                None
            };
            on_value_change_last.set(millis);
            on_value_change_had_external.set(millis.is_some());
            on_value_change_select(millis);
        })
        .is_error(is_error);
    if is_error {
        // Render error supporting text at 11 sp with compact padding so `MM/DD/YYYY` fits on one line
        // inside the 312 dp modal field without crowding the Cancel/OK row.
        let err_msg = message.clone();
        field = field.supporting_text(message).supporting_text_content(move |ctx| {
            Text::new(err_msg.clone()).font_size(11.0).max_lines(2).build(ctx);
        });
    }
    let bottom = if is_error {
        4.0
    } else {
        INPUT_TEXT_NON_ERROROUS_BOTTOM_PADDING
    };
    let field_mod = spec
        .modifier
        .test_tag(spec.test_tag)
        .semantics(field_semantics)
        .focus_requester(focus)
        .padding_bottom(bottom);
    field.modifier(field_mod).build(ctx);
}

/// Date-range dual text-entry fields (`DateRangeInputContent`, `DateRangeInput.kt:35-127`).
///
/// Unlike the single field, the start field alone auto-focuses. Validation checks pattern, year
/// range, `SelectableDates`, and inverted endpoints against the opposing date.
#[composable]
pub fn date_range_input_content(ctx: &mut ComposeCtx, state: &DateRangePickerState) {
    let colors = date_picker_colors_with_styles(&WiniaTheme::colors());
    date_range_input_content_with_colors(ctx, state, &colors);
}

/// [`date_range_input_content`] painted with the caller's resolved [`DatePickerColors`].
#[composable]
pub fn date_range_input_content_with_colors(
    ctx: &mut ComposeCtx,
    state: &DateRangePickerState,
    colors: &DatePickerColors,
) {
    let model = state.calendar_model().clone();
    let start = state.selected_start_date_millis();
    let end = state.selected_end_date_millis();
    ctx.changed(colors);
    ctx.changed(&start);
    ctx.changed(&end);

    let validate_start_state = state.clone();
    let select_start_state = state.clone();
    let validate_end_state = state.clone();
    let select_end_state = state.clone();
    // Keep the last non-None start/end values as opposing-endpoint drafts so a partial or
    // invalid edit clears state cleanly via `set_selection` without wiping the sibling field
    // (`DateRangeInput.kt:67-70`, `DateInput.kt:235-247`).
    let draft_start = ctx.remember(|| start);
    let draft_end = ctx.remember(|| end);
    if let Some(s) = start {
        draft_start.set(Some(s));
    }
    if let Some(e) = end {
        draft_end.set(Some(e));
    }
    let vs_draft_start = draft_start.clone();
    let vs_draft_end = draft_end.clone();
    let ss_draft_start = draft_start.clone();
    let ss_draft_end = draft_end.clone();
    let ve_draft_start = draft_start.clone();
    let ve_draft_end = draft_end.clone();
    let se_draft_start = draft_start.clone();
    let se_draft_end = draft_end.clone();
    Row::new()
        .modifier(
            Modifier::new()
                .fill_max_width()
                .padding_start(INPUT_TEXT_FIELD_PADDING)
                .padding_end(INPUT_TEXT_FIELD_PADDING)
                .padding_top(10.0),
        )
        .spacing(DateRangePickerDefaults::INPUT_FIELD_SPACING)
        .alignment(Alignment::Start)
        .build(ctx, |ctx| {
            // Start and end fields share equal halves (`weight(0.5)`). `Stack` isolates each
            // field's slot and keeps its outer width clamped by the weighted constraint.
            Stack::new()
                .modifier(Modifier::new().layout_weight(0.5))
                .build(ctx, |ctx| {
                    date_input_text_field(
                        ctx,
                        DateInputFieldSpec {
                            label: RANGE_START_HEADLINE,
                            test_tag: RANGE_START_INPUT_TEST_TAG,
                            selected_millis: start,
                            model: model.clone(),
                            auto_focus: true,
                            clear_on_external_none: false,
                            colors: colors.clone(),
                            validate: Arc::new(move |parsed| {
                                validate_start_state.validate_date_input(
                                    parsed,
                                    InputIdentifier::StartDateInput,
                                    vs_draft_start.peek(),
                                    vs_draft_end.peek(),
                                )
                            }),
                            on_select: Arc::new(move |next_start| {
                                ss_draft_start.set(next_start);
                                select_start_state.set_selection(next_start, ss_draft_end.peek());
                            }),
                            modifier: Modifier::new().fill_max_width(),
                        },
                    );
                });
            Stack::new()
                .modifier(Modifier::new().layout_weight(0.5))
                .build(ctx, |ctx| {
                    date_input_text_field(
                        ctx,
                        DateInputFieldSpec {
                            label: RANGE_END_HEADLINE,
                            test_tag: RANGE_END_INPUT_TEST_TAG,
                            selected_millis: end,
                            model,
                            auto_focus: false,
                            clear_on_external_none: false,
                            colors: colors.clone(),
                            validate: Arc::new(move |parsed| {
                                validate_end_state.validate_date_input(
                                    parsed,
                                    InputIdentifier::EndDateInput,
                                    ve_draft_start.peek(),
                                    ve_draft_end.peek(),
                                )
                            }),
                            on_select: Arc::new(move |next_end| {
                                se_draft_end.set(next_end);
                                select_end_state.set_selection(se_draft_start.peek(), next_end);
                            }),
                            modifier: Modifier::new().fill_max_width(),
                        },
                    );
                });
        });
}

/// The button that moves between the calendar and the text field
/// (`DisplayModeToggleButton`, `DatePicker.kt:1401-1425`).
///
/// Neither icon is auto-mirrored: material3 gives `Icon` no `autoMirrored`, and the pair means
/// "edit" and "calendar" rather than a direction.
pub(super) fn display_mode_toggle(
    ctx: &mut ComposeCtx,
    display_mode: DisplayMode,
    on_toggle: impl Fn() + Send + Sync + 'static,
    color: Color,
) {
    let (path, description) = match display_mode {
        DisplayMode::Picker => (EDIT_PATH, SWITCH_TO_INPUT_MODE_DESCRIPTION),
        DisplayMode::Input => (DATE_RANGE_PATH, SWITCH_TO_CALENDAR_MODE_DESCRIPTION),
    };
    ctx.changed(&display_mode);
    ctx.changed(&color);
    crate::components::tooltip::Tooltip::new(description).build(ctx, |ctx| {
        IconButton::new()
            .on_click(on_toggle)
            .modifier(Modifier::new().test_tag(MODE_TOGGLE_TEST_TAG))
            .build(ctx, |ctx| {
                Icon::svg_path(path)
                    .tint(color)
                    .modifier(Modifier::new().semantics(
                        crate::semantics::SemanticsConfig::new().content_description(description),
                    ))
                    .build(ctx);
            });
    });
}
