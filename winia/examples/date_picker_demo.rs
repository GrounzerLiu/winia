//! DatePicker demo — the modal dialog, the docked picker, input mode, and a custom policy.
//!
//! Run with: `cargo run --release -p winia --example date_picker_demo`
//! (build with `--features debug-server` additionally for the stdin capture commands).
//! The release profile matters: three lazy month lists make the dev (opt0) build scroll at
//! single-digit fps (measured ~53 ms frames), while release frames are ~10 ms.

use std::sync::Arc;
use winia::components::date_picker::{
    AllDates, CalendarLocale, CalendarModel, DatePicker, DatePickerColors, DatePickerDialog,
    DatePickerState, DatePickerStateInit, DateRangePicker, DateRangePickerState,
    DateRangePickerStateInit, DisplayMode, DockedDatePicker, SelectableDates,
    remember_date_picker_state, remember_date_range_picker_state,
};
use winia::prelude::*;

#[path = "common/settings.rs"]
mod settings;

const CARD: Color = Color {
    r: 0x2A,
    g: 0x27,
    b: 0x2E,
    a: 255,
};
const MUTED: Color = Color {
    r: 0x9E,
    g: 0x9A,
    b: 0xA6,
    a: 255,
};

/// A weekdays-only policy: Saturday and Sunday refuse selection. The day of week comes from
/// the epoch offset — day 0 (1970-01-01) was a Thursday, which is 4 with Sunday as 0.
struct WeekdaysOnly;

impl SelectableDates for WeekdaysOnly {
    fn is_selectable_date(&self, utc_time_millis: i64) -> bool {
        let days = utc_time_millis.div_euclid(86_400_000);
        (1..=5).contains(&(days + 4).rem_euclid(7))
    }
}

/// The UTC-midnight millis of a calendar date, through the same model the picker reads.
fn millis_of(year: i32, month: u32, day: u32) -> i64 {
    CalendarModel::new(CalendarLocale::default())
        .month_of(year, month)
        .start_utc_time_millis
        + (day as i64 - 1) * 86_400_000
}

/// The selection as the header would say it (each call reads the state's selection, so a
/// readout composed from this recomposes when the selection moves).
fn describe(state: &DatePickerState) -> String {
    match state.selected_date_millis() {
        Some(millis) => state.calendar_model().format_date(millis, false),
        None => "no date selected".to_string(),
    }
}

pub fn main() {
    winia::run_app!(|ctx| {
        WiniaTheme::auto(ctx, |ctx| {
            Window::new()
                .size(1000.0, 1000.0)
                .title("Date picker demo")
                .build(ctx, |ctx| {
                    settings::shell("Date picker", ctx, demo_body);
                });
        });
    });
}

#[composable]
fn demo_body(ctx: &mut ComposeCtx, scaffold: ScaffoldContentPadding) {
    let scroll = ctx.remember(ScrollState::new).get();
    let locale = CalendarLocale::default();

    // The policy Arcs are REMEMBERED, never minted per composition:
    // `remember_date_picker_state` re-applies the policy on every pass, and a fresh Arc
    // identity each pass notifies every picker reading it, recomposing them forever
    // (measured: ~40 passes/s with the default init, which mints a new AllDates Arc).
    // Stable instances make the re-apply a no-op.
    let all_dates: Arc<dyn SelectableDates> =
        ctx.remember(|| Arc::new(AllDates) as Arc<dyn SelectableDates>).get();
    let weekdays: Arc<dyn SelectableDates> =
        ctx.remember(|| Arc::new(WeekdaysOnly) as Arc<dyn SelectableDates>).get();

    // Card 1: the modal dialog flow. The confirm button reads the selection at click time.
    let dialog_state = remember_date_picker_state(
        ctx,
        locale.clone(),
        DatePickerStateInit {
            initial_selected_date_millis: Some(millis_of(2024, 3, 15)),
            selectable_dates: all_dates.clone(),
            ..DatePickerStateInit::default()
        },
    );
    let dialog_visible = ctx.remember(|| false);
    let dialog_readout = ctx.remember(|| "nothing picked yet".to_string());

    // Card 2: the docked picker inline. Day taps write the selection immediately;
    // OK/Cancel only notify, so the readout is where a caller snapshots or restores.
    let docked_state = remember_date_picker_state(
        ctx,
        locale.clone(),
        DatePickerStateInit {
            initial_selected_date_millis: Some(millis_of(2024, 3, 15)),
            selectable_dates: all_dates.clone(),
            ..DatePickerStateInit::default()
        },
    );
    let docked_readout = ctx.remember(|| "nothing confirmed yet".to_string());

    // Card 3: input mode. The header toggle swaps calendar and text field; typed entries
    // commit through the same selection, and invalid ones never reach it.
    let input_state = remember_date_picker_state(
        ctx,
        locale.clone(),
        DatePickerStateInit {
            initial_display_mode: DisplayMode::Input,
            selectable_dates: all_dates.clone(),
            ..DatePickerStateInit::default()
        },
    );

    // Card 4: a custom policy (weekdays only, 2020..2030) with an explicit colour set.
    let custom_state = remember_date_picker_state(
        ctx,
        locale.clone(),
        DatePickerStateInit {
            initial_selected_date_millis: Some(millis_of(2024, 3, 15)),
            year_range: 2020..=2030,
            selectable_dates: weekdays,
            ..DatePickerStateInit::default()
        },
    );

    // Card 5: DateRangePicker with vertical months list and dual-field input mode.
    let range_state = remember_date_range_picker_state(
        ctx,
        locale.clone(),
        DateRangePickerStateInit {
            initial_selected_start_date_millis: Some(millis_of(2024, 3, 10)),
            initial_selected_end_date_millis: Some(millis_of(2024, 3, 20)),
            initial_displayed_month_millis: Some(millis_of(2024, 3, 1)),
            selectable_dates: all_dates.clone(),
            ..DateRangePickerStateInit::default()
        },
    );

    Column::new()
        .spacing(14.0)
        .modifier(
            Modifier::new()
                .fill_max_size()
                .padding_sides(scaffold.start, scaffold.top, scaffold.end, scaffold.bottom)
                .padding(16.0)
                .vertical_scroll(scroll),
        )
        .build(ctx, |ctx| {
            Text::new(
                "Modal dialog, docked inline picker, typed input mode, and a custom policy with colours.",
            )
                .font_size(13.0)
                .color(MUTED)
                .build(ctx);

            // 1. The modal dialog.
            card(ctx, |ctx| {
                caption(ctx, "DatePickerDialog — open, pick, confirm");
                Text::new(dialog_readout.get())
                    .font_size(13.0)
                    .modifier(Modifier::new().test_tag("dp-dialog-readout"))
                    .build(ctx);
                Button::new()
                    .on_click({
                        let visible = dialog_visible.clone();
                        move || visible.set(true)
                    })
                    .modifier(Modifier::new().test_tag("dp-open-dialog"))
                    .build(ctx, |ctx| {
                        Text::new("Open date picker").build(ctx);
                    });
                let confirm_state = dialog_state.clone();
                let confirm_visible = dialog_visible.clone();
                let confirm_readout = dialog_readout.clone();
                let dismiss_visible = dialog_visible.clone();
                DatePickerDialog::new(dialog_state.clone(), dialog_visible.get())
                    .on_dismiss_request({
                        let visible = dialog_visible.clone();
                        move || visible.set(false)
                    })
                    .dismiss_button(move |ctx| {
                        let visible = dismiss_visible.clone();
                        Button::text()
                            .on_click(move || visible.set(false))
                            .build(ctx, |ctx| {
                                Text::new("Cancel").build(ctx);
                            });
                    })
                    .confirm_button(move |ctx| {
                        let picked = describe(&confirm_state);
                        let readout = confirm_readout.clone();
                        let visible = confirm_visible.clone();
                        Button::new()
                            .on_click(move || {
                                readout.set(picked.clone());
                                visible.set(false);
                            })
                            .build(ctx, |ctx| {
                                Text::new("OK").build(ctx);
                            });
                    })
                    .build(ctx);
            });

            // 2. The docked picker, inline.
            card(ctx, |ctx| {
                caption(ctx, "DockedDatePicker — inline; OK/Cancel only notify");
                Text::new(docked_readout.get())
                    .font_size(13.0)
                    .modifier(Modifier::new().test_tag("dp-docked-readout"))
                    .build(ctx);
                let ok_state = docked_state.clone();
                let ok_readout = docked_readout.clone();
                let cancel_readout = docked_readout.clone();
                DockedDatePicker::new(docked_state.clone())
                    .on_confirm(move || ok_readout.set(String::from("confirmed: ") + &describe(&ok_state)))
                    .on_dismiss(move || {
                        cancel_readout.set("cancelled (selection kept)".to_string())
                    })
                    .modifier(Modifier::new().test_tag("dp-docked"))
                    .build(ctx);
            });

            // 3. Input mode (toggle back to the calendar from the header).
            card(ctx, |ctx| {
                caption(ctx, "Input mode — type MM/DD/YYYY; invalid entries never commit");
                Text::new(describe(&input_state))
                    .font_size(13.0)
                    .modifier(Modifier::new().test_tag("dp-input-readout"))
                    .build(ctx);
                DatePicker::new(input_state.clone())
                    .modifier(Modifier::new().test_tag("dp-input-picker"))
                    .build(ctx);
            });

            // 4. Custom policy with an explicit colour set.
            card(ctx, |ctx| {
                caption(ctx, "Custom policy + colours — weekdays only, 2020..2030, blue container");
                Text::new(describe(&custom_state))
                    .font_size(13.0)
                    .modifier(Modifier::new().test_tag("dp-custom-readout"))
                    .build(ctx);
                let mut custom_colors = DatePickerColors::from_theme(&WiniaTheme::colors());
                custom_colors.container = Color::from_argb(255, 214, 228, 255);
                custom_colors.title_content = Color::from_argb(255, 28, 39, 64);
                custom_colors.headline_content = Color::from_argb(255, 16, 26, 48);
                custom_colors.weekday_content = Color::from_argb(255, 28, 39, 64);
                custom_colors.navigation_content = Color::from_argb(255, 28, 39, 64);
                custom_colors.day_content = Color::from_argb(255, 16, 26, 48);
                custom_colors.year_content = Color::from_argb(255, 28, 39, 64);
                custom_colors.today_content = Color::from_argb(255, 24, 72, 168);
                custom_colors.today_border = Color::from_argb(255, 24, 72, 168);
                custom_colors.selected_container = Color::from_argb(255, 24, 72, 168);
                custom_colors.selected_content = Color::WHITE;
                custom_colors.divider = Color::from_argb(255, 152, 174, 216);
                DatePicker::new(custom_state.clone())
                    .colors(custom_colors)
                    .modifier(Modifier::new().test_tag("dp-custom-picker"))
                    .build(ctx);
            });

            // 5. Date range picker (picker mode <-> dual input fields).
            card(ctx, |ctx| {
                caption(ctx, "DateRangePicker — vertical months list, range band, and dual inputs");
                Text::new(describe_range(&range_state))
                    .font_size(13.0)
                    .modifier(Modifier::new().test_tag("drp-readout"))
                    .build(ctx);
                DateRangePicker::new(range_state.clone())
                    .modifier(Modifier::new().test_tag("drp-picker"))
                    .build(ctx);
            });
        });
}

#[composable]
fn caption(ctx: &mut ComposeCtx, text: &str) {
    Text::new(text).font_size(12.0).color(MUTED).build(ctx);
}

#[composable]
fn card(ctx: &mut ComposeCtx, body: impl FnOnce(&mut ComposeCtx)) {
    Stack::new()
        .modifier(
            Modifier::new()
                .fill_max_width()
                .padding(16.0)
                .background(CARD, Shape::rounded(12.0)),
        )
        .build(ctx, |ctx| {
            Column::new()
                .spacing(10.0)
                .modifier(Modifier::new().fill_max_width())
                .build(ctx, |ctx| body(ctx));
        });
}

fn describe_range(state: &DateRangePickerState) -> String {
    let model = state.calendar_model();
    let start = state
        .selected_start_date_millis()
        .map(|m| model.format_date(m, false))
        .unwrap_or_else(|| "none".to_string());
    let end = state
        .selected_end_date_millis()
        .map(|m| model.format_date(m, false))
        .unwrap_or_else(|| "none".to_string());
    format!("{start} - {end}")
}
