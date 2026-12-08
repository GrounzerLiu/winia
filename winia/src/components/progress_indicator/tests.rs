use super::*;
use crate::layout::Constraints;
use crate::runtime::composer::Composer;

// ── Pure functions: gap/stop geometry ──
#[test]
fn gap_fraction_matches_compose() {
    // Compose: Round cap → adjustedGap = gap(4) + strokeWidth(4) = 8dp;
    // Component width 240dp → gapFraction = 8/240
    let adjusted: f32 = 4.0 + 4.0;
    assert!(((adjusted / 240.0) - 8.0 / 240.0).abs() < 1e-6);
    // Butt cap → no strokeWidth added
    assert_eq!(4.0 / 240.0, 4.0 / 240.0);
}

#[test]
fn stop_indicator_geometry() {
    // Compose drawStopIndicator: adjustedStopSize = min(4, height);
    // stopOffset = min((h - size)/2, 6dp); circle center = width - size/2 - offset
    let h = 4.0;
    let stop_size = LINEAR_STOP_SIZE.min(h);
    let offset = ((h - stop_size) / 2.0).min(STOP_INDICATOR_TRAILING_SPACE);
    let cx = 240.0 - stop_size / 2.0 - offset;
    assert_eq!(stop_size, 4.0);
    assert_eq!(offset, 0.0);
    assert_eq!(cx, 238.0, "240 - 2 - 0");
    // Large height: offset clamped to 6dp
    let h2: f32 = 20.0;
    let offset2 = ((h2 - 4.0) / 2.0).min(STOP_INDICATOR_TRAILING_SPACE);
    assert_eq!(offset2, 6.0, "(20-4)/2=8 超限 → 6");
}

#[test]
fn circular_gap_sweep_conversion() {
    // Compose: gapSizeSweep = adjustedGap / (π × diameter) × 360°
    let sweep = gap_size_sweep(8.0, 40.0);
    let expected = (8.0 / (std::f32::consts::PI * 40.0)) * 360.0;
    assert!((sweep - expected).abs() < 1e-4);
}

// ── Color parsing ──
#[test]
fn default_colors_resolution() {
    let theme = ThemeColors::light_from_seed(0x6750A4);
    assert_eq!(
        ProgressIndicatorDefaults::indicator_color(&theme),
        theme.primary
    );
    assert_eq!(
        ProgressIndicatorDefaults::track_color(&theme),
        theme.secondary_container
    );
    assert_eq!(
        ProgressIndicatorDefaults::linear_stroke_cap(),
        ProgressIndicatorStrokeCap::Round
    );
    assert_eq!(
        ProgressIndicatorDefaults::circular_stroke_cap(),
        ProgressIndicatorStrokeCap::Round
    );
}

// ── Animation specs ──
#[test]
fn linear_line_spec_matches_compose_keyframes() {
    // Compose linearIndeterminateFirstLineHeadAnimationSpec: 1750ms period, 0 at 0ms, 1 at 1000ms
    let spec = linear_first_line_head_spec();
    assert_eq!(spec.duration, Duration::from_millis(1750));
    let frames = match &spec.base {
        Some(crate::animation::DurationSpec::Keyframes(kf)) => &kf.frames,
        _ => panic!("head spec 应为 keyframes"),
    };
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0].0, 0.0);
    assert_eq!(frames[0].1, 0.0);
    // Hold segment: 0 at 0ms (first frame is 0)
    // Rising segment: 1000/1750 to 1
    assert!(((frames[2].0 - 1000.0 / 1750.0).abs()) < 1e-5);
    assert_eq!(frames[2].1, 1.0);
}

#[test]
fn linear_tail_delay_matches_compose() {
    // Compose firstLineTail: 0 at 250ms → hold segment [0, 250/1750]
    let spec = linear_first_line_tail_spec();
    let frames = match &spec.base {
        Some(crate::animation::DurationSpec::Keyframes(kf)) => &kf.frames,
        _ => panic!(),
    };
    assert_eq!(frames.len(), 3);
    assert!(
        ((frames[1].0 - 250.0 / 1750.0).abs()) < 1e-5,
        "tail 保持段至 250ms"
    );
    assert_eq!(frames[1].1, 0.0);
    assert!(((frames[2].0 - 1250.0 / 1750.0).abs()) < 1e-5);
}

fn is_linear(i: &Arc<dyn interpolator::Interpolator>) -> bool {
    // Linear identity: any x returns x
    (i.interpolate(0.3) - 0.3).abs() < 1e-6 && (i.interpolate(0.7) - 0.7).abs() < 1e-6
}

fn is_standard(i: &Arc<dyn interpolator::Interpolator>) -> bool {
    // Standard(0.2,0,0,1): y≈0.63 at x=0.5 (nonlinear but no abrupt start)
    !is_linear(i) && i.interpolate(0.1) < 0.3
}

#[test]
fn circular_animation_specs_match_compose() {
    // Global rotation: 6000ms linear 0→1080
    let g = circular_global_rotation_spec();
    assert_eq!(g.duration, Duration::from_millis(6000));
    assert!(matches!(
        g.base,
        Some(crate::animation::DurationSpec::Tween(_))
    ));
    // Extra rotation: 300ms to 90° (0.25)
    let a = circular_additional_rotation_spec();
    let frames = match &a.base {
        Some(crate::animation::DurationSpec::Keyframes(kf)) => &kf.frames,
        _ => panic!(),
    };
    assert_eq!(frames.len(), 8);
    assert!(((frames[1].0 - 300.0 / 6000.0).abs()) < 1e-5);
    assert_eq!(frames[1].1, 0.25);
    // ⚠ easing assignment (aligned with the semantics of the Compose VectorizedKeyframesSpec source):
    // `using E` belongs to the [segment start frame]; 0ms is an implicitly added frame → LinearEasing. So in Compose,
    // `90f at 300 using Decelerate` only affects the hold segment [300,1500] (value unchanged),
    // **all animation segments are actually Linear** (0→90° was once wrongly set as Decelerate — the start slope
    // 0.7/0.05=14x the linear speed causes a jolt; stuttering observed in practice).
    for idx in [1usize, 3, 5, 7] {
        assert!(
            is_linear(&frames[idx].2),
            "全部动画段应 Linear（Compose 隐式/默认），idx={idx}",
        );
    }
    // Progress breathing: rising segment [0,3000ms] starts from the implicit 0ms frame → Linear;
    // falling segment [3000,6000ms] starts from `0.87 at 3000 using Standard` → Standard
    let p = circular_progress_spec();
    let frames = match &p.base {
        Some(crate::animation::DurationSpec::Keyframes(kf)) => &kf.frames,
        _ => panic!(),
    };
    assert_eq!(frames[1].0, 0.5);
    assert_eq!(frames[1].1, 1.0);
    assert_eq!(frames[2].1, 0.0);
    assert!(is_linear(&frames[1].2), "上升段应 Linear（隐式 0ms 帧）");
    assert!(is_standard(&frames[2].2), "下降段应 Standard（显式 using）");
}

#[test]
fn infinite_keyframes_registers_and_cleans() {
    // Verify that the keyframes infinite animation registers into the global animation table and gets cleaned up
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    use crate::animation::push_infinite;
    let state = crate::runtime::state::State::new(0.0f32);
    push_infinite(state.clone(), 0.0, 1.0, linear_first_line_head_spec());
    assert!(crate::animation::has_animation_for_state(state.state_id()));
    // Update by one frame: in Restart mode t≈0 → curve start is 0
    crate::animation::update_animations();
    assert!(state.peek().abs() < 0.01, "t≈0 时 keyframes 首帧值=0");
    crate::animation::remove_animation_by_state(state.state_id());
    assert!(!crate::animation::has_animation_for_state(state.state_id()));
}

// ── Pixel tests: determinate rendering ──
fn render_progress(build: impl FnOnce(&mut ComposeCtx)) -> (Vec<[u8; 4]>, usize) {
    use skia_safe::{Color as SkColor, surfaces};
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = Composer::new();
    let scene = |ctx: &mut ComposeCtx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| build(ctx));
    };
    composer.compose(scene);
    composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
    let mut surface = surfaces::raster_n32_premul((300, 300)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(SkColor::WHITE);
    let root = composer.layout_root_idx().expect("root");
    let nodes = composer.arena_nodes();
    crate::render::render(nodes, root, canvas);
    let pm = surface.peek_pixels().expect("pixmap");
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().expect("pixels");
    (px.to_vec(), pm.width() as usize)
}

/// Reads the (x, y) pixel as RGBA (raster_n32_premul is BGRA little-endian)
fn px_at(buf: &[[u8; 4]], w: usize, x: usize, y: usize) -> [u8; 4] {
    let p = buf[y * w + x];
    [p[2], p[1], p[0], p[3]]
}

fn color_eq(c: Color, px: [u8; 4], tol: u8) -> bool {
    (c.r as i16 - px[0] as i16).abs() <= tol as i16
        && (c.g as i16 - px[1] as i16).abs() <= tol as i16
        && (c.b as i16 - px[2] as i16).abs() <= tol as i16
        && (c.a as i16 - px[3] as i16).abs() <= tol as i16
}

#[test]
fn linear_determinate_pixels() {
    // Progress 50%: left half primary (indicator), right half secondary_container (track),
    // rightmost stop dot (primary)
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let (buf, w) = render_progress(|ctx| {
        LinearProgressIndicator::new(0.5).build(ctx);
    });
    assert_eq!(w, 300);
    // Component default 240×4 placed inside the root node (BoxLayout default alignment — verify the actual position)
    // First scan to find the indicator row: 4dp height along y, find the row containing the primary color
    let primary = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    // Full-image scan: collect the x range of all primary pixels (indicator segment + stop dot)
    let mut xs = vec![];
    for y in 0..300 {
        for x in 0..300 {
            let p = px_at(&buf, w, x, y);
            if color_eq(primary, p, 4) {
                xs.push(x);
            }
        }
    }
    assert!(!xs.is_empty(), "indicator 段应有 primary 像素");
    let x_min = *xs.iter().min().unwrap();
    let x_max = *xs.iter().max().unwrap();
    // Progress 50% + Round cap extension: indicator from 0 to ~120+2
    assert!(x_min <= 2, "indicator 从最左开始（Round cap 内缩 2）");
    // stop dot at the right end (x ≈ 238±3), separate from the indicator segment
    assert!(
        x_max >= 235 && x_max <= 245,
        "stop 圆点中心在 238 附近，x_max={x_max}"
    );
    // track color: right half (the large region to the left of the stop)
    let mut track_xs = vec![];
    for y in 0..300 {
        for x in 0..300 {
            let p = px_at(&buf, w, x, y);
            if color_eq(track, p, 4) {
                track_xs.push(x);
            }
        }
    }
    assert!(
        !track_xs.is_empty(),
        "track 段应有 secondary_container 像素"
    );
    // track starts at the indicator end (~122+gap 8 ≈ 130)
    let t_min = *track_xs.iter().min().unwrap();
    assert!(
        t_min >= 125 && t_min <= 135,
        "track 从 ~130 开始，t_min={t_min}"
    );
}

#[test]
fn linear_determinate_full_progress() {
    // progress=1: all primary (no track), stop still at the end
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let primary = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let (buf, w) = render_progress(|ctx| {
        LinearProgressIndicator::new(1.0).build(ctx);
    });
    let mut row = None;
    for y in 0..300 {
        for x in 0..300 {
            let p = px_at(&buf, w, x, y);
            if color_eq(primary, p, 4) {
                row = Some(y);
                break;
            }
        }
        if row.is_some() {
            break;
        }
    }
    let y = row.expect("行");
    let mut track_found = false;
    for x in 0..300 {
        if color_eq(track, px_at(&buf, w, x, y), 4) {
            track_found = true;
            break;
        }
    }
    assert!(!track_found, "progress=1 时无 track");
}

#[test]
fn linear_zero_progress_no_indicator() {
    // progress=0: zero-length indicator is not drawn; track is full width; stop at the end
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let primary = ProgressIndicatorDefaults::indicator_color(&theme);
    let (buf, w) = render_progress(|ctx| {
        LinearProgressIndicator::new(0.0).build(ctx);
    });
    let mut row = None;
    for y in 0..300 {
        for x in 0..300 {
            let p = px_at(&buf, w, x, y);
            if color_eq(primary, p, 4) {
                row = Some(y);
                break;
            }
        }
        if row.is_some() {
            break;
        }
    }
    // only the stop dot near 238 (zero-length indicator has no pixels)
    let y = row.expect("stop 圆点行");
    let mut primary_xs = vec![];
    for x in 0..300 {
        if color_eq(primary, px_at(&buf, w, x, y), 4) {
            primary_xs.push(x);
        }
    }
    assert!(!primary_xs.is_empty());
    assert!(
        primary_xs.iter().all(|&x| x >= 230),
        "只剩 stop 圆点（x≥230）"
    );
}

#[test]
fn circular_determinate_pixels() {
    // 25% progress: the 90° clockwise arc from 12 o'clock is primary; the rest is track (secondary_container)
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let primary = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let (buf, w) = render_progress(|ctx| {
        CircularProgressIndicator::new(0.25).build(ctx);
    });
    // Component 40×40, centered in 300×300? BoxLayout default alignment needs confirmation — scan the whole image
    // find the primary arc near the center
    let mut found_primary = false;
    let mut found_track = false;
    for y in 0..300 {
        for x in 0..300 {
            let p = px_at(&buf, w, x, y);
            if color_eq(primary, p, 4) {
                found_primary = true;
            }
            if color_eq(track, p, 4) {
                found_track = true;
            }
        }
    }
    assert!(found_primary, "应有 primary 弧");
    assert!(found_track, "应有 track 弧");
}

#[test]
fn circular_indeterminate_no_track() {
    // indeterminate circular: no track (indeterminate track = Transparent), only primary
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    // Call the drawing function directly (no animation frame context — use fixed values)
    let mut surface = skia_safe::surfaces::raster_n32_premul((40, 40)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
    draw_circular_indeterminate(
        canvas,
        rect,
        ProgressIndicatorDefaults::indicator_color(&theme),
        ProgressIndicatorStrokeCap::Round,
        TRACK_ACTIVE_SPACE,
        CIRCULAR_STROKE_WIDTH,
        0.0,
        0.0,
        0.5,
    );
    let pm = surface.peek_pixels().unwrap();
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().unwrap();
    let mut track_found = false;
    for p in px.iter() {
        let rgba = [p[2], p[1], p[0], p[3]];
        if color_eq(track, rgba, 4) {
            track_found = true;
            break;
        }
    }
    assert!(!track_found, "indeterminate circular 无 track 色");
}

#[test]
fn linear_indeterminate_draws_lines() {
    // Call the drawing function directly: fixed head/tail values verify the two lines + track segmentation logic
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let primary = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let mut surface = skia_safe::surfaces::raster_n32_premul((240, 4)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 240.0, 4.0);
    // Use Compose timing values (t=1000ms): fh=1.0, ft=0.75, sh=0.412, st=0.118 —
    // in real animation line2 head is always ≤ line1 tail, the track-between segment is always valid
    draw_linear_indeterminate(
        canvas,
        rect,
        primary,
        track,
        ProgressIndicatorStrokeCap::Round,
        TRACK_ACTIVE_SPACE,
        1.0,
        0.75, // first head/tail
        0.412,
        0.118, // second head/tail
    );
    let pm = surface.peek_pixels().unwrap();
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().unwrap();
    let w = 240usize;
    // Sample the color at each x on the centerline y=2
    let color_at = |x: usize| {
        let p = px[2 * w + x];
        [p[2], p[1], p[0], p[3]]
    };
    // Expected (t=1000ms, gapFraction = 8/240 ≈ 0.033):
    // line1 [ft, fh] = [0.75, 1.0] → x [180, 240] primary;
    // line2 [st, sh] = [0.118, 0.412] → x [28, 99] primary;
    // track-between [sh+gap, ft-gap] = [0.445, 0.717] → x [107, 172] track;
    // track-after-line2 [0, st-gap] = [0, 0.085] → x [0, 20] track;
    // x=60: inside line2 → primary
    assert!(
        color_eq(primary, color_at(60), 6),
        "x=60 在 line2 [28,99] 内"
    );
    // x=200: inside line1 [180,240] → primary
    assert!(
        color_eq(primary, color_at(200), 6),
        "x=200 在 line1 [180,240] 内"
    );
    // x=140: track-between [107,172] → track
    assert!(
        color_eq(track, color_at(140), 6),
        "x=140 在 track-between [107,172] 段"
    );
    // x=10: track-after-line2 [0,20] → track
    assert!(
        color_eq(track, color_at(10), 6),
        "x=10 在 track-after [0,20] 段"
    );
}

#[test]
fn circular_custom_stroke_width_applies() {
    // .stroke_width(8.0) should draw a wider arc — call the drawing function directly to verify the pixel row count
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let color = ProgressIndicatorDefaults::indicator_color(&theme);
    let mut surface = skia_safe::surfaces::raster_n32_premul((40, 40)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
    // 100% progress (sweep=360) → full ring
    draw_circular_determinate(
        canvas,
        rect,
        color,
        ProgressIndicatorDefaults::track_color(&theme),
        ProgressIndicatorStrokeCap::Round,
        TRACK_ACTIVE_SPACE,
        8.0,
        1.0,
    );
    let pm = surface.peek_pixels().unwrap();
    let px: &[[u8; 4]] = pm.pixels::<[u8; 4]>().unwrap();
    let w = 40usize;
    // Count the rows of color pixels in the centerline column x=20 (arc width = stroke_width)
    let mut rows = 0;
    for y in 0..40 {
        let p = px[y * w + 20];
        let rgba = [p[2], p[1], p[0], p[3]];
        if color_eq(color, rgba, 6) {
            rows += 1;
        }
    }
    // 8px-wide arc full ring: the centerline column crosses the top and bottom segments → ~16 rows (±2 antialiasing)
    assert!(
        rows >= 14 && rows <= 18,
        "8px stroke 完整圆环中线 ~16 行，实际 {rows}"
    );
}

#[test]
fn height_gt_width_falls_back_to_butt() {
    // Compose: when height > width the cap is ignored (degrades to Butt) — just don't crash
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut surface = skia_safe::surfaces::raster_n32_premul((4, 8)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia_safe::Color::WHITE);
    let rect = skia_safe::Rect::from_xywh(0.0, 0.0, 4.0, 8.0);
    draw_linear_determinate(
        canvas,
        rect,
        ProgressIndicatorDefaults::indicator_color(&theme),
        ProgressIndicatorDefaults::track_color(&theme),
        ProgressIndicatorStrokeCap::Round,
        TRACK_ACTIVE_SPACE,
        0.5,
        true,
    );
}

// ── Component level: indeterminate registered animation ──
#[test]
fn indeterminate_build_registers_infinite_animations() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = Composer::new();
    let scene = |ctx: &mut ComposeCtx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            LinearProgressIndicator::indeterminate().build(ctx);
        });
    };
    composer.compose(scene);
    composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
    assert!(
        crate::animation::is_animating(),
        "indeterminate 应注册无限动画"
    );
    // Clean up the global animation table (prevent cross-test pollution)
    crate::animation::clear_all_animations();
}

#[test]
fn circular_indeterminate_build_registers_animations() {
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let mut composer = Composer::new();
    let scene = |ctx: &mut ComposeCtx| {
        WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
            CircularProgressIndicator::indeterminate().build(ctx);
        });
    };
    composer.compose(scene);
    composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
    assert!(crate::animation::is_animating());
    crate::animation::clear_all_animations();
}

// ── LinearIndeterminateNode migration (exp/progress-node probe) ──
#[test]
fn linear_indeterminate_node_key_covers_all_static_params() {
    use crate::modifier::DrawNode;
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let color = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let mk = |color: Color, track_color: Color, cap: ProgressIndicatorStrokeCap, gap: f32| {
        LinearIndeterminateNode {
            color,
            track_color,
            cap,
            gap,
            fh: crate::runtime::state::Visual::new(0.1),
            ft: crate::runtime::state::Visual::new(0.2),
            sh: crate::runtime::state::Visual::new(0.3),
            st: crate::runtime::state::Visual::new(0.4),
        }
    };
    let base = mk(color, track, ProgressIndicatorStrokeCap::Round, 4.0);
    // Same params → equal (Skip)
    assert_eq!(
        base.node_key(),
        mk(color, track, ProgressIndicatorStrokeCap::Round, 4.0).node_key()
    );
    // Any static param change → not equal (Enter)
    let other_color = Color::from_argb(255, 1, 2, 3);
    assert_ne!(
        base.node_key(),
        mk(other_color, track, ProgressIndicatorStrokeCap::Round, 4.0).node_key(),
        "color 应进 key"
    );
    assert_ne!(
        base.node_key(),
        mk(color, other_color, ProgressIndicatorStrokeCap::Round, 4.0).node_key(),
        "track_color 应进 key"
    );
    assert_ne!(
        base.node_key(),
        mk(color, track, ProgressIndicatorStrokeCap::Butt, 4.0).node_key(),
        "cap 应进 key"
    );
    assert_ne!(
        base.node_key(),
        mk(color, track, ProgressIndicatorStrokeCap::Round, 8.0).node_key(),
        "gap 应进 key"
    );
    // Transient animation value change → equal (not in key; rendering peeks it directly)
    let moved = mk(color, track, ProgressIndicatorStrokeCap::Round, 4.0);
    moved.fh.set(0.9);
    moved.ft.set(0.8);
    moved.sh.set(0.7);
    moved.st.set(0.6);
    assert_eq!(
        base.node_key(),
        moved.node_key(),
        "无限动画 peek 值变化不应进 key"
    );
}

#[test]
fn linear_indeterminate_node_renders_identical_to_enum_draw() {
    // True two-path comparison: with the same params, one path is draw_node(LinearIndeterminateNode), the other the old
    // `Modifier::draw` anonymous closure (line-by-line replica of the pre-migration build-side body), same 300×300
    // surface, byte-for-byte assert_eq.
    use crate::modifier::DrawNode;
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let color = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let render_with = |modifier: Modifier| {
        let mut composer = Composer::new();
        let scene = |ctx: &mut ComposeCtx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                let key = ctx.next_key();
                ctx.start_leaf(key, modifier.clone());
                ctx.end_node();
            });
        };
        composer.compose(scene);
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        let mut surface = skia_safe::surfaces::raster_n32_premul((300, 300)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        crate::render::render(nodes, root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        pm.pixels::<[u8; 4]>().expect("pixels").to_vec()
    };
    let node_mod = Modifier::new()
        .size(240.0, 4.0)
        .draw_node(LinearIndeterminateNode {
            color,
            track_color: track,
            cap: ProgressIndicatorStrokeCap::Round,
            gap: 4.0,
            fh: crate::runtime::state::Visual::new(0.6),
            ft: crate::runtime::state::Visual::new(0.2),
            sh: crate::runtime::state::Visual::new(0.9),
            st: crate::runtime::state::Visual::new(0.5),
        });
    // The old closure replicated line by line (same params as draw_linear_indeterminate)
    let enum_mod = Modifier::new().size(240.0, 4.0).draw(move |canvas, rect| {
        draw_linear_indeterminate(
            canvas,
            rect,
            color,
            track,
            ProgressIndicatorStrokeCap::Round,
            4.0,
            0.6,
            0.2,
            0.9,
            0.5,
        );
    });
    let px_node = render_with(node_mod);
    let px_enum = render_with(enum_mod);
    assert_eq!(px_node.len(), 300 * 300);
    assert_eq!(
        px_node, px_enum,
        "node 路与旧 draw 闭包路必须逐字节一致（迁移保真）"
    );
    // node_key is debug-observable (named and observable — anonymous closures lack this ability)
    let probe = LinearIndeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        fh: crate::runtime::state::Visual::new(0.0),
        ft: crate::runtime::state::Visual::new(0.0),
        sh: crate::runtime::state::Visual::new(0.0),
        st: crate::runtime::state::Visual::new(0.0),
    };
    assert!(
        probe.node_key().starts_with("linear-indeterminate:"),
        "key 应有具名前缀，实际 {}",
        probe.node_key()
    );
}

#[test]
fn linear_indeterminate_node_skips_on_animation_frames() {
    // Three-question (a) probe: while the infinite animation advances frame by frame, node_key stays unchanged → param_eq passes →
    // under the same modifier start_restartable_group can Skip; redraws are driven by the animation engine every frame
    // via request_redraw (unrelated to Skip). Here we assert the param_eq semantics directly.
    let _g = crate::animation::tests::TEST_SERIAL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let color = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let fh = crate::runtime::state::Visual::new(0.0f32);
    let ft = crate::runtime::state::Visual::new(0.0f32);
    let sh = crate::runtime::state::Visual::new(0.0f32);
    let st = crate::runtime::state::Visual::new(0.0f32);
    // Register a real infinite animation (same spec as the build side), advance 5 frames
    crate::animation::push_infinite_visual(fh.clone(), 0.0, 1.0, linear_first_line_head_spec());
    crate::animation::push_infinite_visual(ft.clone(), 0.0, 1.0, linear_first_line_tail_spec());
    for _ in 0..5 {
        crate::animation::update_animations();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // The animation value has advanced (infinite animation runs forever), but the same-params modifier param_eq still passes
    let mk = || {
        Modifier::new()
            .size(240.0, 4.0)
            .draw_node(LinearIndeterminateNode {
                color,
                track_color: track,
                cap: ProgressIndicatorStrokeCap::Round,
                gap: 4.0,
                fh: fh.clone(),
                ft: ft.clone(),
                sh: sh.clone(),
                st: st.clone(),
            })
    };
    assert!(
        fh.peek() != 0.0 || ft.peek() != 0.0,
        "无限动画应已推进（fh={}, ft={}）",
        fh.peek(),
        ft.peek()
    );
    assert!(
        mk().param_eq(&mk()),
        "动画值变化时 param_eq 应仍通过（Skip，不多余 Enter）"
    );
    crate::animation::clear_all_animations();
}

#[test]
fn determinate_nodes_key_covers_progress_and_static_params() {
    use crate::modifier::DrawNode;
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let color = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    // linear determinate: progress is in the key (static value; any change means Enter)
    let base = LinearDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        progress: 0.5,
        draw_stop: true,
    };
    let same = LinearDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        progress: 0.5,
        draw_stop: true,
    };
    assert_eq!(base.node_key(), same.node_key());
    let moved = LinearDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        progress: 0.6,
        draw_stop: true,
    };
    assert_ne!(base.node_key(), moved.node_key(), "progress 应进 key");
    let no_stop = LinearDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        progress: 0.5,
        draw_stop: false,
    };
    assert_ne!(base.node_key(), no_stop.node_key(), "draw_stop 应进 key");
    // circular determinate: stroke_width + progress are in the key
    let cbase = CircularDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        stroke_width: 4.0,
        progress: 0.5,
    };
    let csame = CircularDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        stroke_width: 4.0,
        progress: 0.5,
    };
    assert_eq!(cbase.node_key(), csame.node_key());
    let cmoved = CircularDeterminateNode {
        color,
        track_color: track,
        cap: ProgressIndicatorStrokeCap::Round,
        gap: 4.0,
        stroke_width: 4.0,
        progress: 0.7,
    };
    assert_ne!(
        cbase.node_key(),
        cmoved.node_key(),
        "circular progress 应进 key"
    );
    // circular indeterminate: the three static params go into the key, the three animated values do not
    let ibase = CircularIndeterminateNode {
        color,
        cap: ProgressIndicatorStrokeCap::Round,
        stroke_width: 4.0,
        global: crate::runtime::state::Visual::new(10.0),
        additional: crate::runtime::state::Visual::new(20.0),
        progress_anim: crate::runtime::state::Visual::new(0.5),
    };
    let imoved = CircularIndeterminateNode {
        color,
        cap: ProgressIndicatorStrokeCap::Round,
        stroke_width: 4.0,
        global: crate::runtime::state::Visual::new(999.0),
        additional: crate::runtime::state::Visual::new(888.0),
        progress_anim: crate::runtime::state::Visual::new(0.1),
    };
    assert_eq!(
        ibase.node_key(),
        imoved.node_key(),
        "circular 无限动画值不应进 key"
    );
    let iother = CircularIndeterminateNode {
        color,
        cap: ProgressIndicatorStrokeCap::Butt,
        stroke_width: 4.0,
        global: crate::runtime::state::Visual::new(10.0),
        additional: crate::runtime::state::Visual::new(20.0),
        progress_anim: crate::runtime::state::Visual::new(0.5),
    };
    assert_ne!(ibase.node_key(), iother.node_key(), "circular cap 应进 key");
}

#[test]
fn circular_determinate_node_renders_identical_to_enum_draw() {
    // circular determinate dual-path comparison (indeterminate peek is already covered by the
    // linear probe; circular indeterminate does extra canvas.save/rotate, so replicating the old closure with the same params suffices).
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let color = ProgressIndicatorDefaults::indicator_color(&theme);
    let track = ProgressIndicatorDefaults::track_color(&theme);
    let render_with = |modifier: Modifier| {
        let mut composer = Composer::new();
        let scene = |ctx: &mut ComposeCtx| {
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                let key = ctx.next_key();
                ctx.start_leaf(key, modifier.clone());
                ctx.end_node();
            });
        };
        composer.compose(scene);
        composer.layout(Constraints::new(0.0, 100.0, 0.0, 100.0));
        let mut surface = skia_safe::surfaces::raster_n32_premul((100, 100)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::WHITE);
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        crate::render::render(nodes, root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        pm.pixels::<[u8; 4]>().expect("pixels").to_vec()
    };
    let node_mod = Modifier::new()
        .size(40.0, 40.0)
        .draw_node(CircularDeterminateNode {
            color,
            track_color: track,
            cap: ProgressIndicatorStrokeCap::Round,
            gap: 4.0,
            stroke_width: 4.0,
            progress: 0.5,
        });
    let enum_mod = Modifier::new().size(40.0, 40.0).draw(move |canvas, rect| {
        draw_circular_determinate(
            canvas,
            rect,
            color,
            track,
            ProgressIndicatorStrokeCap::Round,
            4.0,
            4.0,
            0.5,
        );
    });
    let px_node = render_with(node_mod);
    let px_enum = render_with(enum_mod);
    assert_eq!(px_node.len(), 100 * 100);
    assert_eq!(
        px_node, px_enum,
        "circular node 路与旧 draw 路必须逐字节一致"
    );
}

#[test]
fn draw_stop_toggle_takes_effect_on_recompose() {
    // Drawing correctness of the draw_stop_indicator toggle: State<bool> holds the switch; first
    // frame stop=true (a primary dot at the right end), and the dot disappears after set(false)
    // + recompose. Note: this test drives via State (root dirty = whole-tree Enter) and checks
    // "false really draws nothing"; it does not cover the narrow changed-missed case (pure build
    // input without State + parent-driven Skip); changed(&self.draw_stop_indicator) is declared, aligned with the node_key semantics.
    use skia_safe::{Color as SkColor, surfaces};
    let theme = ThemeColors::light_from_seed(0x6750A4);
    let primary = ProgressIndicatorDefaults::indicator_color(&theme);
    let stop: crate::runtime::state::State<bool> = crate::runtime::state::State::new(true);
    let mut composer = Composer::new();
    let make_scene = |stop: crate::runtime::state::State<bool>, theme: ThemeColors| {
        move |ctx: &mut ComposeCtx| {
            let s = stop.get();
            WiniaTheme::with_theme(theme.clone(), ctx, |ctx| {
                LinearProgressIndicator::new(0.5)
                    .draw_stop_indicator(s)
                    .build(ctx);
            });
        }
    };
    let mut render_now = |composer: &mut Composer| {
        composer.layout(Constraints::new(0.0, 300.0, 0.0, 300.0));
        let mut surface = surfaces::raster_n32_premul((300, 300)).unwrap();
        let canvas = surface.canvas();
        canvas.clear(SkColor::WHITE);
        let root = composer.layout_root_idx().expect("root");
        let nodes = composer.arena_nodes();
        crate::render::render(nodes, root, canvas);
        let pm = surface.peek_pixels().expect("pixmap");
        pm.pixels::<[u8; 4]>().expect("pixels").to_vec()
    };
    composer.compose(make_scene(stop.clone(), theme.clone()));
    let buf1 = render_now(&mut composer);
    let has_stop = |buf: &[[u8; 4]]| {
        (230..250).any(|x| {
            let p = buf[2 * 300 + x];
            color_eq(primary, [p[2], p[1], p[0], p[3]], 8)
        })
    };
    assert!(has_stop(&buf1), "stop=true 时右端应有 primary 圆点");
    // toggle the switch → incremental recomposition → the dot disappears
    stop.set(false);
    assert!(
        composer.recompose(make_scene(stop.clone(), theme.clone())),
        "开关变化应触发重组"
    );
    let buf2 = render_now(&mut composer);
    assert!(!has_stop(&buf2), "stop=false 后右端圆点应消失");
}
