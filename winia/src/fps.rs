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

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use skia_safe::{Canvas, Font, FontMgr, FontStyle, Paint, RRect, Rect, TextBlob};

struct State {
    running: bool,
    last_sample: Instant,
    frames_since_sample: u32,
    label: String,
    /// The blob and the `(label, pixel size)` it was built for: rebuilt at most once a second, and
    /// again only when the window's scale changes the size.
    blob: Option<TextBlob>,
    blob_key: (String, u32),
    /// Ascent and advance width of the cached blob's font, in device pixels.
    ascent: f32,
    text_width: f32,
    /// Frame times of the current second, in milliseconds, for the percentile line.
    frame_times: Vec<f32>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        running: false,
        last_sample: Instant::now(),
        frames_since_sample: 0,
        label: String::from("0 FPS"),
        blob: None,
        blob_key: (String::new(), 0),
        ascent: 0.0,
        text_width: 0.0,
        frame_times: Vec::new(),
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
    if elapsed >= Duration::from_secs(1) {
        let fps = state.frames_since_sample as f32 / elapsed.as_secs_f32();
        state.label = format!("{:.0} FPS", fps);
        if std::env::var_os("WINIA_FPS_LOG").is_some() {
            let mut times = std::mem::take(&mut state.frame_times);
            times.sort_by(|a, b| a.total_cmp(b));
            eprintln!(
                "[fps] second={:.0} frames={} p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
                fps,
                state.frames_since_sample,
                percentile(&times, 50.0),
                percentile(&times, 95.0),
                percentile(&times, 99.0),
                times.last().copied().unwrap_or(0.0),
            );
        }
        state.frames_since_sample = 0;
        state.last_sample = now;
    }
    state.label.clone()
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
    if state.blob.is_none() || state.blob_key.0 != label || state.blob_key.1 != pixels as u32 {
        let font = font_for(pixels);
        let (width, _bounds) = font.measure_str(&label, None);
        match TextBlob::from_str(&label, &font) {
            Some(blob) => {
                state.ascent = -font.metrics().1.ascent;
                state.text_width = width;
                state.blob = Some(blob);
                state.blob_key = (label, pixels as u32);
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
