//! Skia Graphite rendering into a wgpu swapchain texture.
use std::cell::RefCell;
use std::collections::HashMap;
use std::convert::AsRef;
use std::future::Future;
use std::ops::Deref;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex};
use std::task::{Context, Poll, Waker};

use skia_safe::gpu::graphite;
use skia_safe::wgpu;
use skia_safe::{ColorType, Image, Surface, image::RequiredProperties};
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use winit::window::Window;

use super::capture;

/// Own the winit window so wgpu can hold a `'static` surface handle.
struct OwnedWindow(Arc<Box<dyn Window>>);

impl HasWindowHandle for OwnedWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for OwnedWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

/// Swapchain presentation policy for `wgpu` windows.
///
/// Default (`Auto`) prefers tear-free non-blocking triple buffering (`Mailbox`) over `Fifo`
/// and preserves wgpu's default frame latency (`2`), matching the measured 300 Hz Windows Vulkan
/// pacing baseline. `LowLatency` prefers `Mailbox` with `desired_maximum_frame_latency = 1`,
/// while `PowerSave` / `Fifo` / `FifoRelaxed` opt into vsync-throttled queueing.
///
/// Set via `WINIA_PRESENT_POLICY` (`auto`, `low-latency`, `power-save`, `mailbox`, `fifo`,
/// `fifo-relaxed`; underscores and case variants are accepted) and override queue depth with
/// `WINIA_MAX_FRAME_LATENCY`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentPolicy {
    #[default]
    Auto,
    LowLatency,
    PowerSave,
    Mailbox,
    Fifo,
    FifoRelaxed,
}

impl PresentPolicy {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "auto" => Some(Self::Auto),
            "low-latency" | "lowlatency" => Some(Self::LowLatency),
            "power-save" | "powersave" => Some(Self::PowerSave),
            "mailbox" => Some(Self::Mailbox),
            "fifo" => Some(Self::Fifo),
            "fifo-relaxed" | "fiforelaxed" => Some(Self::FifoRelaxed),
            _ => None,
        }
    }

    pub(crate) fn from_env() -> Self {
        std::env::var("WINIA_PRESENT_POLICY")
            .ok()
            .and_then(|v| Self::parse(&v))
            .unwrap_or_default()
    }

    pub(crate) fn default_frame_latency(self) -> Option<u32> {
        match self {
            Self::LowLatency => Some(1),
            Self::Auto | Self::PowerSave | Self::Mailbox | Self::Fifo | Self::FifoRelaxed => None,
        }
    }
}

fn select_present_mode(
    policy: PresentPolicy,
    supported: &[wgpu::PresentMode],
    fallback: wgpu::PresentMode,
) -> wgpu::PresentMode {
    let has = |mode: wgpu::PresentMode| supported.contains(&mode);
    match policy {
        PresentPolicy::Auto | PresentPolicy::LowLatency | PresentPolicy::Mailbox => {
            if has(wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else if has(wgpu::PresentMode::Fifo) {
                wgpu::PresentMode::Fifo
            } else {
                fallback
            }
        }
        PresentPolicy::PowerSave | PresentPolicy::Fifo => {
            if has(wgpu::PresentMode::Fifo) {
                wgpu::PresentMode::Fifo
            } else {
                fallback
            }
        }
        PresentPolicy::FifoRelaxed => {
            if has(wgpu::PresentMode::FifoRelaxed) {
                wgpu::PresentMode::FifoRelaxed
            } else if has(wgpu::PresentMode::Fifo) {
                wgpu::PresentMode::Fifo
            } else {
                fallback
            }
        }
    }
}

fn resolve_frame_latency(policy: PresentPolicy, default_latency: u32, env_override: Option<u32>) -> u32 {
    env_override
        .filter(|&v| v > 0)
        .or_else(|| policy.default_frame_latency())
        .unwrap_or(default_latency)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RendererInitState {
    #[default]
    Idle,
    Pending,
    Ready,
    Failed,
    Destroyed,
}

impl RendererInitState {
    fn start_async(&mut self) -> bool {
        if *self != Self::Idle {
            return false;
        }
        *self = Self::Pending;
        true
    }

    fn finish(&mut self, success: bool) {
        *self = if success { Self::Ready } else { Self::Failed };
    }

    fn reset(&mut self) {
        *self = Self::Idle;
    }
}

pub(crate) struct WgpuWindow {
    window: Arc<Box<dyn Window>>,
    renderer: Option<WgpuRenderer>,
    pending_renderer: Option<Receiver<Result<GpuSurface, String>>>,
    renderer_cancel: Option<Arc<AtomicBool>>,
    transparent: bool,
    async_renderer: bool,
    init_state: RendererInitState,
    occluded: bool,
}

impl WgpuWindow {
    pub(crate) fn new(
        _event_loop: &dyn ActiveEventLoop,
        window: Arc<Box<dyn Window>>,
        transparent: bool,
    ) -> Self {
        Self::new_inner(window, transparent, false)
    }

    pub(crate) fn new_async(
        _event_loop: &dyn ActiveEventLoop,
        window: Arc<Box<dyn Window>>,
        transparent: bool,
    ) -> Self {
        Self::new_inner(window, transparent, true)
    }

    fn new_inner(window: Arc<Box<dyn Window>>, transparent: bool, async_renderer: bool) -> Self {
        let mut window = Self {
            window,
            renderer: None,
            pending_renderer: None,
            renderer_cancel: None,
            transparent,
            async_renderer,
            init_state: RendererInitState::Idle,
            occluded: false,
        };
        if async_renderer {
            window.start_renderer_task();
        }
        window
    }

    fn start_renderer_task(&mut self) {
        self.cancel_renderer_task();
        self.occluded = false;
        if !self.init_state.start_async() {
            return;
        }
        let surface = match GPU_INSTANCE.create_surface(OwnedWindow(self.window.clone())) {
            Ok(surface) => surface,
            Err(error) => {
                self.init_state.finish(false);
                log::error!("[wgpu] could not create the surface: {error}");
                return;
            }
        };
        let size = self.window.surface_size();
        let transparent = self.transparent;
        let redraw_window = self.window.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let (sender, receiver) = mpsc::channel();
        match std::thread::Builder::new()
            .name("winia-wgpu-surface".into())
            .spawn(move || {
                let result = catch_surface_panic(|| {
                    GpuSurface::from_surface_cancellable(surface, size, transparent, &worker_cancel)
                });
                let cancelled = worker_cancel.load(Ordering::Acquire);
                let _ = sender.send(result);
                if !cancelled {
                    redraw_window.request_redraw();
                }
            }) {
            Ok(_) => {
                self.pending_renderer = Some(receiver);
                self.renderer_cancel = Some(cancel);
            }
            Err(error) => {
                self.init_state.finish(false);
                log::error!("[wgpu] could not start surface initialization: {error}");
            }
        }
    }

    fn ensure_renderer(&mut self) -> bool {
        if matches!(
            self.init_state,
            RendererInitState::Failed | RendererInitState::Destroyed
        ) {
            return false;
        }
        if self.renderer.is_some() {
            return true;
        }
        let pending = self.pending_renderer.as_ref().map(|rx| rx.try_recv());
        match pending {
            Some(Ok(Ok(surface))) => {
                self.pending_renderer = None;
                self.renderer_cancel = None;
                match WgpuRenderer::from_surface(surface, self.window.surface_size()) {
                    Ok(renderer) => {
                        self.renderer = Some(renderer);
                        self.init_state.finish(true);
                    }
                    Err(error) => {
                        self.init_state.finish(false);
                        log::error!("[wgpu] could not create the renderer: {error}");
                        return false;
                    }
                }
            }
            Some(Ok(Err(error))) => {
                self.pending_renderer = None;
                self.init_state.finish(false);
                log::error!("[wgpu] could not create the surface: {error}");
                return false;
            }
            Some(Err(TryRecvError::Empty)) => return false,
            Some(Err(TryRecvError::Disconnected)) => {
                self.pending_renderer = None;
                self.init_state.finish(false);
                log::error!("[wgpu] surface initialization thread disconnected");
                return false;
            }
            None => {
                if self.async_renderer {
                    self.start_renderer_task();
                    return false;
                }
                match WgpuRenderer::new(self.window.clone(), self.transparent) {
                    Ok(renderer) => {
                        self.renderer = Some(renderer);
                        self.init_state.finish(true);
                    }
                    Err(error) => {
                        // Synchronous windows keep the historic retry path; only native popups use
                        // terminal async failure so the host can fall back to InWindow.
                        log::error!("[wgpu] could not create the renderer: {error}");
                        return false;
                    }
                }
            }
        }
        true
    }

    pub(crate) fn window(&self) -> &dyn Window {
        &**self.window
    }

    pub(crate) fn renderer_pending(&self) -> bool {
        self.init_state == RendererInitState::Pending
    }

    pub(crate) fn renderer_failed(&self) -> bool {
        self.init_state == RendererInitState::Failed
    }

    pub(crate) fn renderer_destroyed(&self) -> bool {
        self.init_state == RendererInitState::Destroyed
    }

    pub(crate) fn renderer_occluded(&self) -> bool {
        self.occluded
    }

    pub(crate) fn renderer_unavailable(&self) -> bool {
        self.renderer_pending()
            || self.renderer_failed()
            || self.renderer_destroyed()
            || self.renderer_occluded()
    }

    fn cancel_renderer_task(&mut self) {
        if let Some(cancel) = self.renderer_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
    }

    pub(crate) fn release_failed_renderer(&mut self) {
        if self.init_state == RendererInitState::Failed {
            self.renderer = None;
            self.pending_renderer = None;
            self.renderer_cancel = None;
        }
    }

    pub(crate) fn destroy_surface(&mut self) {
        self.cancel_renderer_task();
        self.renderer = None;
        self.pending_renderer = None;
        self.occluded = false;
        self.init_state = RendererInitState::Destroyed;
    }

    pub(crate) fn recreate_surface(&mut self, _event_loop: &dyn ActiveEventLoop) {
        if self.init_state == RendererInitState::Pending
            || (self.renderer.is_some() && self.init_state != RendererInitState::Failed)
        {
            return;
        }
        self.cancel_renderer_task();
        self.renderer = None;
        self.pending_renderer = None;
        self.occluded = false;
        self.init_state.reset();
        if self.async_renderer {
            self.start_renderer_task();
        } else {
            let _ = self.ensure_renderer();
        }
    }

    pub(crate) fn resize(&mut self) {
        if let Some(renderer) = self.renderer.as_mut() {
            let size = self.window.surface_size();
            renderer.resize(size.width, size.height);
        }
    }

    /// Reconfigure the swapchain only when the target physical size differs from the current
    /// surface configuration (wgpu waits for GPU idle on every `Surface::configure`).
    pub(crate) fn resize_to(&mut self, width: u32, height: u32) {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.resize(width, height);
        }
    }

    /// Clear cached occlusion when the platform reports the window is visible again.
    pub(crate) fn clear_occluded(&mut self) {
        self.occluded = false;
    }

    pub(crate) fn draw(&mut self, draw_fn: impl FnOnce(&mut Surface)) -> bool {
        if !self.ensure_renderer() {
            return false;
        }
        let Some(renderer) = self.renderer.as_mut() else {
            log::error!("[wgpu] draw without a surface; dropping the frame");
            return false;
        };
        self.occluded = false;
        #[cfg(feature = "fps")]
        let fps_draw_started = std::time::Instant::now();
        let frame = match renderer.gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                let size = self.window.surface_size();
                renderer.reconfigure(size.width.max(1), size.height.max(1));
                self.window.request_redraw();
                return false;
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                self.window.request_redraw();
                return false;
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                self.occluded = true;
                return false;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                if self.async_renderer {
                    self.init_state.finish(false);
                    self.renderer_cancel = None;
                }
                log::error!("[wgpu] acquiring the frame failed validation");
                return false;
            }
        };
        let Some(color_type) = color_type_for_format(renderer.gpu.config.format) else {
            if self.async_renderer {
                self.init_state.finish(false);
                self.renderer_cancel = None;
            }
            log::error!(
                "[wgpu] unsupported surface format {:?}",
                renderer.gpu.config.format
            );
            return false;
        };
        let mut surface = graphite::wgpu::surfaces::wrap_texture(
            &mut renderer.recorder,
            &frame.texture,
            color_type,
            None,
            None,
        )
        .unwrap_or_else(|| panic!("could not wrap the wgpu swapchain texture for Skia"));

        #[cfg(feature = "fps")]
        let fps_acquired = fps_draw_started.elapsed();
        draw_fn(&mut surface);
        #[cfg(feature = "fps")]
        let fps_painted = fps_draw_started.elapsed();

        let mut recording = renderer
            .recorder
            .snap()
            .expect("could not snap the Graphite recording");
        let status = renderer
            .context
            .insert_recording(&graphite::InsertRecordingInfo::new(&mut recording));
        if status != graphite::InsertStatus::Success {
            if self.async_renderer {
                self.init_state.finish(false);
                self.renderer_cancel = None;
            }
            log::error!("[wgpu] Graphite insert_recording failed: {status:?}");
            return false;
        }
        if !renderer.context.submit(None) {
            if self.async_renderer {
                self.init_state.finish(false);
                self.renderer_cancel = None;
            }
            log::error!("[wgpu] Graphite submit failed");
            return false;
        }
        if capture::take_capture_request() {
            capture::capture_surface(&mut renderer.context, &mut surface);
        }
        drop(surface);
        drop(recording);
        #[cfg(feature = "fps")]
        let fps_submitted = fps_draw_started.elapsed();
        self.window.pre_present_notify();
        renderer.gpu.queue.present(frame);
        #[cfg(feature = "fps")]
        {
            let acquire_ms = fps_acquired.as_secs_f64() * 1000.0;
            let paint_ms = (fps_painted.saturating_sub(fps_acquired)).as_secs_f64() * 1000.0;
            let submit_ms = (fps_submitted.saturating_sub(fps_painted)).as_secs_f64() * 1000.0;
            let total_ms = fps_draw_started.elapsed().as_secs_f64() * 1000.0;
            let present_ms = (total_ms - fps_submitted.as_secs_f64() * 1000.0).max(0.0);
            crate::fps::note_draw_phases(
                acquire_ms as f32,
                paint_ms as f32,
                submit_ms as f32,
                present_ms as f32,
            );
            if std::env::var_os("WINIA_FPS_LOG").is_some() && total_ms >= 16.0 {
                eprintln!(
                    "[draw-spike] acquire={acquire_ms:.2}ms paint={paint_ms:.2}ms submit={submit_ms:.2}ms present={present_ms:.2}ms total={total_ms:.2}ms"
                );
            }
            if std::env::var_os("WINIA_FPS_TRACE").is_some() {
                eprintln!(
                    "[draw] acquire={acquire_ms:.2}ms paint={paint_ms:.2}ms submit={submit_ms:.2}ms present={present_ms:.2}ms total={total_ms:.2}ms"
                );
            }
        }
        true
    }
}

impl Deref for WgpuWindow {
    type Target = dyn Window;

    fn deref(&self) -> &Self::Target {
        self.window.as_ref().as_ref()
    }
}

impl AsRef<dyn Window> for WgpuWindow {
    fn as_ref(&self) -> &dyn Window {
        self.window.as_ref().as_ref()
    }
}

fn catch_surface_panic<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|payload| {
        let detail = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown panic");
        Err(format!("surface initialization panicked: {detail}"))
    })
}

static GPU_INSTANCE: LazyLock<wgpu::Instance> = LazyLock::new(wgpu::Instance::default);

#[derive(Clone)]
struct GpuAdapter {
    adapter: wgpu::Adapter,
}

static GPU_ADAPTER: Mutex<Option<GpuAdapter>> = Mutex::new(None);

/// Reuse the process-wide instance and adapter across surfaces. Each window still owns its device,
/// swapchain, Graphite context and recorder: Skia Graphite contexts on one shared device invalidate
/// each other's resources when one window is closed.
fn shared_gpu_adapter(
    surface: &wgpu::Surface<'_>,
) -> Result<(GpuAdapter, wgpu::SurfaceCapabilities), String> {
    if let Some(gpu) = GPU_ADAPTER
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
    {
        let capabilities = surface.get_capabilities(&gpu.adapter);
        if capabilities
            .formats
            .iter()
            .any(|format| color_type_for_format(*format).is_some())
        {
            return Ok((gpu, capabilities));
        }
    }

    let adapter = block_on(GPU_INSTANCE.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(surface),
        ..Default::default()
    }))
    .map_err(|error| format!("request_adapter: {error}"))?;
    // Which adapter this window actually runs on, printed once: a software fallback (WARP /
    // lavapipe) turns every "why is a frame this expensive" question into a different one, and
    // nothing else reports it.
    {
        let info = adapter.get_info();
        debug_log!(
            "[wgpu] adapter name={:?} backend={:?} device_type={:?} driver={:?} {}",
            info.name,
            info.backend,
            info.device_type,
            info.driver,
            info.driver_info
        );
    }
    let gpu = GpuAdapter { adapter };
    let capabilities = surface.get_capabilities(&gpu.adapter);
    *GPU_ADAPTER
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(gpu.clone());
    Ok((gpu, capabilities))
}

struct GpuSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    configured: bool,
}

impl GpuSurface {
    fn new(window: Arc<Box<dyn Window>>, transparent: bool) -> Result<Self, String> {
        let surface = GPU_INSTANCE
            .create_surface(OwnedWindow(window.clone()))
            .map_err(|error| format!("create_surface: {error}"))?;
        let size = window.surface_size();
        Self::from_surface(surface, size, transparent)
    }

    fn from_surface(
        surface: wgpu::Surface<'static>,
        size: winit::dpi::PhysicalSize<u32>,
        transparent: bool,
    ) -> Result<Self, String> {
        let cancel = AtomicBool::new(false);
        Self::from_surface_cancellable(surface, size, transparent, &cancel)
    }

    fn from_surface_cancellable(
        surface: wgpu::Surface<'static>,
        size: winit::dpi::PhysicalSize<u32>,
        transparent: bool,
        cancel: &AtomicBool,
    ) -> Result<Self, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("surface initialization cancelled".into());
        }
        let (gpu, capabilities) = shared_gpu_adapter(&surface)?;
        if cancel.load(Ordering::Acquire) {
            return Err("surface initialization cancelled".into());
        }
        let adapter = gpu.adapter.clone();
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|error| format!("request_device: {error}"))?;
        if cancel.load(Ordering::Acquire) {
            return Err("surface initialization cancelled".into());
        }
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| "the surface does not support the adapter".to_string())?;
        if let Some(format) = capabilities
            .formats
            .iter()
            .find(|format| !format.has_srgb_suffix() && color_type_for_format(**format).is_some())
        {
            config.format = *format;
        }
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if capabilities.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        } else {
            log::warn!("[wgpu] the surface cannot copy pixels for debug capture");
        }
        config.alpha_mode = if transparent {
            if capabilities
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
            {
                wgpu::CompositeAlphaMode::PreMultiplied
            } else if capabilities
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
            {
                wgpu::CompositeAlphaMode::PostMultiplied
            } else {
                log::warn!(
                    "[wgpu] transparent window requested, but the surface only offers {:?}",
                    capabilities.alpha_modes
                );
                wgpu::CompositeAlphaMode::Opaque
            }
        } else if capabilities
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::Opaque)
        {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            config.alpha_mode
        };
        if cancel.load(Ordering::Acquire) {
            return Err("surface initialization cancelled".into());
        }
        let present_policy = PresentPolicy::from_env();
        config.present_mode = select_present_mode(
            present_policy,
            &capabilities.present_modes,
            config.present_mode,
        );
        let env_latency = std::env::var("WINIA_MAX_FRAME_LATENCY")
            .ok()
            .and_then(|v| v.parse::<u32>().ok());
        config.desired_maximum_frame_latency = resolve_frame_latency(
            present_policy,
            config.desired_maximum_frame_latency,
            env_latency,
        );
        Ok(Self {
            surface,
            config,
            device,
            queue,
            configured: false,
        })
    }

    fn configure(&mut self) {
        #[cfg(feature = "fps")]
        crate::fps::note_surface_configure();
        self.surface.configure(&self.device, &self.config);
        self.configured = true;
    }

    fn resize(&mut self, width: u32, height: u32) {
        if !should_reconfigure_surface(
            self.configured,
            self.config.width,
            self.config.height,
            width,
            height,
        ) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.configure();
    }

    /// Always reconfigure the swapchain (used for `Outdated`/`Lost` recovery even at the same size).
    fn reconfigure(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.configure();
    }
}

fn should_reconfigure_surface(
    configured: bool,
    current_width: u32,
    current_height: u32,
    width: u32,
    height: u32,
) -> bool {
    width > 0 && height > 0 && (!configured || current_width != width || current_height != height)
}

struct WgpuRenderer {
    // Fields drop in declaration order: recorder, then context, then the wgpu device and queue.
    recorder: graphite::Recorder,
    context: graphite::Context,
    gpu: GpuSurface,
}

impl WgpuRenderer {
    fn new(window: Arc<Box<dyn Window>>, transparent: bool) -> Result<Self, String> {
        let size = window.surface_size();
        Self::from_surface(GpuSurface::new(window, transparent)?, size)
    }

    fn from_surface(
        mut gpu: GpuSurface,
        size: winit::dpi::PhysicalSize<u32>,
    ) -> Result<Self, String> {
        // Surface configuration stays on the UI thread. A background worker may have been cancelled
        // after the native surface was torn down, so it must never configure that stale surface.
        gpu.resize(size.width.max(1), size.height.max(1));
        let mut context = graphite::wgpu::context_factory::make_wgpu(&gpu.device, &gpu.queue, None)
            .ok_or_else(|| "Skia rejected the wgpu device".to_string())?;
        let mut options = graphite::RecorderOptions::new();
        options.set_image_provider(CachingImageProvider::default());
        let recorder = context
            .make_recorder(Some(&options))
            .ok_or_else(|| "could not create a Graphite recorder".to_string())?;
        Ok(Self {
            recorder,
            context,
            gpu,
        })
    }

    fn configure(&mut self) {
        self.gpu.configure();
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.gpu.resize(width, height);
    }

    fn reconfigure(&mut self, width: u32, height: u32) {
        self.gpu.reconfigure(width, height);
    }
}

const MAX_CACHED_IMAGES: usize = 256;
const MAX_CACHED_IMAGE_BYTES: usize = 128 * 1024 * 1024;

type ImageCacheKey = (u32, bool);

struct CachedImageEntry {
    image: Image,
    bytes: usize,
    prev: Option<ImageCacheKey>,
    next: Option<ImageCacheKey>,
}

#[derive(Default)]
struct ImageLruState {
    entries: HashMap<ImageCacheKey, CachedImageEntry>,
    head: Option<ImageCacheKey>,
    tail: Option<ImageCacheKey>,
    total_bytes: usize,
}

impl ImageLruState {
    fn detach(&mut self, key: ImageCacheKey) -> Option<(Image, usize)> {
        let entry = self.entries.remove(&key)?;
        if let Some(prev) = entry.prev {
            if let Some(p) = self.entries.get_mut(&prev) {
                p.next = entry.next;
            }
        } else {
            self.head = entry.next;
        }
        if let Some(next) = entry.next {
            if let Some(n) = self.entries.get_mut(&next) {
                n.prev = entry.prev;
            }
        } else {
            self.tail = entry.prev;
        }
        self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
        Some((entry.image, entry.bytes))
    }

    fn push_back(&mut self, key: ImageCacheKey, image: Image, bytes: usize) {
        let prev = self.tail;
        if let Some(t) = prev {
            if let Some(tail_entry) = self.entries.get_mut(&t) {
                tail_entry.next = Some(key);
            }
        } else {
            self.head = Some(key);
        }
        self.tail = Some(key);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CachedImageEntry {
                image,
                bytes,
                prev,
                next: None,
            },
        );
    }

    fn get_touch(&mut self, key: ImageCacheKey) -> Option<Image> {
        if !self.entries.contains_key(&key) {
            return None;
        }
        if self.tail == Some(key) {
            return self.entries.get(&key).map(|e| e.image.clone());
        }
        let (image, bytes) = self.detach(key)?;
        self.push_back(key, image.clone(), bytes);
        Some(image)
    }

    fn insert(&mut self, key: ImageCacheKey, image: Image, bytes: usize) {
        let _ = self.detach(key);
        self.push_back(key, image, bytes);
        while self.entries.len() > MAX_CACHED_IMAGES || self.total_bytes > MAX_CACHED_IMAGE_BYTES {
            let Some(oldest) = self.head else {
                break;
            };
            if self.entries.len() == 1 {
                break;
            }
            let _ = self.detach(oldest);
        }
    }
}

fn estimate_image_bytes(image: &Image, mipmapped: bool) -> usize {
    let info = image.image_info();
    let base = info
        .compute_min_byte_size()
        .max((info.width().max(1) as usize) * (info.height().max(1) as usize) * 4);
    if mipmapped { base + base / 3 } else { base }
}

#[derive(Default)]
struct CachingImageProvider {
    state: RefCell<ImageLruState>,
}

impl graphite::ImageProvider for CachingImageProvider {
    fn find_or_create(
        &self,
        recorder: &graphite::BorrowedRecorder,
        image: &Image,
        required: RequiredProperties,
    ) -> Option<Image> {
        let key = (image.unique_id(), required.mipmapped);
        if let Some(cached) = self.state.borrow_mut().get_touch(key) {
            return Some(cached);
        }

        // Uploading a picture-backed image can re-enter this provider, so never hold a cache borrow
        // across the upload. The returned texture preserves the source image's required properties.
        let mipmapped = required.mipmapped;
        let uploaded = recorder.texture_from_image(image, required)?;
        let bytes = estimate_image_bytes(&uploaded, mipmapped);
        self.state.borrow_mut().insert(key, uploaded.clone(), bytes);
        Some(uploaded)
    }
}

fn color_type_for_format(format: wgpu::TextureFormat) -> Option<ColorType> {
    match format {
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => {
            Some(ColorType::BGRA8888)
        }
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
            Some(ColorType::RGBA8888)
        }
        _ => None,
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_panic_becomes_a_surface_error_instead_of_losing_completion() {
        let result = catch_surface_panic::<()>(|| panic!("worker boom"));

        assert_eq!(
            result,
            Err("surface initialization panicked: worker boom".into())
        );
    }

    #[test]
    fn swapchain_formats_map_to_skia_color_types() {
        assert_eq!(
            color_type_for_format(wgpu::TextureFormat::Bgra8Unorm),
            Some(ColorType::BGRA8888)
        );
        assert_eq!(
            color_type_for_format(wgpu::TextureFormat::Rgba8UnormSrgb),
            Some(ColorType::RGBA8888)
        );
        assert_eq!(
            color_type_for_format(wgpu::TextureFormat::Depth32Float),
            None
        );
    }

    #[test]
    fn async_renderer_failure_is_terminal_until_surface_recreation() {
        let mut state = RendererInitState::Idle;
        assert!(state.start_async());
        assert_eq!(state, RendererInitState::Pending);
        assert!(
            !state.start_async(),
            "a pending task must not be duplicated"
        );

        state.finish(false);
        assert_eq!(state, RendererInitState::Failed);
        assert!(
            !state.start_async(),
            "a failed async initialization must not retry synchronously"
        );

        state.reset();
        assert_eq!(state, RendererInitState::Idle);
        assert!(
            state.start_async(),
            "surface recreation starts a fresh task"
        );
        state.finish(true);
        assert_eq!(state, RendererInitState::Ready);

        state = RendererInitState::Destroyed;
        assert!(
            !state.start_async(),
            "a stale background completion must not recreate a destroyed surface"
        );
        state.reset();
        assert!(state.start_async());
    }

    #[test]
    fn surface_resize_skips_zero_and_unchanged_dimensions() {
        assert!(should_reconfigure_surface(false, 800, 600, 800, 600));
        assert!(!should_reconfigure_surface(false, 800, 600, 0, 600));
        assert!(!should_reconfigure_surface(true, 800, 600, 0, 600));
        assert!(!should_reconfigure_surface(true, 800, 600, 800, 0));
        assert!(!should_reconfigure_surface(true, 800, 600, 800, 600));
        assert!(should_reconfigure_surface(true, 800, 600, 801, 600));
        assert!(should_reconfigure_surface(true, 800, 600, 800, 601));
    }

    #[test]
    fn image_lru_evicts_least_recently_used_and_respects_byte_budget() {
        let make_img = || {
            let mut s = skia_safe::surfaces::raster_n32_premul((4, 4)).expect("raster surface");
            s.image_snapshot()
        };
        let mut lru = ImageLruState::default();
        lru.insert((1, false), make_img(), 60 * 1024 * 1024);
        lru.insert((2, false), make_img(), 60 * 1024 * 1024);
        assert!(lru.get_touch((1, false)).is_some());
        // Inserting a third 60 MiB entry exceeds 128 MiB budget and must evict LRU key 2 (not 1).
        lru.insert((3, false), make_img(), 60 * 1024 * 1024);
        assert!(lru.entries.contains_key(&(1, false)));
        assert!(!lru.entries.contains_key(&(2, false)));
        assert!(lru.entries.contains_key(&(3, false)));
        assert!(lru.total_bytes <= MAX_CACHED_IMAGE_BYTES);
    }

    #[test]
    fn present_policy_parses_known_values_and_rejects_unknown() {
        assert_eq!(PresentPolicy::parse("auto"), Some(PresentPolicy::Auto));
        assert_eq!(PresentPolicy::parse("LOW_LATENCY"), Some(PresentPolicy::LowLatency));
        assert_eq!(PresentPolicy::parse("low-latency"), Some(PresentPolicy::LowLatency));
        assert_eq!(PresentPolicy::parse("power_save"), Some(PresentPolicy::PowerSave));
        assert_eq!(PresentPolicy::parse("mailbox"), Some(PresentPolicy::Mailbox));
        assert_eq!(PresentPolicy::parse("fifo"), Some(PresentPolicy::Fifo));
        assert_eq!(PresentPolicy::parse("fifo-relaxed"), Some(PresentPolicy::FifoRelaxed));
        assert_eq!(PresentPolicy::parse("immediate"), None);
        assert_eq!(PresentPolicy::parse(""), None);
    }

    #[test]
    fn present_mode_selection_and_latency_respect_policy_and_fallbacks() {
        use wgpu::PresentMode::{Fifo, FifoRelaxed, Immediate, Mailbox};
        let all = [Fifo, FifoRelaxed, Mailbox];
        let fifo_only = [Fifo];
        let immediate_only = [Immediate];

        assert_eq!(select_present_mode(PresentPolicy::Auto, &all, Fifo), Mailbox);
        assert_eq!(select_present_mode(PresentPolicy::Auto, &fifo_only, Fifo), Fifo);
        assert_eq!(select_present_mode(PresentPolicy::Auto, &immediate_only, Immediate), Immediate);
        assert_eq!(select_present_mode(PresentPolicy::PowerSave, &all, Mailbox), Fifo);
        assert_eq!(select_present_mode(PresentPolicy::Fifo, &all, Mailbox), Fifo);
        assert_eq!(select_present_mode(PresentPolicy::FifoRelaxed, &all, Fifo), FifoRelaxed);
        assert_eq!(select_present_mode(PresentPolicy::FifoRelaxed, &fifo_only, Immediate), Fifo);
        assert_eq!(select_present_mode(PresentPolicy::Mailbox, &fifo_only, Fifo), Fifo);

        assert_eq!(resolve_frame_latency(PresentPolicy::Auto, 2, None), 2);
        assert_eq!(resolve_frame_latency(PresentPolicy::LowLatency, 2, None), 1);
        assert_eq!(resolve_frame_latency(PresentPolicy::PowerSave, 2, None), 2);
        assert_eq!(resolve_frame_latency(PresentPolicy::LowLatency, 2, Some(3)), 3);
        assert_eq!(resolve_frame_latency(PresentPolicy::LowLatency, 2, Some(0)), 1);
        assert_eq!(resolve_frame_latency(PresentPolicy::Auto, 2, Some(0)), 2);
    }
}
