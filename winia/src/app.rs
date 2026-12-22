//! The app shell: run_app, window management and the event loop (multi-window).

pub mod gesture;
mod native_popup;
pub mod overlay_host;

use gesture::{
    GestureState, PtrDownState, drag_scroll_up, fire_gesture_action, fire_in_gesture_arena,
    gesture_down, gesture_move, gesture_up, inner_component_drag, path_drag_idx, path_scroll_idx,
    press_gesture_target, process_pending_taps_on_down,
};
use overlay_host::{
    OverlayHost, begin_overlay_close, claim_keyboard_for_overlay, exec_overlay_click,
    focus_scope_is_open, hit_overlay, keyboard_scope, layout_overlays, overlay_down,
    overlay_drag_up, overlay_exit_hover_at, overlay_update_hover, render_overlays, sync_overlays,
};
pub mod scroll;
pub mod window;
pub mod window_backdrop;
pub mod window_shell;
pub mod window_state;

use self::window_backdrop::WindowBackdrop;

use scroll::{
    DragScroll, dispatch_nested_scroll_delta, dispatch_nested_scroll_fling, find_scroll_target,
    scroll_delta_with_shift,
};

use crate::debug;
use crate::layout::constraints::Constraints;
use crate::layout::node::{LayoutNode, focus_next, focus_prev, hit_test_with_flights};
use crate::render;
use crate::runtime::composer::{ComposeCtx, Composer};

/// Drag/nested-scroll debug trace switch (debug_assertions builds plus the WINIA_DRAG_TRACE env var).
/// Consolidates seven repeated checks (review E1); a release build pays nothing.
#[cfg(debug_assertions)]
pub(crate) fn drag_trace_enabled() -> bool {
    std::env::var("WINIA_DRAG_TRACE").is_ok()
}
#[cfg(not(debug_assertions))]
pub(crate) fn drag_trace_enabled() -> bool {
    false
}

/// Window chrome choices the declaring app can make through the `Window` builder.
#[derive(Clone, Copy, Debug)]
pub struct WindowOptions {
    pub resizable: bool,
    pub decorations: bool,
    pub always_on_top: bool,
    pub transparent: bool,
    /// System backdrop material request; see [`window_backdrop`] for the platform rules.
    pub backdrop: WindowBackdrop,
    pub skip_taskbar: bool,
    pub tool_window: bool,
    pub no_activate: bool,
    pub app_bar: Option<window_shell::AppBarOptions>,
    pub minimum_size: Option<(f32, f32)>,
    pub maximum_size: Option<(f32, f32)>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            resizable: true,
            decorations: true,
            always_on_top: false,
            transparent: false,
            backdrop: WindowBackdrop::None,
            skip_taskbar: false,
            tool_window: false,
            no_activate: false,
            app_bar: None,
            minimum_size: None,
            maximum_size: None,
        }
    }
}

impl WindowOptions {
    pub(crate) fn normalize(&mut self, capabilities: crate::app::window_state::WindowCapabilities) {
        self.always_on_top &= capabilities.always_on_top;
        self.transparent &= capabilities.transparent;
        self.decorations &= capabilities.decorations;
        self.skip_taskbar &= capabilities.skip_taskbar;
        self.tool_window &= capabilities.tool_window;
        self.no_activate &= capabilities.no_activate;
        if self.app_bar.is_some() {
            if capabilities.app_bar {
                self.always_on_top = true;
                self.skip_taskbar = true;
                self.tool_window = true;
                self.resizable = false;
                self.minimum_size = None;
                self.maximum_size = None;
            } else {
                self.skip_taskbar = false;
                self.tool_window = false;
                self.no_activate = false;
            }
        }
        if !capabilities.size_constraints {
            self.minimum_size = None;
            self.maximum_size = None;
        }
    }
}

#[cfg(test)]
mod window_options_tests {
    use super::WindowOptions;
    use crate::app::window_state::WindowCapabilities;

    fn capabilities(transparent: bool) -> WindowCapabilities {
        WindowCapabilities {
            position: false,
            placement: false,
            multi_window: false,
            native_close: false,
            activate: false,
            always_on_top: false,
            transparent,
            backdrop: true,
            skip_taskbar: false,
            tool_window: false,
            no_activate: false,
            app_bar: false,
            decorations: true,
            size_constraints: true,
            native_popup: true,
        }
    }

    #[test]
    fn transparent_options_keep_requested_decorations() {
        let mut options = WindowOptions {
            transparent: true,
            decorations: true,
            ..WindowOptions::default()
        };
        options.normalize(capabilities(true));
        assert!(options.transparent);
        assert!(options.decorations);
    }

    #[test]
    fn normalization_keeps_the_backdrop_request() {
        use crate::app::window_backdrop::WindowBackdrop;

        let mut options = WindowOptions {
            backdrop: WindowBackdrop::Mica,
            ..WindowOptions::default()
        };
        options.normalize(capabilities(true));
        assert_eq!(options.backdrop, WindowBackdrop::Mica);

        // The request is application intent, so a platform that cannot honour it still sees it.
        let mut caps = capabilities(true);
        caps.backdrop = false;
        options.normalize(caps);
        assert_eq!(options.backdrop, WindowBackdrop::Mica);
    }

    #[test]
    fn app_bar_forces_shell_styles_when_supported() {
        let mut caps = capabilities(true);
        caps.skip_taskbar = true;
        caps.tool_window = true;
        caps.no_activate = true;
        caps.app_bar = true;
        let mut options = WindowOptions {
            app_bar: Some(crate::app::window_shell::AppBarOptions::bottom(48.0)),
            no_activate: true,
            minimum_size: Some((100.0, 100.0)),
            maximum_size: Some((500.0, 500.0)),
            ..WindowOptions::default()
        };
        options.normalize(caps);
        assert!(options.always_on_top);
        assert!(options.skip_taskbar);
        assert!(options.tool_window);
        assert!(options.no_activate);
        assert!(!options.resizable);
        assert_eq!(options.minimum_size, None);
        assert_eq!(options.maximum_size, None);
        assert!(options.app_bar.is_some());
    }

    #[test]
    fn unsupported_app_bar_keeps_the_request_but_drops_shell_styles() {
        let mut options = WindowOptions {
            app_bar: Some(crate::app::window_shell::AppBarOptions::bottom(48.0)),
            skip_taskbar: true,
            tool_window: true,
            no_activate: true,
            ..WindowOptions::default()
        };
        options.normalize(capabilities(true));
        assert!(options.app_bar.is_some());
        assert!(!options.skip_taskbar);
        assert!(!options.tool_window);
        assert!(!options.no_activate);
    }

    #[test]
    fn unsupported_transparency_restores_the_requested_decorations() {
        let mut options = WindowOptions {
            transparent: true,
            decorations: true,
            ..WindowOptions::default()
        };
        options.normalize(capabilities(false));
        assert!(!options.transparent);
        assert!(options.decorations);
    }
}

pub(crate) struct PendingWindow {
    pub width: f32,
    pub height: f32,
    pub title: String,
    pub options: WindowOptions,
    pub position: crate::app::window_state::WindowPosition,
    pub placement: crate::app::window_state::WindowPlacement,
    pub visible: bool,
    pub content: Option<Box<dyn Fn(&mut ComposeCtx) + Send>>,
    pub on_close: Option<Box<dyn FnMut() + Send>>,
    pub created_id: Option<u64>,
    /// In-memory key for saveable state: the declaring call site's salted key, which is stable while
    /// the tree keeps its shape. `created_id` is minted fresh for every window, so it is never used.
    pub saveable_key: Option<u64>,
    /// Disk key, present only when the caller asked for persistence with `.key(..)`. The salted key is
    /// positional, so writing saved state under it would attach it to whatever window later lands in
    /// that slot.
    pub persist_key: Option<u64>,
    /// The composer (`window_id`) that declared the window; `None` for the platform-level API. The
    /// root composer is `Some(0)`.
    pub owner: Option<u64>,
    pub theme: Option<crate::theme::WindowTheme>,
}
use crate::render::WgpuWindow;
use crate::render::capture::{request_capture, take_capture};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{ImeRequest, WindowId};

/// Tell the window whether it takes IME text input.
///
/// `Window::set_ime_allowed(bool)` is deprecated; the replacement is an `ImeRequest`, which carries
/// the cursor area and the hint/purpose alongside the flag. winia has no model for either — no
/// component asks for a numeric keyboard and nothing reports the caret's screen box to the OS (the
/// gap `docs/text-field.md` records) — so this reproduces what winit's own deprecated shim did
/// (`winit-core/src/window.rs:1338-1356`) and keeps the two parts separable: the enable path is the
/// one that has to change when the hint plumbing lands, and the disable path is `ImeRequest::Disable`
/// exactly.
///
/// The request returns a `Result`; winit's platforms treat a refused IME update as non-fatal, and
/// there is nothing here to fall back to, so it is dropped like the shim drops it.
pub(crate) fn set_ime_enabled(sw: &WgpuWindow, enabled: bool) {
    let request = if enabled {
        ime_enable_request()
    } else {
        ImeRequest::Disable
    };
    let _ = sw.request_ime_update(request);
}

/// The enable half, with winit's placeholder values spelled out.
///
/// The cursor area is `0x0 at 0,0` — winit's own comment where this came from reads "there's nothing
/// sensible to use here by default". A real one needs the focused node's caret rectangle in window
/// coordinates, which is what the composed tree knows and the OS does not.
fn ime_enable_request() -> ImeRequest {
    use winit::window::{ImeCapabilities, ImeEnableRequest, ImeHint, ImePurpose, ImeRequestData};
    let capabilities = ImeCapabilities::new()
        .with_hint_and_purpose()
        .with_cursor_area();
    let data = ImeRequestData::default()
        .with_hint_and_purpose(ImeHint::NONE, ImePurpose::Normal)
        .with_cursor_area(
            winit::dpi::LogicalPosition::new(0.0, 0.0).into(),
            winit::dpi::LogicalSize::new(0.0, 0.0).into(),
        );
    ImeRequest::Enable(
        ImeEnableRequest::new(capabilities, data)
            .expect("the capabilities and the data above cover the same two fields"),
    )
}

/// Arrow-key focus navigation direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FocusDir {
    Left,
    Right,
    Up,
    Down,
}

/// Queries the refresh rate of the monitor the window is on and returns the frame interval (mHz:
/// Default frame interval used when the monitor refresh rate is unavailable (60 Hz: 16.667 ms).
pub(crate) const DEFAULT_FRAME_INTERVAL: std::time::Duration =
    std::time::Duration::from_nanos(16_666_667);

/// Convert a monitor refresh rate in millihertz (300000 = 300 Hz) to a frame interval.
pub(crate) fn interval_from_millihertz(mhz: u32) -> Option<std::time::Duration> {
    if mhz == 0 {
        return None;
    }
    Some(std::time::Duration::from_nanos(1_000_000_000_000 / mhz as u64))
}

/// Queries the refresh rate of the monitor the window is on and returns the frame interval (mHz:
/// 300000 = 300 Hz). None when the query fails; the caller keeps the old value (creation falls back
/// to [`DEFAULT_FRAME_INTERVAL`]).
pub(crate) fn query_window_refresh_mhz(window: &dyn winit::window::Window) -> Option<u32> {
    window
        .current_monitor()
        .and_then(|m| m.current_video_mode())
        .and_then(|v| v.refresh_rate_millihertz())
        .map(|m| m.get())
}

fn current_frame_interval(sw: &WgpuWindow) -> Option<std::time::Duration> {
    query_window_refresh_mhz(sw.window()).and_then(interval_from_millihertz)
}

/// Accumulate the earliest wakeup deadline across independent scheduling sources.
pub(crate) fn min_deadline(
    current: Option<std::time::Instant>,
    candidate: std::time::Instant,
) -> Option<std::time::Instant> {
    Some(match current {
        Some(existing) => existing.min(candidate),
        None => candidate,
    })
}

/// Decide whether a `RedrawRequested` pass may render now under the phase-locked frame clock.
///
/// Even when `force_redraw` marks an owed frame (after a throttled pass, stopped animation, or
/// panic retry), early OS redraws must wait for `next_frame_deadline` so wheel/resize/pointer
/// events cannot bypass the display refresh cap.
pub(crate) fn frame_throttle_due(
    next_frame_deadline: Option<std::time::Instant>,
    last_render_time: std::time::Instant,
    frame_interval: std::time::Duration,
    now: std::time::Instant,
) -> Result<(), std::time::Instant> {
    match next_frame_deadline {
        Some(due) if now < due => Err(due),
        Some(_) => Ok(()),
        None => {
            let fallback = last_render_time + frame_interval;
            if now < fallback && frame_interval > std::time::Duration::ZERO {
                Err(fallback)
            } else {
                Ok(())
            }
        }
    }
}

/// Advance the phase-locked target deadline after admitting a render at `now`.
pub(crate) fn advance_frame_deadline(
    previous: Option<std::time::Instant>,
    now: std::time::Instant,
    interval: std::time::Duration,
) -> std::time::Instant {
    match previous {
        Some(prev) if now >= prev && now.duration_since(prev) < interval => prev + interval,
        _ => now + interval,
    }
}

/// Recompute the next wakeup deadline when a window's refresh interval changes mid-flight.
pub(crate) fn rephase_deadline_for_interval(
    next_frame_deadline: Option<std::time::Instant>,
    last_render_time: std::time::Instant,
    now: std::time::Instant,
    new_interval: std::time::Duration,
) -> Option<std::time::Instant> {
    next_frame_deadline.map(|_| (last_render_time + new_interval).max(now))
}

// ── WindowThemeState ──

/// What this window draws with, and what it has already drawn with.
///
/// The pair has to move together: `applied` is the comparison that decides whether a theme change
/// needs the tree to run again (a component resolved its colours and type when it composed, so a
/// new palette is invisible until it recomposes). One field on `PerWindow` now, two values that
/// only mean anything next to each other.
pub(crate) struct WindowThemeState {
    /// The palette this window clears with, and the typography/direction its tree resolved. Shared
    /// with the `Window` node that manages the window (which re-samples all of it every frame) —
    /// see `theme::WindowTheme`.
    pub(crate) cell: crate::theme::WindowTheme,
    /// The values `cell` last resolved to, i.e. what the tree has already drawn with.
    pub(crate) applied: crate::theme::AppliedTheme,
}

impl WindowThemeState {
    /// A window with the given intent: its palette is whatever the caller passed (nothing to follow),
    /// and its type scale is the default.
    pub(crate) fn from_theme(theme: crate::theme::ThemeColors) -> Self {
        let cell = crate::theme::WindowTheme::new(crate::theme::ThemeSpec::Fixed(theme));
        let applied = cell.applied();
        Self { cell, applied }
    }
}

// ── FrameClock ──

/// The frame clock: the throttle, the counters, and the give-up state.
///
/// Split out of `PerWindow` because these eight fields are only ever read and written by the frame
/// loop's own bookkeeping — nothing outside `app.rs` touches them, and together they are what makes
/// "should this frame be drawn" have an answer.
pub(crate) struct FrameClock {
    /// Rendered-frame counter (vsync study: under Fifo this should sit near 60 fps).
    pub(crate) frame_counter: u64,
    /// When request_redraw last ran (the request throttle keeps its own clock so it does not share
    /// last_render_time with the render throttle, which would halve the theoretical 2I interval:
    /// WM_PAINT is handled later than the request (ε > 0), so a timer waking at I sees
    /// now - last_render = I - ε < I and is always rejected).
    pub(crate) last_request_time: std::time::Instant,
    /// Frame interval, aligned to the screen refresh rate (read from the monitor at window creation;
    /// dynamically re-queried after `Moved`/`ScaleFactorChanged` with a 300 ms trailing debounce).
    pub(crate) frame_interval: std::time::Duration,
    /// Owed render: marks that a frame must still be drawn when `next_frame_deadline` arrives
    /// (after a throttled pass, stopped animation, resize, or caught panic). Does not bypass the
    /// throttle gate.
    pub(crate) force_redraw: bool,
    /// Crash boundary (P3-3): consecutive render panics, so a panic storm stops redrawing.
    pub(crate) consecutive_panics: u32,
    /// Rendering is disabled (after consecutive panics: keep the last frame, stop spinning).
    pub(crate) render_disabled: bool,
    /// Last render time (frame-rate cap: on Windows acquire does not block on vsync, so the app
    /// throttles to 60 fps).
    pub(crate) last_render_time: std::time::Instant,
    /// Phase-locked target instant for the next frame tick, preventing timer wakeup overshoot
    /// from accumulating drift and lowering sustained animation fps below the panel refresh rate.
    pub(crate) next_frame_deadline: Option<std::time::Instant>,
    /// Last refresh-rate query (Moved/ScaleFactorChanged fire often, so this debounces for 300 ms).
    pub(crate) last_refresh_check: std::time::Instant,
    /// Deadline for a trailing refresh-rate check when a burst arrived inside the 300 ms debounce.
    pub(crate) pending_refresh_check_at: Option<std::time::Instant>,
    /// Latest physical surface size reported by `SurfaceResized`, applied once before rendering.
    pub(crate) pending_resize: Option<(u32, u32)>,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self {
            frame_counter: 0,
            last_request_time: std::time::Instant::now(),
            frame_interval: DEFAULT_FRAME_INTERVAL,
            force_redraw: false,
            consecutive_panics: 0,
            render_disabled: false,
            last_render_time: std::time::Instant::now(),
            next_frame_deadline: None,
            last_refresh_check: std::time::Instant::now(),
            pending_refresh_check_at: None,
            pending_resize: None,
        }
    }
}

// ── Public API ──

// ── Public API ──

static GLOBAL_PENDING: std::sync::Mutex<Vec<PendingWindow>> = std::sync::Mutex::new(Vec::new());
static APP_PROXY: Mutex<Option<winit::event_loop::EventLoopProxy>> = Mutex::new(None);
/// Windows whose frame has been requested from code that cannot reach them (a `Window` node lives in its
/// declaring tree, the window in another composer). `created_id`s, not `WindowId`s: the declarer knows the
/// former, the app loop the latter.
static PENDING_REDRAW: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Ask for `created_id`'s window to be redrawn — see [`PENDING_REDRAW`]. Wakes the loop, so it is safe
/// from a background thread too.
pub(crate) fn request_redraw_created(created_id: u64) {
    PENDING_REDRAW.lock().unwrap().push(created_id);
    wake_impl();
}

fn take_redraw_requests() -> Vec<u64> {
    std::mem::take(&mut *PENDING_REDRAW.lock().unwrap())
}

pub fn open_window_with_title(
    width: f32,
    height: f32,
    title: String,
    content: Option<Box<dyn Fn(&mut ComposeCtx) + Send>>,
    on_close: Option<Box<dyn FnMut() + Send>>,
    created_id: Option<u64>,
    theme: Option<crate::theme::WindowTheme>,
) {
    open_window_with_saveable_key(
        width,
        height,
        title,
        WindowOptions::default(),
        content,
        on_close,
        created_id,
        None,
        theme,
    );
}

/// [`open_window_with_title`] plus a STABLE key for saveable state.
///
/// The key has to survive a close: it is what a re-opened window is matched against. `created_id`
/// cannot do that job (a fresh one is minted per window), so the declarative `Window` passes the
/// salted key of its own call site. For compatibility this wrapper also uses the key for disk
/// persistence; new code should call [`open_window_with_keys`] (or `Window::key`) to keep the two
/// keys separate.
pub fn open_window_with_saveable_key(
    width: f32,
    height: f32,
    title: String,
    options: WindowOptions,
    content: Option<Box<dyn Fn(&mut ComposeCtx) + Send>>,
    on_close: Option<Box<dyn FnMut() + Send>>,
    created_id: Option<u64>,
    saveable_key: Option<u64>,
    theme: Option<crate::theme::WindowTheme>,
) {
    open_window_with_keys(
        width,
        height,
        title,
        options,
        content,
        on_close,
        created_id,
        saveable_key,
        // The wrapper predates the split and wrote this key to disk; keep that behaviour so an
        // existing caller does not silently lose persistence.
        saveable_key,
        theme,
    );
}

/// [`open_window_with_saveable_key`] plus a separate key for state that outlives the process.
///
/// The two are split on purpose: `saveable_key` is the declaration site's salted key and is only
/// valid while the tree keeps its shape, while `persist_key` comes from an application-chosen
/// `.key(..)` and is the only one written to disk.
#[allow(clippy::too_many_arguments)]
pub fn open_window_with_keys(
    width: f32,
    height: f32,
    title: String,
    options: WindowOptions,
    content: Option<Box<dyn Fn(&mut ComposeCtx) + Send>>,
    on_close: Option<Box<dyn FnMut() + Send>>,
    created_id: Option<u64>,
    saveable_key: Option<u64>,
    persist_key: Option<u64>,
    theme: Option<crate::theme::WindowTheme>,
) {
    open_window_with_keys_owned(
        width,
        height,
        title,
        options,
        content,
        on_close,
        created_id,
        saveable_key,
        persist_key,
        crate::app::window_state::WindowPosition::Default,
        crate::app::window_state::WindowPlacement::Windowed,
        true,
        None,
        theme,
    );
}

/// The internal form, carrying the composer that declared the window (`None` for the platform-level
/// API). The root-level lifecycle uses it to tell which live windows its declarations own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_window_with_keys_owned(
    width: f32,
    height: f32,
    title: String,
    options: WindowOptions,
    content: Option<Box<dyn Fn(&mut ComposeCtx) + Send>>,
    on_close: Option<Box<dyn FnMut() + Send>>,
    created_id: Option<u64>,
    saveable_key: Option<u64>,
    persist_key: Option<u64>,
    position: crate::app::window_state::WindowPosition,
    placement: crate::app::window_state::WindowPlacement,
    visible: bool,
    owner: Option<u64>,
    theme: Option<crate::theme::WindowTheme>,
) {
    let mut options = options;
    options.normalize(crate::app::window_state::WindowCapabilities::platform());
    GLOBAL_PENDING.lock().unwrap().push(PendingWindow {
        width,
        height,
        title,
        options,
        content,
        on_close,
        created_id,
        saveable_key,
        persist_key,
        position,
        placement,
        visible,
        owner,
        theme,
    });
    wake_impl();
}

fn wake_impl() {
    if let Some(ref proxy) = *APP_PROXY.lock().unwrap() {
        proxy.wake_up();
        return;
    }
    debug::wake();
}

fn take_pending_windows() -> Vec<PendingWindow> {
    std::mem::take(&mut *GLOBAL_PENDING.lock().unwrap())
}

/// Apply a change of this window's theme: re-resolve it, and when what was drawn is now wrong, re-run the
/// tree — no component looks at the theme by itself, they resolved their colours, type scale and direction
/// when they composed.
///
/// Per WINDOW on purpose: the system theme is process-wide, but "already applied" is not (a single global
/// pending flag is consumed by whichever window renders first, which left every other window — and every
/// sub-window of a tree that switched its own theme node — on its old palette). A `Fixed` window with the
/// default type scale resolves the same values again and stops here, so a system theme change costs it
/// nothing.

/// Which node a press lands on, measured — the rule material3's `SecondaryEditable` anchor depends on.
///
/// material3 consumes the pointer DOWN there so a click on the icon inside the field does not move the
/// caret (`ExposedDropdownMenu.kt:1427-1429`). winia has no consume flag; what it has instead is "the
/// press goes to the innermost node on the hit path that declares a gesture"
/// (`press_gesture_target`). These tests pin that rule where the menu anchor needs it, including the
/// trap a first attempt hits: a `Clickable` is NOT a gesture (`Modifier::has_gesture` lists the tap and
/// drag callbacks only), so an anchor element carrying just `clickable` still lets the field's own
/// press — the caret placement — fire.

/// §3.6 coordinate-consistency regression: the local coordinates dispatch_ptr_event hands a handler
/// must match hit_test/scene_to_node_local (the same coordinate space), so a custom PointerEvent's
/// drag/capture position inside a scrolling container is not offset.

/// Dual track (exp/modifier-node): KeyNode and the enum KbEvent are dispatched together.
/// dispatch_key_to_focus needs a PerWindow (the ancestor lookup walks the arena), so this builds a
/// real PerWindow + Composer tree and checks end to end: the enum and the node each receive the
/// event once, enum first.

/// §3.8 chain-level nested-scroll integration test: dispatch_nested_scroll_delta's pre/post order and
/// target participation. The tree is root(connection R) -> mid(connection M) ->
/// target(scroll + connection T). Verifies:
/// 1. pre runs in forward order R -> M -> T
/// 2. after the child consumes, post runs in reverse order M -> T -> R (**including target T**: a
///    TopAppBar-style connection hangs off the scroll container node, and excluding the target would
///    break its post callback)

/// The release-velocity floor at the fling call site, and the exception a paged list gets from it.

/// Drag-scroll target reproduction (user report: pressing on the outer content and dragging scrolled
/// the inner list). Builds a tree with the same geometry as nested_scroll_demo: an outer scroll
/// viewport of 536 (y=184..720) and an inner one of 180 (content flow at y=296, visually 480..660,
/// scroll_viewport set). Verifies that a press in the outer content's 0-7 band (say y=250) has
/// hit_test hit the outer content node, not the inner one, so drag_scroll's target selection (walk the
/// path in reverse for a scroll) picks the outer node.

pub fn run_app(app: impl Fn(&mut ComposeCtx) + 'static) {
    let event_loop = EventLoop::new().expect("event loop");
    run_app_with_event_loop(event_loop, app, PlatformState::default());
}

/// Android entry point: the event loop must be built with the `AndroidApp` passed to
/// `android_main`, so the desktop `EventLoop::new()` path cannot be reused here.
#[cfg(target_os = "android")]
pub fn run_app_android(
    android_app: winit::platform::android::activity::AndroidApp,
    app: impl Fn(&mut ComposeCtx) + 'static,
) {
    use winit::platform::android::EventLoopBuilderExtAndroid;

    // Keep a clone for UI access after the event loop takes ownership of the original.
    let ui_android_app = android_app.clone();
    // Seed the system theme before the first composition. Android has no winit ThemeChanged
    // event, and dark-light has no Android backend, so without this the first frame would always
    // resolve to light.
    crate::theme::note_platform_theme(crate::platform::android::theme::is_dark(&ui_android_app));
    // The NDK configuration is Android's answer to "which locale is this app in". It reports the
    // language and region as two-character codes and no script subtag, which the i18n design records
    // as a limitation; an application that needs `zh-Hans` vs `zh-Hant` sets the locales itself.
    // Adoption, not `set_locales`: the platform's value is not the application's choice, so it must
    // neither be persisted nor stop a later system-language change from arriving.
    if !crate::res::locales_are_explicit()
        && let Some(locale) = crate::platform::android::locale::current(&ui_android_app)
    {
        crate::res::adopt_platform_locales(vec![locale]);
    }
    crate::assets::init_android(android_app.asset_manager());
    crate::platform::android::back::attach(&ui_android_app);
    let event_loop = EventLoop::builder()
        .with_android_app(android_app)
        .build()
        .expect("event loop");
    run_app_with_event_loop(
        event_loop,
        app,
        PlatformState {
            android_app: Some(ui_android_app),
        },
    );
}

fn run_app_with_event_loop(
    event_loop: EventLoop,
    app: impl Fn(&mut ComposeCtx) + 'static,
    platform: PlatformState,
) {
    #[cfg(target_os = "linux")]
    {
        use winit::platform::wayland::EventLoopExtWayland;
        crate::app::window_state::set_wayland(event_loop.is_wayland());
    }
    #[cfg(not(target_os = "android"))]
    crate::assets::init_desktop_default();
    // Own the tokio runtime: effects (LaunchedEffect, debug WS server) need
    // `Handle::try_current()` during composition. Demos must NOT create their
    // own runtime (nesting `Runtime::new()` under an entered guard is a no-op
    // shadow — spawns would land on the orphaned runtime, never driven).
    let owned = match tokio::runtime::Handle::try_current() {
        Ok(_) => None,
        Err(_) => Some(tokio::runtime::Runtime::new().expect("tokio runtime")),
    };
    // Hold the guard above all blocking calls (EventLoop::run_app never
    // returns): `Runtime::new()` panics ("Cannot start a runtime from within
    // a runtime") if called while entered; `Runtime::block_on` on a nested
    // `Runtime::new()` hits the same panic.
    let _guard = owned.as_ref().map(|rt| rt.enter());
    debug::begin_session();
    let proxy = event_loop.create_proxy();
    debug::set_event_loop_proxy(proxy.clone());
    let proxy2 = proxy.clone();
    *APP_PROXY.lock().unwrap() = Some(proxy);
    crate::runtime::state::set_wake_fn(move || {
        proxy2.wake_up();
    });
    #[cfg(not(target_os = "android"))]
    debug::start_stdin_channel();
    debug::start_ws_server();
    let state = AppState {
        platform,
        init: Some(Box::new(app)),
        root: None,
        was_animating: false,
        saveable: HashMap::new(),
        windows: HashMap::new(),
        pending_content: Vec::new(),
        parent_window_id: None,
    };
    event_loop.run_app(state).expect("run_app");
    debug::end_session();
}

#[cfg(test)]
mod drag_target_selection_tests;
#[cfg(test)]
mod frame_throttle_tests;
#[cfg(test)]
mod key_node_dual_track_tests;
#[cfg(test)]
mod pointer_dispatch_coord_tests;
#[cfg(test)]
mod pointer_icon_tests;
#[cfg(test)]
mod press_target_tests;
#[cfg(test)]
mod wheel_paging_tests;
/// The wheel's page step: one notch pages, a stream of tiny high-resolution events has to bank a notch's
/// worth of travel before any of them may, and a plain list never pages at all.
///
/// These pin the decisions `WheelPager` and `wheel_page_step` make, which is where a pager's feel lives.
/// Without the gate, a 3 px `PixelDelta` at 120 Hz turned a page per event (a dozen pages for one
/// flick); without the shared finder, the overlay layers could not page at all and a HorizontalPager
/// could not be moved by a plain wheel.

#[cfg(test)]
mod window_theme_tests;

mod app_state;
mod per_window;
mod wheel;
mod window_geometry;

pub(crate) use app_state::*;
pub(crate) use per_window::*;
pub(crate) use wheel::*;
