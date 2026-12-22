use super::*;

/// Test tag on the range picker's vertical months list.
pub const RANGE_MONTHS_LIST_TAG: &str = "drp-months-list";
/// Prefix for test tags on individual range day cells (`drp-day-2024-03-15`).
pub const RANGE_DAY_TAG_PREFIX: &str = "drp-day-";
/// Test tag on the range picker headline container.
pub const RANGE_HEADLINE_TAG: &str = "drp-headline";

/// Material 3 modal date range picker (`DateRangePicker`, `DateRangePicker.kt:105-196`).
///
/// Uses a fixed weekday row over a continuous vertical `LazyColumn` of months in picker mode
/// (no year-selection overlay, matching Material 3), and swaps to [`date_range_input_content`]
/// in `DisplayMode::Input`.
pub struct DateRangePicker {
    state: DateRangePickerState,
    title: Option<String>,
    title_is_default: bool,
    show_mode_toggle: bool,
    colors: Option<DatePickerColors>,
    modifier: Modifier,
}

impl DateRangePicker {
    /// A range picker over `state` with Material 3 defaults.
    pub fn new(state: DateRangePickerState) -> Self {
        Self {
            state,
            title: Some(DateRangePickerDefaults::TITLE.to_string()),
            title_is_default: true,
            show_mode_toggle: true,
            colors: None,
            modifier: Modifier::new(),
        }
    }

    /// Overrides the picker colour set (defaults to theme + [`DatePickerStyling`]).
    pub fn colors(mut self, colors: DatePickerColors) -> Self {
        self.colors = Some(colors);
        self
    }

    /// Overrides the title slot (`None` removes it).
    pub fn title(mut self, title: Option<impl Into<String>>) -> Self {
        self.title = title.map(Into::into);
        self.title_is_default = false;
        self
    }

    /// Shows or hides the calendar/input display-mode toggle button.
    pub fn show_mode_toggle(mut self, show: bool) -> Self {
        self.show_mode_toggle = show;
        self
    }

    /// Applies a modifier to the picker container.
    pub fn modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = modifier;
        self
    }

    /// Composes the range picker.
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        let colors = self
            .colors
            .unwrap_or_else(|| date_picker_colors_with_styles(&WiniaTheme::colors()));
        let model = self.state.calendar_model().clone();
        let state = self.state.clone();
        let display_mode = state.display_mode();
        let start_millis = state.selected_start_date_millis();
        let end_millis = state.selected_end_date_millis();
        let displayed_month = state.displayed_month_millis();
        let title = self.title.clone();
        let title_is_default = self.title_is_default;
        let show_mode_toggle = self.show_mode_toggle;

        ctx.changed(&colors);
        ctx.changed(&title);
        ctx.changed(&title_is_default);
        ctx.changed(&show_mode_toggle);
        ctx.changed(&display_mode);
        ctx.changed(&start_millis);
        ctx.changed(&end_millis);
        ctx.changed(&displayed_month);

        let month_rows = ctx.remember(LazyListState::new).get();
        let on_toggle_display_mode = {
            let state = state.clone();
            move || {
                let next = match state.display_mode() {
                    DisplayMode::Picker => DisplayMode::Input,
                    DisplayMode::Input => DisplayMode::Picker,
                };
                state.set_display_mode(next);
            }
        };

        let container = self
            .modifier
            .then(Modifier::new().width(DatePickerDefaults::CONTAINER_WIDTH))
            .background(colors.container, Shape::Rectangle);

        Column::new()
            .modifier(container)
            .arrangement(Arrangement::Start)
            .build(ctx, |ctx| {
                let effective_title = if title_is_default && display_mode == DisplayMode::Input {
                    Some(DateRangePickerDefaults::INPUT_TITLE.to_string())
                } else {
                    title.clone()
                };
                range_header(
                    ctx,
                    &state,
                    effective_title.as_deref(),
                    &colors,
                    display_mode,
                    show_mode_toggle,
                    on_toggle_display_mode,
                );
                if display_mode == DisplayMode::Input {
                    date_range_input_content_with_colors(ctx, &state, &colors);
                    return;
                }
                let range = state.year_range();
                let first_month = model
                    .month_of(*range.start(), 1)
                    .start_utc_time_millis;
                sync_range_month_list(ctx, &state, &model, &month_rows, first_month);
                Column::new()
                    .modifier(
                        Modifier::new()
                            .fill_max_width()
                            .padding_horizontal(DatePickerDefaults::HORIZONTAL_PADDING),
                    )
                    .arrangement(Arrangement::Start)
                    .build(ctx, |ctx| {
                        weekday_row(ctx, &model, &colors);
                        vertical_months_list(ctx, &state, &model, &colors, &month_rows);
                    });
            });
    }
}

/// Header for `DateRangePicker` (`DateEntryContainer` + `DateRangePickerTitle` +
/// `DateRangePickerHeadline`, `DateRangePicker.kt:379-535`).
fn range_header(
    ctx: &mut ComposeCtx,
    state: &DateRangePickerState,
    title: Option<&str>,
    colors: &DatePickerColors,
    display_mode: DisplayMode,
    show_mode_toggle: bool,
    on_toggle_display_mode: impl Fn() + Send + Sync + 'static,
) {
    let model = state.calendar_model();
    let start = state.selected_start_date_millis();
    let end = state.selected_end_date_millis();
    let start_label = start
        .map(|m| model.format_date(m, false))
        .unwrap_or_else(|| DateRangePickerDefaults::START_HEADLINE.to_string());
    let end_label = end
        .map(|m| model.format_date(m, false))
        .unwrap_or_else(|| DateRangePickerDefaults::END_HEADLINE.to_string());
    let no_selection = match display_mode {
        DisplayMode::Picker => DatePickerDefaults::NO_SELECTION_DESCRIPTION,
        DisplayMode::Input => DATE_INPUT_NO_INPUT_DESCRIPTION,
    };
    let start_verbose = start
        .map(|m| model.format_date(m, true))
        .unwrap_or_else(|| no_selection.to_string());
    let end_verbose = end
        .map(|m| model.format_date(m, true))
        .unwrap_or_else(|| no_selection.to_string());
    let headline_desc = format!(
        "{}: {start_verbose}, {}: {end_verbose}",
        DateRangePickerDefaults::START_HEADLINE,
        DateRangePickerDefaults::END_HEADLINE,
    );
    let title = title.map(str::to_string);
    let title_color = colors.title_content;
    let headline_color = colors.headline_content;
    let divider_color = colors.divider;
    let header_mod = if title.is_some() {
        Modifier::new()
            .fill_max_width()
            .min_height(DateRangePickerDefaults::HEADER_MIN_HEIGHT)
    } else {
        Modifier::new().fill_max_width()
    };

    ctx.changed(&title);
    ctx.changed(&title_color);
    ctx.changed(&start_label);
    ctx.changed(&end_label);
    ctx.changed(&headline_desc);
    ctx.changed(&headline_color);
    ctx.changed(&display_mode);
    ctx.changed(&show_mode_toggle);
    Column::new()
        .modifier(header_mod)
        .arrangement(Arrangement::SpaceBetween)
        .build(ctx, |ctx| {
            if let Some(text) = title.as_deref() {
                ProvideTextStyle(WiniaTheme::typography().label_large.clone(), ctx, |ctx| {
                    Text::new(text.to_string())
                        .color(title_color)
                        .modifier(
                            Modifier::new()
                                .fill_max_width()
                                .padding_start(DatePickerDefaults::TITLE_START_PADDING)
                                .padding_end(DateRangePickerDefaults::TITLE_END_PADDING)
                                .padding_top(DatePickerDefaults::TITLE_TOP_PADDING),
                        )
                        .build(ctx);
                });
            }
            let arrangement = if show_mode_toggle {
                Arrangement::SpaceBetween
            } else {
                Arrangement::Start
            };
            ctx.changed(&start_label);
            ctx.changed(&end_label);
            ctx.changed(&headline_desc);
            ctx.changed(&headline_color);
            ctx.changed(&display_mode);
            ctx.changed(&show_mode_toggle);
            Row::new()
                .modifier(Modifier::new().fill_max_width())
                .arrangement(arrangement)
                .alignment(Alignment::Center)
                .build(ctx, |ctx| {
                        ProvideTextStyle(WiniaTheme::typography().title_large.clone(), ctx, |ctx| {
                            // Use 18 sp headline inside the 360 dp column so two formatted dates
                            // ("Mar 10, 2024 - Mar 20, 2024") fit without clipping at the toggle.
                            let headline_font_size = 16.0;
                            ctx.changed(&start_label);
                            ctx.changed(&end_label);
                            ctx.changed(&headline_desc);
                            ctx.changed(&headline_color);
                            Row::new()
                                .spacing(DateRangePickerDefaults::HEADLINE_SPACING)
                                .alignment(Alignment::Center)
                                .modifier(
                                    Modifier::new()
                                        .layout_weight(1.0)
                                        .padding_start(DatePickerDefaults::TITLE_START_PADDING)
                                        .padding_end(8.0)
                                        .padding_bottom(DateRangePickerDefaults::HEADLINE_BOTTOM_PADDING)
                                        .test_tag(RANGE_HEADLINE_TAG)
                                        .clear_and_set_semantics(
                                            crate::semantics::SemanticsConfig::new()
                                                .content_description(headline_desc)
                                                .live_region(crate::semantics::LiveRegionMode::Polite),
                                        ),
                                )
                                .build(ctx, |ctx| {
                                    Text::new(start_label).font_size(headline_font_size).color(headline_color).max_lines(1).build(ctx);
                                    Text::new("-").font_size(headline_font_size).color(headline_color).max_lines(1).build(ctx);
                                    Text::new(end_label).font_size(headline_font_size).color(headline_color).max_lines(1).build(ctx);
                                });
                        });
                    if show_mode_toggle {
                        display_mode_toggle(ctx, display_mode, on_toggle_display_mode, headline_color);
                    }
                });
        });
    Divider::horizontal().color(divider_color).build(ctx);
}

/// Syncs `VerticalMonthsList` scroll anchor with `state.displayed_month_millis` using
/// non-reactive `Backchannel` slots to avoid self-invalidation loops.
fn sync_range_month_list(
    ctx: &mut ComposeCtx,
    state: &DateRangePickerState,
    model: &CalendarModel,
    list: &LazyListState,
    first_month: i64,
) {
    let range = state.year_range();
    let page_of = |month_millis: i64| model.month_of_millis(month_millis).index_in(&range).max(0) as usize;
    let month_of = |page: usize| model.plus_months(first_month, page as i64).start_utc_time_millis;
    let published = ctx.remember_backchannel(|| i64::MIN);
    let pending = ctx.remember_backchannel(|| None::<usize>);
    let waited = ctx.remember_backchannel(|| 0u8);

    let displayed = state.displayed_month_millis();
    let actual = list.first_visible();
    match pending.peek() {
        Some(target) if actual != target => {
            let count = waited.peek();
            if count < MAX_WAIT_FRAMES {
                waited.set(count + 1);
                return;
            }
            pending.set(None);
        }
        Some(_) => {
            pending.set(None);
            waited.set(0);
        }
        None => {}
    }
    if displayed != published.peek() {
        let target = page_of(displayed);
        if actual == target {
            published.set(displayed);
            waited.set(0);
        } else if list.is_scrolling() && waited.peek() < MAX_WAIT_FRAMES {
            waited.set(waited.peek() + 1);
        } else {
            list.scroll_to_item(target, 0.0);
            pending.set(Some(target));
            published.set(displayed);
            waited.set(0);
        }
        return;
    }
    waited.set(0);
    let landed = month_of(actual);
    if landed != displayed {
        state.set_displayed_month_millis(landed);
        published.set(landed);
    }
}

/// Continuous vertical scrolling list of months (`VerticalMonthsList`,
/// `DateRangePicker.kt:834-943`).
fn vertical_months_list(
    ctx: &mut ComposeCtx,
    state: &DateRangePickerState,
    model: &CalendarModel,
    colors: &DatePickerColors,
    list: &LazyListState,
) {
    let range = state.year_range();
    let first_month = model.month_of(*range.start(), 1).start_utc_time_millis;
    let page_count = CalendarModel::number_of_months_in_range(&range).max(0) as usize;
    let today = state.today_millis();
    let start_millis = state.selected_start_date_millis();
    let end_millis = state.selected_end_date_millis();
    let selectable = state.selectable_dates();
    let list_model = model.clone();
    let list_state_for_pages = state.clone();
    let list_colors = colors.clone();
    let direction = crate::layout::direction::current();

    // Declare selection and colors on the LazyColumn itself so a range tap breaks the
    // LazyColumn group Skip and recomposes the visible month items (`list.rs:1022-1055`).
    ctx.changed(&start_millis);
    ctx.changed(&end_millis);
    ctx.changed(&list_colors);
    ctx.changed(&direction);
    LazyColumn::new()
        .state(list.clone())
        // Each month item has fixed height: 20 top + 20 title_small line + 8 bottom + 288 grid = 336 dp.
        // Setting item_main_size makes unmeasured jump_request math exact so initial scroll lands on
        // the displayed month instead of jumping to an estimate-clamped index (~2010).
        .item_main_size(
            DateRangePickerDefaults::MONTH_SUBHEAD_TOP_PADDING
                + 20.0
                + DateRangePickerDefaults::MONTH_SUBHEAD_BOTTOM_PADDING
                + DatePickerDefaults::MONTH_HEIGHT,
        )
        .beyond_bounds(1)
        .modifier(
            Modifier::new()
                .fill_max_width()
                .height(DateRangePickerDefaults::DEFAULT_CALENDAR_VIEWPORT_HEIGHT)
                .test_tag(RANGE_MONTHS_LIST_TAG)
                // Override the list axis range to 0..0 so screen readers traverse outside the visible
                // month list instead of scrolling it by default (`DateRangePicker.kt:883`).
                .semantics(
                    crate::semantics::SemanticsConfig::new()
                        .vertical_scroll_axis_range(crate::semantics::ScrollAxisRange::zero()),
                ),
        )
        .items(
            page_count,
            // Mix selection endpoints into the item key so LazyColumn's inner item wrapper
            // group re-enters when start/end changes instead of Skipping on unchanged
            // CollectionItemInfo (`layout/lazy/list.rs:1040-1045`).
            move |index: usize| {
                let s = start_millis.map(|m| m as u64).unwrap_or(u64::MAX);
                let e = end_millis.map(|m| m as u64).unwrap_or(u64::MAX - 1);
                (index as u64)
                    ^ s.rotate_left(17)
                    ^ e.rotate_left(41)
            },
            move |ctx, index| {
                let month = list_model.plus_months(first_month, index as i64);
                let start_date = start_millis.map(date_of_millis);
                let end_date = end_millis.map(date_of_millis);
                let range_info = match (start_date, end_date) {
                    (Some(s), Some(e)) => SelectedRangeInfo::calculate(&month, s, e),
                    _ => None,
                };
                let subhead = list_model.format_month_year(month.start_utc_time_millis);
                let grid = MonthGrid::of(month, None, today, selectable.as_ref());
                ctx.changed(&start_millis);
                ctx.changed(&end_millis);
                ctx.changed(&range_info);
                ctx.changed(&list_colors);
                ctx.changed(&direction);
                Column::new()
                    .modifier(Modifier::new().fill_max_width())
                    .arrangement(Arrangement::Start)
                    .build(ctx, |ctx| {
                        ProvideTextStyle(WiniaTheme::typography().title_small.clone(), ctx, |ctx| {
                            Text::new(subhead)
                                .color(list_colors.subhead_content)
                                .modifier(
                                    Modifier::new()
                                        .padding_start(DateRangePickerDefaults::MONTH_SUBHEAD_START_PADDING)
                                        .padding_top(DateRangePickerDefaults::MONTH_SUBHEAD_TOP_PADDING)
                                        .padding_bottom(DateRangePickerDefaults::MONTH_SUBHEAD_BOTTOM_PADDING),
                                )
                                .build(ctx);
                        });
                        range_month_grid(
                            ctx,
                            &list_state_for_pages,
                            &list_model,
                            &grid,
                            start_millis,
                            end_millis,
                            range_info,
                            &list_colors,
                            direction,
                        );
                    });
            },
        )
        .build(ctx);
}

/// Computes the rectangle strips for `drawRangeBackground` (`DateRangePicker.kt:1039-1115`)
/// so the same math drives both Skia drawing and unit tests.
pub fn range_background_rects(
    info: SelectedRangeInfo,
    grid_width: f32,
    is_rtl: bool,
) -> Vec<skia_safe::Rect> {
    let item_w = DatePickerDefaults::ACCESSIBLE_SIZE;
    let item_h = DatePickerDefaults::ACCESSIBLE_SIZE;
    let band_h = DatePickerDefaults::DAY_CELL;
    let band_pad_y = (item_h - band_h) / 2.0;
    let gap = (grid_width - DAYS_IN_WEEK as f32 * item_w) / DAYS_IN_WEEK as f32;
    let (x1, y1) = info.grid_start;
    let (x2, y2) = info.grid_end;
    let mut start_x = x1 as f32 * (item_w + gap)
        + if info.first_is_selection_start { item_w / 2.0 } else { 0.0 }
        + gap / 2.0;
    let start_y = y1 as f32 * item_h + band_pad_y;
    let mut end_x = x2 as f32 * (item_w + gap)
        + if info.last_is_selection_end { item_w / 2.0 } else { item_w }
        + gap / 2.0;
    let end_y = y2 as f32 * item_h + band_pad_y;
    if is_rtl {
        start_x = grid_width - start_x;
        end_x = grid_width - end_x;
    }
    let mut rects = Vec::new();
    let push_norm = |rects: &mut Vec<skia_safe::Rect>, x: f32, y: f32, w: f32, h: f32| {
        let left = x.min(x + w);
        let right = x.max(x + w);
        if right > left && h > 0.0 {
            rects.push(skia_safe::Rect::from_ltrb(left, y, right, y + h));
        }
    };
    let first_w = if y1 == y2 {
        end_x - start_x
    } else if is_rtl {
        -start_x
    } else {
        grid_width - start_x
    };
    push_norm(&mut rects, start_x, start_y, first_w, band_h);
    if y1 != y2 {
        for row in (y1 + 1)..y2 {
            let y = row as f32 * item_h + band_pad_y;
            push_norm(&mut rects, 0.0, y, grid_width, band_h);
        }
        let last_left = if is_rtl { grid_width } else { 0.0 };
        let last_w = if is_rtl { end_x - grid_width } else { end_x };
        push_norm(&mut rects, last_left, end_y, last_w, band_h);
    }
    rects
}

#[derive(Debug)]
struct RangeBackgroundNode {
    info: SelectedRangeInfo,
    color: Color,
    is_rtl: bool,
}

impl crate::modifier::DrawNode for RangeBackgroundNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        let mut paint = skia_safe::Paint::default();
        paint.set_anti_alias(true);
        paint.set_style(skia_safe::PaintStyle::Fill);
        paint.set_color(crate::graphics::skia_color(self.color));
        for strip in range_background_rects(self.info, rect.width(), self.is_rtl) {
            canvas.draw_rect(
                skia_safe::Rect::from_ltrb(
                    rect.left + strip.left,
                    rect.top + strip.top,
                    rect.left + strip.right,
                    rect.top + strip.bottom,
                ),
                &paint,
            );
        }
    }

    fn node_key(&self) -> String {
        format!(
            "range-bg:{:?}:{:?}:{}:{}:{:02x}{:02x}{:02x}{:02x}:{}",
            self.info.grid_start,
            self.info.grid_end,
            self.info.first_is_selection_start,
            self.info.last_is_selection_end,
            self.color.a,
            self.color.r,
            self.color.g,
            self.color.b,
            self.is_rtl,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn range_month_grid(
    ctx: &mut ComposeCtx,
    state: &DateRangePickerState,
    model: &CalendarModel,
    grid: &MonthGrid,
    start_millis: Option<i64>,
    end_millis: Option<i64>,
    range_info: Option<SelectedRangeInfo>,
    colors: &DatePickerColors,
    direction: crate::layout::LayoutDirection,
) {
    let rows = grid.rows().map(<[DayCell]>::to_vec).collect::<Vec<_>>();
    let is_rtl = direction == crate::layout::LayoutDirection::Rtl;
    let mut col_mod = Modifier::new()
        .fill_max_width()
        .height(DatePickerDefaults::MONTH_HEIGHT);
    if let Some(info) = range_info {
        col_mod = col_mod.draw_node(RangeBackgroundNode {
            info,
            color: colors.day_in_selection_range_container,
            is_rtl,
        });
    }
    ctx.changed(&start_millis);
    ctx.changed(&end_millis);
    ctx.changed(&range_info);
    ctx.changed(colors);
    ctx.changed(&is_rtl);
    Column::new()
        .modifier(col_mod)
        .arrangement(Arrangement::SpaceEvenly)
        .build(ctx, |ctx| {
            ProvideTextStyle(WiniaTheme::typography().body_large.clone(), ctx, |ctx| {
                for row in &rows {
                    ctx.changed(&start_millis);
                    ctx.changed(&end_millis);
                    ctx.changed(colors);
                    Row::new()
                        .modifier(Modifier::new().fill_max_width())
                        .arrangement(Arrangement::SpaceEvenly)
                        .alignment(Alignment::Center)
                        .build(ctx, |ctx| {
                            for cell in row {
                                if cell.is_outside_month {
                                    Stack::new()
                                        .modifier(Modifier::new().size(
                                            DatePickerDefaults::ACCESSIBLE_SIZE,
                                            DatePickerDefaults::ACCESSIBLE_SIZE,
                                        ))
                                        .build(ctx, |_| {});
                                    continue;
                                }
                                let is_start = start_millis == Some(cell.utc_time_millis);
                                let is_end = end_millis == Some(cell.utc_time_millis);
                                let in_range = match (start_millis, end_millis) {
                                    (Some(s), Some(e)) => cell.utc_time_millis >= s && cell.utc_time_millis <= e,
                                    _ => false,
                                };
                                ctx.changed(&is_start);
                                ctx.changed(&is_end);
                                ctx.changed(&in_range);
                                ctx.changed(colors);
                                Stack::new()
                                    .alignment(Alignment::Center)
                                    .modifier(Modifier::new().size(
                                        DatePickerDefaults::ACCESSIBLE_SIZE,
                                        DatePickerDefaults::ACCESSIBLE_SIZE,
                                    ))
                                    .build(ctx, |ctx| {
                                        range_day_cell(
                                            ctx,
                                            state,
                                            model,
                                            cell,
                                            start_millis,
                                            end_millis,
                                            colors,
                                        );
                                    });
                            }
                        });
                }
            });
        });
}

fn range_day_cell(
    ctx: &mut ComposeCtx,
    state: &DateRangePickerState,
    model: &CalendarModel,
    cell: &DayCell,
    start_millis: Option<i64>,
    end_millis: Option<i64>,
    colors: &DatePickerColors,
) {
    let millis = cell.utc_time_millis;
    let is_start = start_millis == Some(millis);
    let is_end = end_millis == Some(millis);
    let selected = is_start || is_end;
    let in_range = match (start_millis, end_millis) {
        (Some(s), Some(e)) => millis >= s && millis <= e,
        _ => false,
    };
    let date = date_of_millis(millis);
    let tag = format!("{RANGE_DAY_TAG_PREFIX}{:04}-{:02}-{:02}", date.year, date.month, date.day);
    let description = day_content_description_with_range(model, cell, true, is_start, is_end, in_range);
    let state_for_click = state.clone();
    let mut surface = Surface::new()
        .shape(Shape::Circle)
        .color(colors.day_container(selected, cell.is_enabled))
        .content_color(colors.day_label_with_range(selected, in_range, cell.is_enabled, cell.is_today))
        .enabled(cell.is_enabled)
        .selectable(selected, move || state_for_click.select_date(millis))
        .modifier(
            Modifier::new()
                .size(DatePickerDefaults::DAY_CELL, DatePickerDefaults::DAY_CELL)
                .test_tag(tag)
                .semantics(
                    crate::semantics::SemanticsConfig::new()
                        .role(crate::semantics::SemanticsRole::Button)
                        .merge_descendants(true)
                        .content_description(description)
                        .state(
                            crate::semantics::SemanticsState::new()
                                .selected(selected)
                                .enabled(cell.is_enabled),
                        ),
                ),
        );
    if cell.is_today && !selected {
        surface = surface.border(SurfaceBorder::new(
            DatePickerDefaults::TODAY_OUTLINE_WIDTH,
            colors.today_border,
        ));
    }
    surface.build(ctx, |ctx| {
        Stack::new()
            .alignment(Alignment::Center)
            .modifier(Modifier::new().fill_max_size())
            .build(ctx, |ctx| {
                Text::new(cell.day.to_string())
                    .modifier(
                        Modifier::new()
                            .clear_and_set_semantics(crate::semantics::SemanticsConfig::new()),
                    )
                    .build(ctx);
            });
    });
}
