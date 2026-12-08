//! Snackbar——bottom transient message bar (counterpart of Compose Material3 `Snackbar`/`SnackbarHost`).
//!
//! Mechanism (aligned with Compose material3):
//! - `SnackbarHostState`: holds the currently shown `SnackbarData` (`State<Option<...>>`),
//!   `show()` pops up imperatively (Compose's `suspend showSnackbar` degrades to imperative——
//!   winia has no coroutine semantics; the action callback still works)
//! - `SnackbarHost`: observes hostState, `AnimatedVisibility` controls enter/exit
//!   (fade + slide in from the bottom——Compose default `slideInVertically + fadeIn`)
//! - `Snackbar`: visual component (inverse_surface rounded bar + message + action +
//!   dismiss button——M3 colors: `inverseSurface` background, `inverseOnSurface` text,
//!   `inversePrimary` action)
//!
//! Differences from Compose (design trade-offs):
//! - `showSnackbar`'s suspend semantics (waits for the action click/timeout result) degrade to
//!   imperative `show(data)`——the caller passes the action callback directly; no awaited result
//! - Auto-dismiss uses hostState internal timing (`remember_coroutine_scope` spawn)——
//!   controlled by `SnackbarDuration` (Short 4s / Long 10s / Indefinite manual dismiss)
//! - Single-item display (Compose has a queue——a new winia show replaces the current one)

use crate::composable;
use crate::graphics::{Color, Shape};
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;
use crate::theme::WiniaTheme;
use std::sync::Arc;

/// `SnackbarTokens.ContainerShape` = `ShapeTokens.CornerExtraSmall` = 4 dp.
pub const SNACKBAR_CORNER_RADIUS: f32 = 4.0;
/// `SnackbarTokens.ContainerElevation` = `ElevationTokens.Level3` = 6 dp (`Snackbar.kt:117`).
pub const SNACKBAR_SHADOW_ELEVATION: f32 = 6.0;

/// Snackbar display duration (counterpart of Compose `SnackbarDuration`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnackbarDuration {
    /// Short (auto-dismisses after 4s——Compose Short=4000ms)
    Short,
    /// Long (auto-dismisses after 10s——Compose Long=10000ms)
    Long,
    /// Indefinite (manual dismiss——Compose Indefinite)
    Indefinite,
    /// Custom duration (milliseconds)——for tests/special scenarios
    Custom(u64),
}

impl SnackbarDuration {
    fn millis(&self) -> Option<u64> {
        match self {
            SnackbarDuration::Short => Some(4000),
            SnackbarDuration::Long => Some(10000),
            SnackbarDuration::Indefinite => None,
            SnackbarDuration::Custom(ms) => Some(*ms),
        }
    }
}

/// Snackbar data (counterpart of Compose `SnackbarData`——message/actionLabel/duration/
/// dismissAction)
#[derive(Clone)]
pub struct SnackbarData {
    /// Message text
    pub message: String,
    /// Action button text (None = no action button)
    pub action_label: Option<String>,
    /// Display duration
    pub duration: SnackbarDuration,
    /// Whether to show the dismiss (×) button (counterpart of Compose `withDismissAction`)
    pub with_dismiss_action: bool,
    /// Action click callback (counterpart of Compose `performAction`——Compose handles it
    /// in the caller after showSnackbar resumes; winia degrades to a direct callback)
    pub on_action: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Manual PartialEq impl: the on_action callback is excluded from equality (State::set needs PartialEq——
/// the same message/action/duration counts as the same data, so callback changes do not trigger recomposition)
impl PartialEq for SnackbarData {
    fn eq(&self, other: &Self) -> bool {
        self.message == other.message
            && self.action_label == other.action_label
            && self.duration == other.duration
            && self.with_dismiss_action == other.with_dismiss_action
    }
}

/// Manual Debug impl: the on_action callback is excluded (Arc<dyn Fn> has no Debug)
impl std::fmt::Debug for SnackbarData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnackbarData")
            .field("message", &self.message)
            .field("action_label", &self.action_label)
            .field("duration", &self.duration)
            .field("with_dismiss_action", &self.with_dismiss_action)
            .finish()
    }
}

impl SnackbarData {
    /// Creates one (default Short + no action + no dismiss)
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            action_label: None,
            duration: SnackbarDuration::Short,
            with_dismiss_action: false,
            on_action: None,
        }
    }

    /// Sets the action button (text + click callback)
    pub fn action(
        mut self,
        label: impl Into<String>,
        on_click: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.action_label = Some(label.into());
        self.on_action = Some(Arc::new(on_click));
        self
    }

    /// Sets the duration
    pub fn duration(mut self, d: SnackbarDuration) -> Self {
        self.duration = d;
        self
    }

    /// Shows the dismiss button
    pub fn with_dismiss_action(mut self) -> Self {
        self.with_dismiss_action = true;
        self
    }
}

/// Snackbar host state (counterpart of Compose `SnackbarHostState`)——
/// holds the current snackbar data + show/hide control + auto-dismiss timing.
///
/// ```rust
/// let snackbar_host = ctx.remember(|| SnackbarHostState::new()).get();
/// // Pop up (from anywhere——button callbacks, etc.):
/// snackbar_host.show(SnackbarData::new("已保存").action("撤销", || undo()));
/// ```
#[derive(Clone)]
pub struct SnackbarHostState {
    /// Currently shown snackbar (None = hidden)
    data: State<Option<SnackbarData>>,
    /// Display progress (0→1 animation——duration = duration; completion callback dismisses)
    /// ⚠ Uses State instead of a purely imperative flag: the animation notifies via set each frame → SnackbarHost recomposes →
    /// the visuals follow (AnimatedVisibility already handles enter/exit; this State only drives auto-dismiss)
    progress: State<f32>,
}

impl SnackbarHostState {
    pub fn new() -> Self {
        Self {
            data: State::new(None),
            progress: State::new(0.0),
        }
    }

    /// Current snackbar data (read during composition——registers a dependency; changes trigger recomposition)
    pub fn current_snackbar_data(&self) -> Option<SnackbarData> {
        self.data.get().clone()
    }

    /// Current snackbar data (read **outside composition context**——a snapshot, registers no dependency).
    /// For animation completion callbacks / event callbacks and other non-composition scenarios (`get()` is
    /// safe without an active scope, but reading a snapshot is semantically more correct, avoiding mis-registered dependencies if this moves into a composition context later).
    pub(crate) fn peek_snackbar_data(&self) -> Option<SnackbarData> {
        self.data.peek().clone()
    }

    /// Imperatively shows a snackbar (a new show replaces the current one).
    /// Counterpart of Compose `suspend showSnackbar`——winia degrades to imperative (no await).
    /// The action callback is given in [`SnackbarData::action`].
    ///
    /// Auto-dismiss: `push_animatable_with_done(progress, 1.0, duration)`——
    /// the animation completion (duration elapsed) callback dismisses. ⚠ The completion callback runs on the animation tick
    /// (not during composition)——it only sets State (safe). Indefinite starts no animation (manual close).
    pub fn show(&self, data: SnackbarData) {
        // Take the duration first (data is moved into State right after)
        let duration_ms = data.duration.millis();
        let msg = data.message.clone();
        self.data.set(Some(data));
        // Cancel the old auto-dismiss animation (a new show replaces it——the old timer must not mis-close)
        crate::animation::cancel_animation(&self.progress);
        // ⚠ Reset the timing origin: the previous animation completion already wrote progress to 1.0——if not zeroed,
        // push_animatable_with_done's `peek == target` dedup returns directly
        // (without registering the done callback) → auto-dismiss breaks in the replace scenario (intermittently stuck).
        // set(0.0) value change → notify → triggers recomposition (harmless: data is already updated).
        self.progress.set(0.0);
        match duration_ms {
            Some(0) => {
                // Custom(0): dismiss immediately (0ms semantics = instant show, instant hide)
                self.dismiss();
            }
            Some(ms) if ms > 0 => {
                let host = self.clone();
                crate::animation::push_animatable_with_done(
                    self.progress.clone(),
                    1.0,
                    crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                        std::time::Duration::from_millis(ms),
                        crate::animation::interpolator::Linear::new(),
                    )),
                    move || {
                        // Guard against mis-close: dismiss only while the same snackbar is still shown (after a
                        // new show replaced it, data.message has changed). ⚠ peek snapshot (animation tick, not composition context)
                        if host.peek_snackbar_data().map(|d| d.message) == Some(msg) {
                            host.dismiss();
                        }
                    },
                );
            }
            _ => {} // Other than Indefinite / Custom(0) (None)——no auto-dismiss
        }
    }

    /// Manually hide (dismiss button / caller-initiated close)——also cancels the auto-dismiss animation
    pub fn dismiss(&self) {
        crate::animation::cancel_animation(&self.progress);
        self.progress.set(0.0); // Reset the timing origin (the next show starts from 0)
        self.data.set(None);
    }

    /// Whether currently showing
    pub fn is_showing(&self) -> bool {
        self.data.peek().is_some()
    }
}

impl Default for SnackbarHostState {
    fn default() -> Self {
        Self::new()
    }
}

/// Snackbar host——observes hostState and renders the snackbar with enter/exit animations
/// (fade + slide in from the bottom——Compose default `slideInVertically + fadeIn`).
///
/// Usually placed at the bottom of the page (bottom of the Scaffold content area or the bottom of an overlay). Non-modal——
/// it does not intercept interactions underneath (click-through).
///
/// ```rust
/// SnackbarHost::new(host.clone()).build(ctx);
/// ```
pub struct SnackbarHost {
    host_state: SnackbarHostState,
}

impl SnackbarHost {
    pub fn new(host_state: SnackbarHostState) -> Self {
        Self { host_state }
    }

    /// #[composable]: observes hostState——data changes trigger recomposition; renders the snackbar.
    /// Auto-dismiss is handled inside [`SnackbarHostState::show`] (push_animatable_with_done
    /// completion callback dismisses——no per-frame check needed).
    ///
    /// Layout: **no fill_max_size** (avoids a full-screen overlay intercepting every click
    /// below it in hit_test). Bottom positioning is done by the parent container——typically placed in [`crate::components::Scaffold::bottom_bar`]
    /// (winia's native bottom slot: occupies only the bar's own height and does not block content-area clicks), or into a
    /// bottom-aligned overlay container. The snackbar bar itself is `fill_max_width` → a full-width bar at the bottom.
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        // Observe the current data (registers a dependency——show/dismiss triggers recomposition)
        let data = self.host_state.current_snackbar_data();
        // AnimatedVisibility enter/exit——needs State<bool>:
        // the internally remembered visible stays in sync with data (show/dismiss → data changes → sync)
        let visible: State<bool> = ctx.remember(|| data.is_some());
        if visible.peek() != data.is_some() {
            visible.set(data.is_some());
        }
        // ⚠ display State: remembers "the snackbar to render now" (stable across recompositions).
        // Key——after dismiss, data becomes None, but AnimatedVisibility's content closure
        // still re-runs (winia restartable group Enters every frame); if we conditionally render the
        // composition-time `data` directly, the content vanishes immediately during exit. Here display keeps the old bar so it
        // stays visible during the exit animation (fade + slide); the next show overwrites it with new data.
        let display: State<Option<SnackbarData>> = ctx.remember(|| data.clone());
        if let Some(d) = &data {
            // show: update the displayed content
            display.set(Some(d.clone()));
        }
        let host = self.host_state.clone();
        crate::components::animated_visibility::AnimatedVisibility::new(visible)
            // M3 Snackbar: slides in from the bottom (Down = translation_y +off → 0, i.e. bottom-up)
            .enter(
                crate::components::animated_visibility::VisibilityTransition::fade_in(
                    crate::animation::TweenSpec::new(
                        std::time::Duration::from_millis(200),
                        crate::animation::interpolator::EaseOutCubic::new(),
                    ),
                )
                .with_slide(crate::components::animated_visibility::SlideDirection::Down),
            )
            // Exit: slides out downward + fades out (content is kept during the exit animation——
            // the old bar is rendered via display until AnimatedVisibility's removed reclaims it)
            .exit(
                crate::components::animated_visibility::VisibilityTransition::fade_out(
                    crate::animation::TweenSpec::new(
                        std::time::Duration::from_millis(150),
                        crate::animation::interpolator::EaseInCubic::new(),
                    ),
                )
                .with_slide(crate::components::animated_visibility::SlideDirection::Down),
            )
            .build(ctx, |ctx| {
                // Render display (keeps the old bar for the exit animation), not the composition-time data
                if let Some(data) = display.get() {
                    let host = host.clone();
                    Snackbar::new(data)
                        .on_dismiss(move || host.dismiss())
                        .build(ctx);
                }
            });
    }
}

/// Snackbar visual component (counterpart of Compose Material3 `Snackbar`)——
/// inverse_surface rounded bar + message + action/dismiss buttons.
pub struct Snackbar {
    data: SnackbarData,
    /// Dismiss callback (injected by the Host——triggered by the dismiss button)
    on_dismiss: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Snackbar {
    pub fn new(data: SnackbarData) -> Self {
        Self {
            data,
            on_dismiss: None,
        }
    }

    /// Injects the dismiss callback (used inside SnackbarHost——the dismiss button triggers hiding)
    pub(crate) fn on_dismiss(mut self, cb: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_dismiss = Some(Arc::new(cb));
        self
    }

    /// #[composable]: renders the snackbar appearance
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        let theme = WiniaTheme::colors();
        let bg = theme.inverse_surface;
        let fg = theme.inverse_on_surface;
        let accent = theme.inverse_primary;
        let data = self.data;
        let on_dismiss = self.on_dismiss;

        crate::layout::components::Row::new()
            .modifier(
                Modifier::new()
                    .fill_max_width()
                    .padding_horizontal(16.0)
                    .padding_vertical(10.0)
                    // `SnackbarTokens.ContainerShape` is `ShapeKeyTokens.CornerExtraSmall`, which
                    // `ShapeTokens.CornerExtraSmall` resolves to `RoundedCornerShape(4.0.dp)` — winia drew 8 dp.
                    .background(
                        bg,
                        Shape::RoundedRect {
                            corner_radius: SNACKBAR_CORNER_RADIUS,
                        },
                    )
                    // `Snackbar.kt:117` gives its Surface `shadowElevation = SnackbarTokens.ContainerElevation`,
                    // i.e. `ElevationTokens.Level3` = 6 dp; winia drew no shadow at all.
                    .shadow(
                        SNACKBAR_SHADOW_ELEVATION,
                        Shape::RoundedRect {
                            corner_radius: SNACKBAR_CORNER_RADIUS,
                        },
                        false,
                        Color::from_argb(40, 0, 0, 0),
                    ),
            )
            .spacing(8.0)
            .build(ctx, |ctx| {
                // message (flexible weight placeholder——action/dismiss right-aligned)
                //
                // Accessibility: the MESSAGE is the live region, not the whole bar. A snackbar is the
                // textbook live region — it appears without the user doing anything, and being noticed is
                // its entire purpose — and `Polite` because it is information rather than an alarm: the
                // reader finishes what it is saying first (Compose declares `LiveRegionMode.Polite` on
                // its Snackbar for the same reason).
                //
                // Measured, and it is why the mode is here rather than on the Row: claiming the Row's
                // subtree absorbed the ACTION BUTTON, so a screen reader could hear the message but had
                // no element left to invoke "Undo" on — the announced name even read "文件已保存 撤销" ("file saved, undo").
                // On the message alone, the announcement is exactly the message and the action stays its
                // own reachable element.
                crate::components::Text::new(data.message.as_str())
                    .font_size(14.0)
                    .color(fg)
                    .modifier(
                        Modifier::new().layout_weight(1.0).semantics(
                            crate::semantics::SemanticsConfig::new()
                                .live_region(crate::semantics::LiveRegionMode::Polite),
                        ),
                    )
                    .build(ctx);
                // Action button (M3: inversePrimary-colored text)
                if let Some(action_label) = &data.action_label {
                    let cb = data.on_action.clone();
                    let label = action_label.clone();
                    crate::components::Button::text()
                        .on_click(move || {
                            if let Some(cb) = &cb {
                                (cb)();
                            }
                        })
                        .build(ctx, |ctx| {
                            crate::components::Text::new(label.as_str())
                                .font_size(14.0)
                                .color(accent)
                                .build(ctx);
                        });
                }
                // Dismiss button (×)——needs the host reference (injected by the Host)
                if data.with_dismiss_action
                    && let Some(on_dismiss) = &on_dismiss
                {
                    let cb = on_dismiss.clone();
                    crate::components::Button::text()
                        .on_click(move || (cb)())
                        .build(ctx, |ctx| {
                            crate::components::Text::new("✕")
                                .font_size(14.0)
                                .color(fg)
                                .build(ctx);
                        });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HostState: show/current/dismiss state machine + override semantics
    #[test]
    fn host_state_show_dismiss_and_override() {
        let host = SnackbarHostState::new();
        assert!(!host.is_showing());
        assert!(host.current_snackbar_data().is_none());

        host.show(SnackbarData::new("msg1"));
        assert!(host.is_showing());
        assert_eq!(host.current_snackbar_data().unwrap().message, "msg1");

        // Override: a new show replaces the current one
        host.show(SnackbarData::new("msg2").duration(SnackbarDuration::Long));
        assert_eq!(host.current_snackbar_data().unwrap().message, "msg2");
        assert_eq!(
            host.current_snackbar_data().unwrap().duration,
            SnackbarDuration::Long
        );

        host.dismiss();
        assert!(!host.is_showing());
        assert!(host.current_snackbar_data().is_none());
    }

    /// SnackbarData: builder + PartialEq (on_action excluded from equality)
    #[test]
    fn snackbar_data_builder_and_eq() {
        let d1 = SnackbarData::new("hello")
            .action("undo", || {})
            .duration(SnackbarDuration::Long)
            .with_dismiss_action();
        assert_eq!(d1.message, "hello");
        assert_eq!(d1.action_label.as_deref(), Some("undo"));
        assert_eq!(d1.duration, SnackbarDuration::Long);
        assert!(d1.with_dismiss_action);

        // Same message/action/duration/dismiss → equal (the on_action callback is excluded)
        let d2 = SnackbarData::new("hello")
            .action("undo", || {})
            .duration(SnackbarDuration::Long)
            .with_dismiss_action();
        assert_eq!(d1, d2);

        // Different message → not equal
        let d3 = SnackbarData::new("world");
        assert_ne!(d1, d3);
    }

    /// duration → milliseconds mapping
    #[test]
    fn snackbar_duration_millis() {
        assert_eq!(SnackbarDuration::Short.millis(), Some(4000));
        assert_eq!(SnackbarDuration::Long.millis(), Some(10000));
        assert_eq!(SnackbarDuration::Indefinite.millis(), None);
    }

    /// SnackbarHost composition-time rendering: after show the tree contains message + action; gone after dismiss
    #[test]
    fn snackbar_host_renders_and_hides() {
        use crate::runtime::composer::Composer;
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let host = SnackbarHostState::new();
        let mut composer = Composer::new();
        let mut build = |composer: &mut Composer| {
            composer.compose(|ctx| {
                SnackbarHost::new(host.clone()).build(ctx);
            });
            composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
        };
        let texts = |composer: &mut Composer| -> Vec<String> {
            let Some(root) = composer.layout_root_idx() else {
                return Vec::new();
            };
            let nodes = composer.arena_nodes();
            let mut out = Vec::new();
            // Reuses nav's collect approach——walk the node modifiers directly
            fn collect(
                nodes: &[crate::layout::node::LayoutNode],
                idx: usize,
                out: &mut Vec<String>,
            ) {
                let node = &nodes[idx];
                for el in node.modifier.elements() {
                    if let crate::modifier::ModifierElement::TextContent { content, .. } = el {
                        out.push(content.clone());
                    }
                }
                for &c in &node.children {
                    collect(nodes, c, out);
                }
            }
            collect(nodes, root, &mut out);
            out
        };

        // Initially: no snackbar
        build(&mut composer);
        assert!(texts(&mut composer).is_empty(), "初始不应渲染 snackbar");

        // show: renders message + action
        host.show(SnackbarData::new("hello").action("undo", || {}));
        build(&mut composer);
        let t = texts(&mut composer);
        assert!(
            t.iter().any(|x| x.contains("hello")),
            "应渲染 message: {t:?}"
        );
        assert!(t.iter().any(|x| x.contains("undo")), "应渲染 action: {t:?}");

        // dismiss: the host plays the exit, then disappears. Removal waits for EVERY channel of the
        // transition (Compose drops the content only after all of the exit animations have finished), so
        // frames have to advance — the old assertion happened to hold because the enter had never run
        // either and the single clock still read its initial value.
        host.dismiss();
        for _ in 0..60 {
            build(&mut composer);
            crate::animation::update_animations();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        build(&mut composer);
        let t = texts(&mut composer);
        assert!(
            !t.iter().any(|x| x.contains("hello")),
            "after the exit finished it disappears: {t:?}"
        );
    }

    /// Auto-dismiss: show starts the duration animation → update_animations advances it →
    /// dismiss on completion (real clock + short duration)
    #[test]
    fn host_state_auto_dismiss_after_duration() {
        use std::time::Duration;
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let host = SnackbarHostState::new();

        // Short duration (100ms)——auto-dismisses after the animation completes
        host.show(SnackbarData::new("auto").duration(SnackbarDuration::Custom(100)));
        assert!(host.is_showing(), "show 后应立即显示");

        // Advance the animation (real clock: sleep past the animation duration + update)
        std::thread::sleep(Duration::from_millis(250));
        crate::animation::update_animations();
        assert!(!host.is_showing(), "时长到应自动 dismiss");
        assert!(host.current_snackbar_data().is_none());
    }

    /// Indefinite does not auto-dismiss (manual dismiss required)
    #[test]
    fn host_state_indefinite_does_not_auto_dismiss() {
        use std::time::Duration;
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let host = SnackbarHostState::new();
        host.show(SnackbarData::new("sticky").duration(SnackbarDuration::Indefinite));
        assert!(host.is_showing());
        std::thread::sleep(Duration::from_millis(250));
        crate::animation::update_animations();
        assert!(host.is_showing(), "Indefinite 不应自动消失");
        host.dismiss();
        assert!(!host.is_showing());
    }

    /// Consecutive show override: a new show cancels the old animation → only the last item's timer stays effective
    #[test]
    fn host_state_override_rearms_timer() {
        use std::time::Duration;
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let host = SnackbarHostState::new();
        // 3 consecutive shows (simulating the demo's override button)
        for i in 0..3 {
            host.show(
                SnackbarData::new(format!("消息 #{i}")).duration(SnackbarDuration::Custom(200)),
            );
        }
        assert_eq!(host.current_snackbar_data().unwrap().message, "消息 #2");
        // Advance past 200ms——the last item should dismiss
        std::thread::sleep(Duration::from_millis(400));
        crate::animation::update_animations();
        assert!(
            !host.is_showing(),
            "覆盖后最后一条 200ms 后应自动消失（实际: {:?}）",
            host.current_snackbar_data()
        );
    }

    /// ⚠ Content is kept during the exit animation (the core of the display approach——fixed in round 3).
    /// Flow: show → advance the enter animation (progress 0→1) → dismiss →
    /// assert the content is still present during the exit animation (display keeps the old bar) → advance exit → assert removal.
    ///
    /// Note: the enter animation must first be advanced to progress≈1, otherwise at dismiss time progress≈0
    /// triggers removed reclaiming immediately, never reaching the "kept during exit animation" path (exactly the
    /// gap `snackbar_host_renders_and_hides` did not cover).
    #[test]
    fn snackbar_host_keeps_content_during_exit_animation() {
        use crate::runtime::composer::Composer;
        use std::time::Duration;
        let _g = crate::animation::tests::TEST_SERIAL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let host = SnackbarHostState::new();
        let mut composer = Composer::new();
        let mut build = |composer: &mut Composer| {
            composer.compose(|ctx| {
                SnackbarHost::new(host.clone()).build(ctx);
            });
            composer.layout(crate::layout::Constraints::new(0.0, 400.0, 0.0, 400.0));
        };
        let has_msg = |composer: &mut Composer| -> bool {
            let Some(root) = composer.layout_root_idx() else {
                return false;
            };
            let nodes = composer.arena_nodes();
            fn collect(
                nodes: &[crate::layout::node::LayoutNode],
                idx: usize,
                out: &mut Vec<String>,
            ) {
                let node = &nodes[idx];
                for el in node.modifier.elements() {
                    if let crate::modifier::ModifierElement::TextContent { content, .. } = el {
                        out.push(content.clone());
                    }
                }
                for &c in &node.children {
                    collect(nodes, c, out);
                }
            }
            let mut out = Vec::new();
            collect(nodes, root, &mut out);
            out.iter().any(|x| x.contains("exit-test"))
        };
        // Advance the animation (real clock): update + sleep per frame, simulating event-loop driving
        let mut advance = |composer: &mut Composer, ms: u64| {
            let steps = 8;
            for _ in 0..steps {
                crate::animation::update_animations();
                std::thread::sleep(Duration::from_millis(ms / steps as u64));
                build(composer);
            }
        };

        // show (Indefinite——avoids auto-dismiss interference) + render
        host.show(SnackbarData::new("exit-test").duration(SnackbarDuration::Indefinite));
        build(&mut composer);
        assert!(has_msg(&mut composer), "show 后应渲染");

        // Advance the enter animation to progress≈1 (200ms enter)
        advance(&mut composer, 250);
        assert!(has_msg(&mut composer), "enter 完成后仍显示");

        // dismiss: during the exit animation——display keeps the old bar, the content should still be present
        host.dismiss();
        advance(&mut composer, 50); // exit animation just started (150ms exit)
        assert!(
            has_msg(&mut composer),
            "dismiss 后退出动画初期内容应保留（display 方案）"
        );

        // Advance the exit animation to completion (>150ms) → removed → content removed
        advance(&mut composer, 200);
        build(&mut composer);
        assert!(!has_msg(&mut composer), "退出动画完成后内容应移除");
    }
}
