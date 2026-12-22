//! A global FPS counter in the top-left of every window (cargo feature `fps`).
//!
//! Global on purpose: all windows share one counter, because the number answers "how many frames did
//! the application put on screen per second", not "how fast is this window". It is drawn straight
//! onto the Skia canvas with a `Font`/`TextBlob` — no composition, no layout, no component — so it
//! can never perturb what it measures.
//!
//! It never asks for a frame: the label is sampled while a repaint that was already happening draws
//! it, so an idle window keeps showing its last number instead of spinning the loop to keep a meter
//! alive.
//!
//! Diagnostics: `WINIA_FPS_LOG=1` prints `[fps] second=<n> frames=<m>` once a second, and
//! `WINIA_FPS_TRACE=1` adds the per-frame phase breakdown (`[frame]` in the window and `[draw]` in
//! the renderer, separating swapchain acquire, Skia paint, Graphite submit and present).
//! `WINIA_FRAME_STATS=1` prints one `[stats]` line per second summarizing save_layer counts/area,
//! raster surfaces, para.layout calls, modifier scans, Surface::configure calls, ControlFlow
//! updates, animation ticks, ItemHeightCache clones, key_index rebuilds, and draw-stage p50/p95.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use skia_safe::{Canvas, Font, FontMgr, FontStyle, Paint, RRect, Rect, TextBlob};

static FRAME_STATS_ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("WINIA_FRAME_STATS").is_some());

static SAVE_LAYER_COUNT: AtomicU64 = AtomicU64::new(0);
static SAVE_LAYER_UNBOUNDED_COUNT: AtomicU64 = AtomicU64::new(0);
/// Accumulated bounded save_layer area in square logical/device pixels (rounded to u64).
static SAVE_LAYER_AREA: AtomicU64 = AtomicU64::new(0);
static RASTER_SURFACE_COUNT: AtomicU64 = AtomicU64::new(0);
static PARA_LAYOUT_COUNT: AtomicU64 = AtomicU64::new(0);
static MODIFIER_SCAN_COUNT: AtomicU64 = AtomicU64::new(0);
static SURFACE_CONFIGURE_COUNT: AtomicU64 = AtomicU64::new(0);
static CONTROL_FLOW_UPDATE_COUNT: AtomicU64 = AtomicU64::new(0);
static CONTROL_FLOW_WAIT_UNTIL_COUNT: AtomicU64 = AtomicU64::new(0);
static ANIMATION_TICK_COUNT: AtomicU64 = AtomicU64::new(0);
static HEIGHT_CACHE_CLONE_COUNT: AtomicU64 = AtomicU64::new(0);
static KEY_INDEX_REBUILD_COUNT: AtomicU64 = AtomicU64::new(0);

/// Override for `WINIA_FRAME_STATS` inside unit tests.
#[cfg(test)]
static STATS_TEST_OVERRIDE: AtomicBool = AtomicBool::new(false);

fn stats_enabled() -> bool {
    #[cfg(test)]
    if STATS_TEST_OVERRIDE.load(Ordering::Relaxed) {
        return true;
    }
    *FRAME_STATS_ENABLED
}

#[derive(Default)]
struct DrawHistograms {
    acquire_ms: Vec<f32>,
    paint_ms: Vec<f32>,
    submit_ms: Vec<f32>,
    present_ms: Vec<f32>,
}

impl DrawHistograms {
    fn push_capped(buf: &mut Vec<f32>, value: f32) {
        if value.is_finite() && value >= 0.0 && buf.len() < 4096 {
            buf.push(value);
        }
    }

    fn record(&mut self, acquire_ms: f32, paint_ms: f32, submit_ms: f32, present_ms: f32) {
        Self::push_capped(&mut self.acquire_ms, acquire_ms);
        Self::push_capped(&mut self.paint_ms, paint_ms);
        Self::push_capped(&mut self.submit_ms, submit_ms);
        Self::push_capped(&mut self.present_ms, present_ms);
    }

    fn take_p50_p95(buf: &mut Vec<f32>) -> (f32, f32) {
        let mut values = std::mem::take(buf);
        values.sort_by(|a, b| a.total_cmp(b));
        (percentile(&values, 50.0), percentile(&values, 95.0))
    }
}

/// Snapshot of per-interval counters drained by `WINIA_FRAME_STATS=1`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameStatsSnapshot {
    pub(crate) save_layers: u64,
    pub(crate) save_layers_unbounded: u64,
    pub(crate) save_layer_area: u64,
    pub(crate) raster_surfaces: u64,
    pub(crate) para_layouts: u64,
    pub(crate) modifier_scans: u64,
    pub(crate) surface_configures: u64,
    pub(crate) control_flow_updates: u64,
    pub(crate) control_flow_wait_until: u64,
    pub(crate) animation_ticks: u64,
    pub(crate) height_cache_clones: u64,
    pub(crate) key_index_rebuilds: u64,
}

pub(crate) fn note_save_layer(bounds: Option<Rect>) {
    if !stats_enabled() {
        return;
    }
    SAVE_LAYER_COUNT.fetch_add(1, Ordering::Relaxed);
    match bounds {
        Some(rect) => {
            let area = (rect.width().max(0.0) * rect.height().max(0.0)).round() as u64;
            SAVE_LAYER_AREA.fetch_add(area, Ordering::Relaxed);
        }
        None => {
            SAVE_LAYER_UNBOUNDED_COUNT.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub(crate) fn note_raster_surface() {
    if stats_enabled() {
        RASTER_SURFACE_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_para_layout() {
    if stats_enabled() {
        PARA_LAYOUT_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_modifier_scan() {
    if stats_enabled() {
        MODIFIER_SCAN_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_surface_configure() {
    if stats_enabled() {
        SURFACE_CONFIGURE_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_control_flow(is_wait_until: bool) {
    if !stats_enabled() {
        return;
    }
    CONTROL_FLOW_UPDATE_COUNT.fetch_add(1, Ordering::Relaxed);
    if is_wait_until {
        CONTROL_FLOW_WAIT_UNTIL_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_animation_tick() {
    if stats_enabled() {
        ANIMATION_TICK_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_height_cache_clone() {
    if stats_enabled() {
        HEIGHT_CACHE_CLONE_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn note_key_index_rebuild() {
    if stats_enabled() {
        KEY_INDEX_REBUILD_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn take_frame_stats() -> FrameStatsSnapshot {
    FrameStatsSnapshot {
        save_layers: SAVE_LAYER_COUNT.swap(0, Ordering::Relaxed),
        save_layers_unbounded: SAVE_LAYER_UNBOUNDED_COUNT.swap(0, Ordering::Relaxed),
        save_layer_area: SAVE_LAYER_AREA.swap(0, Ordering::Relaxed),
        raster_surfaces: RASTER_SURFACE_COUNT.swap(0, Ordering::Relaxed),
        para_layouts: PARA_LAYOUT_COUNT.swap(0, Ordering::Relaxed),
        modifier_scans: MODIFIER_SCAN_COUNT.swap(0, Ordering::Relaxed),
        surface_configures: SURFACE_CONFIGURE_COUNT.swap(0, Ordering::Relaxed),
        control_flow_updates: CONTROL_FLOW_UPDATE_COUNT.swap(0, Ordering::Relaxed),
        control_flow_wait_until: CONTROL_FLOW_WAIT_UNTIL_COUNT.swap(0, Ordering::Relaxed),
        animation_ticks: ANIMATION_TICK_COUNT.swap(0, Ordering::Relaxed),
        height_cache_clones: HEIGHT_CACHE_CLONE_COUNT.swap(0, Ordering::Relaxed),
        key_index_rebuilds: KEY_INDEX_REBUILD_COUNT.swap(0, Ordering::Relaxed),
    }
}

pub(crate) fn note_draw_phases(acquire_ms: f32, paint_ms: f32, submit_ms: f32, present_ms: f32) {
    if !stats_enabled() {
        return;
    }
    let mut state = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.draw_hist.record(acquire_ms, paint_ms, submit_ms, present_ms);
}

struct State {
    running: bool,
    last_sample: Instant,
    frames_since_sample: u32,
    label: String,
    /// The blob and the `(label, pixel size)` it was built for: rebuilt at most once a second, and
    /// again only when the window's scale changes the size.
    blob: Option<TextBlob>,
    blob_key: (String, u32),
    /// Cached font keyed by device pixel size so label updates never re-query `FontMgr`.
    font: Option<(u32, Font)>,
    /// Ascent and advance width of the cached blob's font, in device pixels.
    ascent: f32,
    text_width: f32,
    /// Frame times of the current second, in milliseconds, for the percentile line.
    frame_times: Vec<f32>,
    /// Per-stage draw durations collected when `WINIA_FRAME_STATS=1`.
    draw_hist: DrawHistograms,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        running: false,
        last_sample: Instant::now(),
        frames_since_sample: 0,
        label: String::from("0 FPS"),
        blob: None,
        blob_key: (String::new(), 0),
        font: None,
        ascent: 0.0,
        text_width: 0.0,
        frame_times: Vec::new(),
        draw_hist: DrawHistograms::default(),
    })
});

/// Record one frame's wall-clock duration for the per-second percentile line.
pub(crate) fn note_frame_time(milliseconds: f32) {
    if !milliseconds.is_finite() || milliseconds <= 0.0 {
        return;
    }
    let mut state = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.frame_times.len() < 4096 {
        state.frame_times.push(milliseconds);
    }
}

/// `p` in 0..=100 over an ascending slice.
fn percentile(values: &[f32], p: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let last = values.len() - 1;
    let index = ((p / 100.0) * last as f32).round() as usize;
    values[index.min(last)]
}

/// Record one rendered frame and return the label this frame should paint.
fn sample() -> String {
    let mut state = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.frames_since_sample += 1;
    let now = Instant::now();
    if !state.running {
        state.running = true;
        state.last_sample = now;
        state.frames_since_sample = 0;
        state.label = String::from("0 FPS");
        return state.label.clone();
    }
    let elapsed = now.duration_since(state.last_sample);
    let mut log_lines: Vec<String> = Vec::new();
    if elapsed >= Duration::from_secs(1) {
        let fps = state.frames_since_sample as f32 / elapsed.as_secs_f32();
        state.label = format!("{:.0} FPS", fps);
        if std::env::var_os("WINIA_FPS_LOG").is_some() {
            let mut times = std::mem::take(&mut state.frame_times);
            times.sort_by(|a, b| a.total_cmp(b));
            log_lines.push(format!(
                "[fps] second={:.0} frames={} p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
                fps,
                state.frames_since_sample,
                percentile(&times, 50.0),
                percentile(&times, 95.0),
                percentile(&times, 99.0),
                times.last().copied().unwrap_or(0.0),
            ));
        }
        if stats_enabled() {
            let snap = take_frame_stats();
            let (acq50, acq95) = DrawHistograms::take_p50_p95(&mut state.draw_hist.acquire_ms);
            let (pnt50, pnt95) = DrawHistograms::take_p50_p95(&mut state.draw_hist.paint_ms);
            let (sub50, sub95) = DrawHistograms::take_p50_p95(&mut state.draw_hist.submit_ms);
            let (pre50, pre95) = DrawHistograms::take_p50_p95(&mut state.draw_hist.present_ms);
            log_lines.push(format!(
                "[stats] frames={} save_layer={} unbounded={} area={} raster={} para_layout={} mod_scan={} cfg={} cf={} wait_until={} anim_tick={} cache_clone={} key_rebuild={} acq={:.2}/{:.2}ms paint={:.2}/{:.2}ms sub={:.2}/{:.2}ms pres={:.2}/{:.2}ms",
                state.frames_since_sample,
                snap.save_layers,
                snap.save_layers_unbounded,
                snap.save_layer_area,
                snap.raster_surfaces,
                snap.para_layouts,
                snap.modifier_scans,
                snap.surface_configures,
                snap.control_flow_updates,
                snap.control_flow_wait_until,
                snap.animation_ticks,
                snap.height_cache_clones,
                snap.key_index_rebuilds,
                acq50, acq95, pnt50, pnt95, sub50, sub95, pre50, pre95,
            ));
        }
        state.frames_since_sample = 0;
        state.last_sample = now;
    }
    let label = state.label.clone();
    drop(state);
    // Emit redirected stderr logs outside the lock (and note: redirected stderr writes under PowerShell
    // can still stall occasionally; keep the mutex unheld across I/O).
    for line in log_lines {
        eprintln!("{line}");
    }
    label
}

fn font_for(pixels: f32) -> Font {
    match FontMgr::default().legacy_make_typeface(None, FontStyle::normal()) {
        Some(typeface) => Font::from_typeface(typeface, pixels),
        None => {
            let mut font = Font::default();
            font.set_size(pixels);
            font
        }
    }
}

/// Paint the counter in DEVICE pixels, above everything the window drew.
pub(crate) fn draw(canvas: &Canvas, scale: f32) {
    let label = sample();
    let pixels = (12.0 * scale).round().max(8.0);
    let mut state = STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let pixel_key = pixels as u32;
    if state.blob.is_none() || state.blob_key.0 != label || state.blob_key.1 != pixel_key {
        if state.font.as_ref().is_none_or(|(k, _)| *k != pixel_key) {
            state.font = Some((pixel_key, font_for(pixels)));
        }
        let Some((_, font)) = state.font.as_ref() else {
            return;
        };
        let (width, _bounds) = font.measure_str(&label, None);
        let ascent = -font.metrics().1.ascent;
        match TextBlob::from_str(&label, font) {
            Some(blob) => {
                state.ascent = ascent;
                state.text_width = width;
                state.blob = Some(blob);
                state.blob_key = (label, pixel_key);
            }
            None => return,
        }
    }
    let (Some(blob), text_width, ascent) = (state.blob.as_ref(), state.text_width, state.ascent)
    else {
        return;
    };
    let pad = 6.0 * scale;
    let width = text_width + pad * 2.0;
    let height = ascent + (pixels - ascent).max(0.0) + pad * 2.0;
    let top = 8.0 * scale;
    let left = 8.0 * scale;
    let mut background = Paint::default();
    background.set_anti_alias(true);
    background.set_color(skia_safe::Color::from_argb(150, 0, 0, 0));
    canvas.draw_rrect(
        RRect::new_rect_xy(
            Rect::from_xywh(left, top, width, height),
            4.0 * scale,
            4.0 * scale,
        ),
        &background,
    );
    let mut text = Paint::default();
    text.set_anti_alias(true);
    text.set_color(skia_safe::Color::WHITE);
    canvas.draw_text_blob(blob, (left + pad, top + pad + ascent), &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_stats_counters_accumulate_and_drain_cleanly() {
        let _guard = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = take_frame_stats();
        STATS_TEST_OVERRIDE.store(true, Ordering::Relaxed);
        note_save_layer(Some(Rect::from_xywh(0.0, 0.0, 10.0, 20.0)));
        note_save_layer(None);
        note_raster_surface();
        note_para_layout();
        note_modifier_scan();
        note_surface_configure();
        note_control_flow(true);
        note_control_flow(false);
        note_animation_tick();
        note_height_cache_clone();
        note_key_index_rebuild();
        STATS_TEST_OVERRIDE.store(false, Ordering::Relaxed);
        let snap = take_frame_stats();
        assert_eq!(snap.save_layers, 2);
        assert_eq!(snap.save_layers_unbounded, 1);
        assert_eq!(snap.save_layer_area, 200);
        assert_eq!(snap.raster_surfaces, 1);
        assert_eq!(snap.para_layouts, 1);
        assert_eq!(snap.modifier_scans, 1);
        assert_eq!(snap.surface_configures, 1);
        assert_eq!(snap.control_flow_updates, 2);
        assert_eq!(snap.control_flow_wait_until, 1);
        assert_eq!(snap.animation_ticks, 1);
        assert_eq!(snap.height_cache_clones, 1);
        assert_eq!(snap.key_index_rebuilds, 1);
        assert_eq!(take_frame_stats(), FrameStatsSnapshot::default());
    }

    #[test]
    fn draw_histogram_percentiles_match_sorted_samples() {
        let mut hist = DrawHistograms::default();
        for v in [3.0, 1.0, 4.0, 2.0] {
            DrawHistograms::push_capped(&mut hist.paint_ms, v);
        }
        let (p50, p95) = DrawHistograms::take_p50_p95(&mut hist.paint_ms);
        assert!((p50 - 3.0).abs() < 0.001);
        assert!((p95 - 4.0).abs() < 0.001);
        assert!(hist.paint_ms.is_empty());
    }
}
