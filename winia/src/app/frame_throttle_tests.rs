use super::{PerWindow, should_request_redraw};
use crate::app::{
    DEFAULT_FRAME_INTERVAL, advance_frame_deadline, frame_throttle_due,
    interval_from_millihertz, min_deadline, rephase_deadline_for_interval,
};
use std::time::{Duration, Instant};

#[test]
fn request_at_exact_interval_allowed() {
    let t0 = Instant::now();
    let interval = Duration::from_millis(16);
    assert!(should_request_redraw(t0, t0 + interval, interval));
}

#[test]
fn request_below_interval_blocked() {
    // I-ε (ε=1 ns): the edge of the halving regression; a render later than the request must not
    // push the next request out to 2I.
    let t0 = Instant::now();
    let interval = Duration::from_millis(16);
    assert!(!should_request_redraw(
        t0,
        t0 + interval - Duration::from_nanos(1),
        interval
    ));
}

#[test]
fn request_after_two_intervals_allowed() {
    let t0 = Instant::now();
    let interval = Duration::from_millis(16);
    assert!(should_request_redraw(t0, t0 + interval * 2, interval));
}

#[test]
fn request_at_zero_blocked() {
    let t0 = Instant::now();
    let interval = Duration::from_millis(16);
    assert!(!should_request_redraw(t0, t0, interval));
}

#[test]
fn request_over_interval_allowed() {
    let t0 = Instant::now();
    let interval = Duration::from_millis(16);
    assert!(should_request_redraw(
        t0,
        t0 + interval + Duration::from_millis(1),
        interval
    ));
}

/// Shift + wheel: the vertical delta becomes horizontal, and the vertical component is cleared.
#[test]
fn shift_wheel_delta_becomes_horizontal() {
    assert_eq!(
        super::scroll_delta_with_shift(0.0, -20.0, true),
        (-20.0, 0.0)
    );
    assert_eq!(super::scroll_delta_with_shift(0.0, 20.0, true), (20.0, 0.0));
    assert_eq!(super::scroll_delta_with_shift(5.0, 0.0, false), (5.0, 0.0));
    assert_eq!(
        super::scroll_delta_with_shift(0.0, 10.0, false),
        (0.0, 10.0)
    );
}

#[test]
fn per_window_modifiers_are_independent() {
    let theme = crate::theme::ThemeColors::default_light();
    let mut first = PerWindow::new(Box::new(|_| {}), 100.0, 100.0, theme.clone());
    let mut second = PerWindow::new(Box::new(|_| {}), 100.0, 100.0, theme);
    first.modifiers = winit::keyboard::ModifiersState::default();
    second.modifiers = winit::keyboard::ModifiersState::default();
    assert_eq!(first.modifiers, second.modifiers);
}

/// Applying a scroll delta to a Column: find the scroll node, update the offset, then clamp.
#[test]
fn scroll_delta_applies_to_column() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();
    let scroll = crate::modifier::ScrollState::new();
    let scroll2 = scroll.clone();
    composer.compose(crate::compose!(|ctx| {
        crate::layout::Column::new()
            .modifier(
                crate::modifier::Modifier::new()
                    .fill_max_size()
                    .vertical_scroll(scroll2),
            )
            .build(ctx, |ctx| {
                // The content is taller than the 600 viewport (~19 px per line x 40 lines ~ 760).
                for _ in 0..40 {
                    crate::components::Text::new("line content line content").build(ctx);
                }
            });
    }));
    composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 600.0));
    let root = composer.layout_root_idx().unwrap();
    assert_eq!(scroll.offset.get(), 0.0);
    let consumed = super::scroll::apply_scroll_delta(
        composer.arena_nodes_mut(),
        root,
        0.0,
        -200.0, // a negative dy scrolls down (the content moves up, matching winit's wheel semantics)
        crate::unit::Density::from_density(1.0),
    );
    assert!(consumed.y != 0.0, "the scroll delta should be consumed");
    assert!(
        scroll.offset.get() > 0.0,
        "the offset should be > 0 after scrolling (got {})",
        scroll.offset.get()
    );
}

#[test]
fn default_frame_interval_matches_60hz_and_zero_mhz_is_none() {
    assert_eq!(DEFAULT_FRAME_INTERVAL, Duration::from_nanos(16_666_667));
    assert_eq!(interval_from_millihertz(0), None);
    assert_eq!(
        interval_from_millihertz(60_000),
        Some(Duration::from_nanos(16_666_666))
    );
    assert_eq!(
        interval_from_millihertz(300_000),
        Some(Duration::from_nanos(3_333_333))
    );
}

#[test]
fn min_deadline_keeps_earliest_across_mixed_sources() {
    let t0 = Instant::now();
    let anim = t0 + Duration::from_micros(3_333);
    let tap = t0 + Duration::from_millis(300);
    let refresh = t0 + Duration::from_millis(120);
    let mut dl = None;
    dl = min_deadline(dl, anim);
    dl = min_deadline(dl, tap);
    dl = min_deadline(dl, refresh);
    assert_eq!(dl, Some(anim));
}

#[test]
fn strict_frame_throttle_holds_owed_redraw_until_deadline() {
    let t0 = Instant::now();
    let interval = Duration::from_micros(3_333);
    let due = t0 + interval;
    assert_eq!(
        frame_throttle_due(Some(due), t0, interval, t0 + Duration::from_millis(1)),
        Err(due)
    );
    assert_eq!(frame_throttle_due(Some(due), t0, interval, due), Ok(()));
    assert_eq!(
        frame_throttle_due(None, t0, interval, t0 + Duration::from_millis(1)),
        Err(t0 + interval)
    );
    assert_eq!(frame_throttle_due(None, t0, interval, t0 + interval), Ok(()));
}

#[test]
fn advance_frame_deadline_phase_locks_and_resets_after_stall() {
    let t0 = Instant::now();
    let interval = Duration::from_micros(3_333);
    let prev = t0 + interval;
    let slight_overshoot = prev + Duration::from_micros(400);
    assert_eq!(
        advance_frame_deadline(Some(prev), slight_overshoot, interval),
        prev + interval
    );
    let stalled = prev + interval + Duration::from_micros(1);
    assert_eq!(
        advance_frame_deadline(Some(prev), stalled, interval),
        stalled + interval
    );
}

#[test]
fn rephase_deadline_adapts_immediately_on_refresh_rate_change() {
    let t0 = Instant::now();
    let slow = Duration::from_nanos(16_666_667);
    let fast = Duration::from_nanos(3_333_333);
    let old_due = t0 + slow;
    let now = t0 + Duration::from_millis(2);
    // 60 Hz -> 300 Hz must not sleep until the stale 60 Hz deadline.
    assert_eq!(
        rephase_deadline_for_interval(Some(old_due), t0, now, fast),
        Some(t0 + fast)
    );
    // If already past the faster interval, clamp to now so the next pass runs immediately.
    let late = t0 + Duration::from_millis(6);
    assert_eq!(
        rephase_deadline_for_interval(Some(old_due), t0, late, fast),
        Some(late)
    );
    // 300 Hz -> 60 Hz extends the phase to the new 60 Hz interval.
    assert_eq!(
        rephase_deadline_for_interval(Some(t0 + fast), t0, now, slow),
        Some(t0 + slow)
    );
    assert_eq!(rephase_deadline_for_interval(None, t0, now, fast), None);
}

#[test]
fn earliest_wakeup_deadline_ignores_disabled_window_and_picks_min_timer() {
    let now = Instant::now();
    let theme = crate::theme::ThemeColors::default_light();
    let mut state = super::AppState {
        platform: Default::default(),
        windows: std::collections::HashMap::new(),
        saveable: std::collections::HashMap::new(),
        pending_content: Vec::new(),
        parent_window_id: None,
        init: None,
        root: None,
        was_animating: false,
    };
    let mut pw = PerWindow::new(Box::new(|_| {}), 100.0, 100.0, theme);
    pw.clock.render_disabled = true;
    pw.clock.force_redraw = true;
    pw.clock.next_frame_deadline = Some(now + Duration::from_millis(2));
    let refresh_due = now + Duration::from_millis(80);
    pw.clock.pending_refresh_check_at = Some(refresh_due);
    pw.input.pending_taps.push(crate::input::gesture::PendingTap {
        slot_key: 1,
        node_id: 1,
        pos: (1.0, 1.0),
        overlay_id: None,
        deadline: now + Duration::from_millis(300),
    });
    state
        .windows
        .insert(winit::window::WindowId::from_raw(1), pw);
    // Render-disabled window must ignore its 2 ms frame retry and still wake for the 80 ms refresh check (not 300 ms tap).
    assert_eq!(state.earliest_wakeup_deadline(now), Some(refresh_due));
}
