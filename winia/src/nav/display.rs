use super::decorator::{NavEntryDecorator, wrap_entry};
use super::key::{DRAINING_SCOPE, NAV_BACK_STACK_SCOPE, RESULT_EVENT_BUS_SCOPE, next_nav_host_id};
use super::*;

// ═══════════════════════════════════════════════════════════
// NavTransition — navigation slide transition (mirrors Nav3 transitionSpec's push/pop animation)
// ═══════════════════════════════════════════════════════════

/// Enter transition (mirrors Compose `EnterTransition`; only the common combos are enumerated — same-side Slide+Fade,
/// other Compose `+` combos require additional variants).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavEnter {
    /// EnterTransition.None — the new page appears immediately with no animation (rendered statically during the transition)
    None,
    /// fadeIn()
    FadeIn,
    /// slideInHorizontally(initialOffsetX)
    SlideIn { initial_offset_x: SlideOffset },
    /// slideInHorizontally(initialOffsetX) + fadeIn() (Compose combines them with `+`)
    SlideAndFadeIn { initial_offset_x: SlideOffset },
    /// scaleIn(initialScale) — scales up from the initial scale to 1.0 (around the center;
    /// mirrors Compose `scaleIn(initialScale = 0.9f)`)
    ScaleIn { initial_scale: f32 },
}

/// Exit transition (mirrors Compose `ExitTransition`; same-side combo limits as [`NavEnter`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavExit {
    /// ExitTransition.None — the old page is **kept as-is** until the transition ends (Compose semantics
    /// "keeps the content unchanged until the end of the transition", **not**
    /// an instant disappearance; the common pairing `{ enter: FadeIn, exit: None }` = the new page fades in over the static old page)
    None,
    /// fadeOut()
    FadeOut,
    /// slideOutHorizontally(targetOffsetX)
    SlideOut { target_offset_x: SlideOffset },
    /// slideOutHorizontally(targetOffsetX) + fadeOut()
    SlideAndFadeOut { target_offset_x: SlideOffset },
    /// scaleOut(targetScale) — scales down from 1.0 to the target scale (around the center;
    /// mirrors Compose `scaleOut(targetScale = 0.9f)`)
    ScaleOut { target_scale: f32 },
}

/// Transition spec (mirrors the `ContentTransform` returned by Nav3 `transitionSpec` =
/// `enterTransition togetherWith exitTransition`). Includes custom duration/easing curve
/// (mirroring each primitive's animationSpec parameter).
///
/// `PartialEq` is hand-implemented: the interpolator is `Arc<dyn Interpolator>` (no PartialEq) —
/// equality compares enter/exit/duration + a curve sampling fingerprint (same curve, same params → same samples;
/// the Debug string is not compared — fragile and allocating).
#[derive(Clone, Debug)]
pub struct NavTransitionSpec {
    pub enter: NavEnter,
    pub exit: NavExit,
    /// Transition duration (default 300ms — Nav3 defaults to tween(700); winia uses a faster pace)
    pub duration: std::time::Duration,
    /// Easing curve, default `EaseOutCubic` (fast out, slow in).
    ///
    /// It is deliberately NOT `EaseInOutCubic`: a scene swap is a CROSS-FADE (the entering layer's alpha
    /// is `1 - p`, the leaving layer's `p`), and an ease-in-out curve keeps the entering layer nearly
    /// invisible for the first part of the transition, so the swap reads as "nothing happens, then it
    /// rushes in". Winia's own `EaseInOutCubic` table evaluated at those progress points gives
    /// 0.0002 / 0.0102 / 0.0409 / 0.1038 / 0.2223 / 0.4321 / 0.6816 — below 10 % opacity for the first 29 %
    /// of the duration — while the incoming screen's shared hero is already well into its flight.
    /// `EaseOutCubic` is also the same family as Compose's default tween easing (FastOutSlowIn).
    ///
    /// CAVEAT, recorded rather than hidden: the same curve drives POSITION for the Slide*/Scale*
    /// primitives, where fast-out means the leaving layer covers ~49 % of its travel in the first 20 % of
    /// the duration and then crawls. Compose splits these — `fadeIn`/`fadeOut` default to a tween,
    /// `slideInHorizontally`/`scaleIn` default to a spring — and winia has one spec for all primitives.
    /// Splitting them is open work, not a decision made here.
    ///
    /// Any `Interpolator` can be injected; see the `winia::animation::interpolator` module's
    /// 29 built-in curves: EaseIn/Out/InOut × Sine/Quad/Cubic/Quart/Quint/Expo/
    /// Circ/Back/Elastic/Bounce + Linear
    pub interpolator: std::sync::Arc<dyn crate::animation::interpolator::Interpolator>,
}

impl PartialEq for NavTransitionSpec {
    fn eq(&self, other: &Self) -> bool {
        self.enter == other.enter
            && self.exit == other.exit
            && self.duration == other.duration
            // Curve sampling fingerprint: asymmetric five-point (0/0.25/0.5/0.75/1) interpolation comparison.
            // ⚠ A symmetric three-point (0/0.5/1) sample cannot distinguish — among EaseInOutSine/Quad/Cubic/
            // Quart/Quint/Expo/Circ the midpoint is 0.5 and endpoints clamp to (0,1), so three
            // samples are identical. Five points (including the asymmetric 0.25/0.75 positions) distinguish the vast
            // majority of built-in curves; extreme custom curves may still collide — PartialEq is used for spec snapshot
            // decisions; a collision only means a transition spec change is ignored (conservative scenario).
            // No allocation, deterministic.
            && self.interpolator.interpolate(0.0) == other.interpolator.interpolate(0.0)
            && self.interpolator.interpolate(0.25) == other.interpolator.interpolate(0.25)
            && self.interpolator.interpolate(0.5) == other.interpolator.interpolate(0.5)
            && self.interpolator.interpolate(0.75) == other.interpolator.interpolate(0.75)
            && self.interpolator.interpolate(1.0) == other.interpolator.interpolate(1.0)
    }
}

impl NavTransitionSpec {
    /// Builds a pair of transitions (mirrors ContentTransform's field construction)
    pub fn new(enter: NavEnter, exit: NavExit) -> Self {
        Self {
            enter,
            exit,
            duration: std::time::Duration::from_millis(300),
            // Fast-out easing, not ease-in-out. A scene swap is a CROSS-FADE: the entering layer's
            // opacity is `1 - p` and the leaving layer's is `p`, so an ease-in-out curve keeps the entering
            // layer nearly invisible for the first part of the transition and the swap reads as "nothing
            // happens, then it rushes in". Winia's own `EaseInOutCubic` table at those progress points:
            // 0.0002 / 0.0102 / 0.0409 / 0.1038 / 0.2223 / 0.4321 / 0.6816 — below 10 % for the first 29 %
            // of the duration — which is why the incoming screen looked absent while the shared hero was
            // already well into its flight. EaseOutCubic is also closer to Compose, whose default tween
            // easing is FastOutSlowIn.
            interpolator: std::sync::Arc::new(crate::animation::interpolator::EaseOutCubic::new()),
        }
    }

    /// Nav3 NavDisplay default transition: fadeIn togetherWith fadeOut (Nav3 uses
    /// tween(700) — winia defaults to 300ms)
    pub fn fade() -> Self {
        Self::new(NavEnter::FadeIn, NavExit::FadeOut)
    }

    /// No transition (EnterTransition.None togetherWith ExitTransition.None — instant switch)
    pub fn none() -> Self {
        Self::new(NavEnter::None, NavExit::None)
    }

    /// Custom duration (mirrors animationSpec.durationMillis)
    pub fn duration(mut self, d: std::time::Duration) -> Self {
        self.duration = d;
        self
    }

    /// Custom easing curve (mirrors animationSpec.easing — any built-in interpolator of the animation system:
    /// `EaseInOutCubic`/`EaseOutCubic`/`EaseInCubic`/`Linear`/`EaseOutBack` etc.)
    pub fn easing(
        mut self,
        f: std::sync::Arc<dyn crate::animation::interpolator::Interpolator>,
    ) -> Self {
        self.interpolator = f;
        self
    }

    /// Android classic parallax slide (the Activity/Fragment platform transition shape) — returns a (push, pop)
    /// pair: push = full-width enter from the right togetherWith a left 30% parallax slide-out+fade; pop = a left 30% parallax
    /// slide-in togetherWith a full-width exit to the right. (The Nav3 official docs example is full-width symmetric with no fade —
    /// this preset uses the platform shape; parallax+fade reads closer to native navigation)
    pub fn horizontal_slide() -> (Self, Self) {
        (
            Self::new(
                NavEnter::SlideIn {
                    initial_offset_x: SlideOffset::Fraction(1.0),
                },
                NavExit::SlideAndFadeOut {
                    target_offset_x: SlideOffset::Fraction(-0.3),
                },
            ),
            Self::new(
                NavEnter::SlideIn {
                    initial_offset_x: SlideOffset::Fraction(-0.3),
                },
                NavExit::SlideOut {
                    target_offset_x: SlideOffset::Fraction(1.0),
                },
            ),
        )
    }

    /// M3 shared-axis (a 30 logical px opposing small offset + fade in/out) — returns a (push, pop) pair
    pub fn shared_axis() -> (Self, Self) {
        (
            Self::new(
                NavEnter::SlideAndFadeIn {
                    initial_offset_x: SlideOffset::Fixed(30.0),
                },
                NavExit::SlideAndFadeOut {
                    target_offset_x: SlideOffset::Fixed(-30.0),
                },
            ),
            Self::new(
                NavEnter::SlideAndFadeIn {
                    initial_offset_x: SlideOffset::Fixed(-30.0),
                },
                NavExit::SlideAndFadeOut {
                    target_offset_x: SlideOffset::Fixed(30.0),
                },
            ),
        )
    }

    /// Both enter/exit are None (instant switch)
    fn is_instant(&self) -> bool {
        self.enter == NavEnter::None && self.exit == NavExit::None
    }
}

/// Navigation transition state machine — renders the old page (previous) and the new page (current) at the same time for a directional transition.
///
/// Mirrors Nav3 `transitionSpec / popTransitionSpec` (the AnimatedContent dual-content transition):
/// the spec ([`NavTransitionSpec`]) is supplied by the caller via `NavDisplay::transition_spec` /
/// `pop_transition_spec`; the enter/exit primitives apply to the new/old page respectively —
/// - **push** uses `transition_spec` (e.g. `SlideIn(full width) togetherWith SlideAndFadeOut(-30%)`)
/// - **pop** uses `pop_transition_spec` (a pair with the opposite direction)
///
/// Implementation (winia's animation philosophy — zero recomposition, render-time peek):
/// - `progress` runs the 1→0 transition (driven by push_animatable)
/// - At render time, translate/alpha are computed from progress per the enter/exit primitives (graphics_layer
///   closure peek — no dependency registration)
/// - Completion detection (progress≈0) → previous is cleared (old page removed)
///
/// Duration and easing are NOT hardcoded any more: `NavTransitionSpec { duration, interpolator }` carries
/// them (default 300 ms + `EaseOutCubic`, see that field's doc), and the spec is snapshotted when a
/// transition starts. See docs/navigation3.md for the Compose comparison.
#[derive(Clone)]
struct NavTransition<K: NavKey> {
    /// The current scene's scene key (mirrors Nav3 AnimatedSceneKey — the driving identity of the transition)
    current_key: State<u64>,
    /// The old scene during the transition (cleared once the animation finishes; holds the old scene object directly — it renders "the previous
    /// frame" itself, so strategy-chain switches / off-stack entries also render correctly, mirroring Nav3 sceneMap)
    previous: State<Option<SceneHolder<K>>>,
    /// push=true (the new page enters from the right while the old page exits to the left) / pop=false (the reverse)
    forward: State<bool>,
    /// Transition progress (1→0: 1 = old page fully visible, 0 = new page fully visible / no transition)
    progress: State<f32>,
    /// Spec snapshot frozen at transition start (mirrors Nav3 evaluating transitionSpec when the transition starts —
    /// mid-flight config changes do not affect the running transition; cleared on completion). Backchannel: the snapshot is only
    /// read/written at the transition start/finish instants; no subscriber needs notifying (progress's animation notification already drives frames).
    active_spec: crate::runtime::state::Backchannel<Option<NavTransitionSpec>>,
    /// Gesture-driven pop preview: the scene that would be revealed and the scene leaving it.
    /// Present only between `begin_predictive_pop` and completion/cancellation; while set, the
    /// build renders these two scenes and skips `detect` so the normal clock cannot fight the
    /// gesture. The back stack stays untouched until the gesture completes.
    predictive: crate::runtime::state::State<Option<PredictivePop<K>>>,
    /// True only between `cancel_predictive` and the spring-back settling; a fresh gesture starts
    /// at progress 1 with no animation and must not be mistaken for a settled cancellation.
    predictive_cancelled: std::rc::Rc<std::cell::Cell<bool>>,
    /// True while the post-release tween runs; the preview stays until it reaches 0.
    predictive_completing: std::rc::Rc<std::cell::Cell<bool>>,
    /// Bumped by the motion's completion callback. The progress value itself is a backchannel, so
    /// without this wake-up the build that clears the preview (and its input blocker) would never
    /// run after the tween lands.
    transition_tick: crate::runtime::state::State<u64>,
    /// This display's identity, used to namespace the scenes it publishes (`layer_scene_id`).
    ///
    /// Remembered in `init`, which runs OUTSIDE the per-scene `ctx.key(scene_holder.key, …)` group: the
    /// scene key is part of a remember slot's base, so allocating it inside `render` gave a NEW id per
    /// navigation (one registry entry per navigation, and every published tag re-created). It is stable
    /// across navigations here; it is still a composition-slot identity rather than a process-unique
    /// instance id, which is all the registry needs (two displays at different slots differ).
    host_id: u64,
}

/// Scene handle (scene key + scene object). PartialEq compares by key (same key = same-content scene —
/// the scene key already encodes the scene type and content identity).
#[derive(Clone)]
struct SceneHolder<K: NavKey> {
    key: u64,
    scene: std::sync::Arc<dyn Scene<K>>,
}

/// Scenes captured when a predictive pop starts: the stack is not touched until the gesture commits.
#[derive(Clone, PartialEq)]
struct PredictivePop<K: NavKey> {
    incoming: SceneHolder<K>,
    outgoing: SceneHolder<K>,
}

impl<K: NavKey> PartialEq for SceneHolder<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl<K: NavKey> NavTransition<K> {
    /// Creates (on the first frame, current = the initial scene)
    fn init(ctx: &mut ComposeCtx, initial_key: u64) -> Self {
        Self {
            // `remember` returns the `State` itself — these slots hold the values, not a `State`
            // wrapping another `State`. `host_id` below still needs `.get()`, but for the other
            // reason: its field is a plain `u64`, so the handle has to be unwrapped once.
            current_key: ctx.remember(move || initial_key),
            previous: ctx.remember(|| None),
            forward: ctx.remember(|| true),
            // Initial value 0 = no transition (the render layer uses this to decide a settled idle; on navigation, detect resets it to 1.0)
            progress: ctx.remember(|| 0.0),
            active_spec: ctx.remember_backchannel(|| None),
            predictive: ctx.remember(|| None),
            predictive_cancelled: ctx
                .remember(|| std::rc::Rc::new(std::cell::Cell::new(false)))
                .get(),
            predictive_completing: ctx
                .remember(|| std::rc::Rc::new(std::cell::Cell::new(false)))
                .get(),
            transition_tick: ctx.remember(|| 0u64),
            host_id: ctx.remember(next_nav_host_id).get(),
        }
    }

    /// The previous transition's scene (None = no transition in progress)
    fn previous_scene(&self) -> Option<SceneHolder<K>> {
        self.previous.peek().clone()
    }

    /// Start a gesture-driven pop preview. The stack is untouched; `progress` becomes gesture-driven
    /// (1 = the leaving scene fully visible, 0 = the incoming scene settled).
    fn begin_predictive_pop(
        &self,
        incoming: SceneHolder<K>,
        outgoing: SceneHolder<K>,
        spec: NavTransitionSpec,
        progress: f32,
    ) {
        crate::animation::cancel_animation(&self.progress);
        self.predictive_cancelled.set(false);
        self.predictive_completing.set(false);
        self.predictive.set(Some(PredictivePop {
            incoming: incoming.clone(),
            outgoing: outgoing.clone(),
        }));
        self.previous.set(Some(outgoing));
        self.finish_predictive_setup(incoming, spec, progress);
    }

    fn finish_predictive_setup(
        &self,
        incoming: SceneHolder<K>,
        spec: NavTransitionSpec,
        progress: f32,
    ) {
        self.current_key.set(incoming.key);
        self.forward.set(false);
        self.active_spec.set(Some(spec));
        self.progress
            .as_raw()
            .set_backchannel((1.0 - progress).clamp(0.0, 1.0));
    }

    /// Apply one gesture frame; only the latest sampled progress matters.
    fn update_predictive(&self, progress: f32) {
        if self.predictive.peek().is_some() {
            self.progress
                .as_raw()
                .set_backchannel((1.0 - progress).clamp(0.0, 1.0));
        }
    }

    /// The gesture committed: the caller has popped the stack, and the remaining transition is
    /// finished by a short tween from the hand-off progress to 0. The preview stays up until that
    /// tween completes, so releasing mid-gesture does not snap to the destination.
    fn complete_predictive(&self) {
        if self.predictive.peek().is_none() {
            return;
        }
        self.predictive_cancelled.set(false);
        self.predictive_completing.set(true);
        let progress = self.progress.peek().clamp(0.0, 1.0);
        if progress <= 0.001 {
            self.finish_completed_predictive();
            return;
        }
        crate::animation::cancel_animation(&self.progress);
        let Some(spec) = self.active_spec.peek() else {
            self.finish_completed_predictive();
            return;
        };
        // Only the remaining distance is animated: a gesture released at 80% should settle quickly.
        let duration = spec
            .duration
            .mul_f32(progress)
            .max(std::time::Duration::from_millis(1));
        let tick = self.transition_tick.clone();
        crate::animation::push_animatable_with_done(
            self.progress.clone(),
            0.0,
            crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                duration,
                spec.interpolator.clone(),
            )),
            move || tick.set(tick.peek().wrapping_add(1)),
        );
    }

    /// Drop the preview once the post-release tween has settled at 0.
    fn finish_completed_predictive(&self) {
        if self.predictive.peek().is_none() || !self.predictive_completing.get() {
            return;
        }
        // The completion callback can run while the motion is still registered for the frame; the
        // value is what matters. Keeping the preview here would also keep its input blocker up.
        if self.progress.peek() > 0.001 {
            return;
        }
        self.predictive.set(None);
        self.previous.set(None);
        self.active_spec.set(None);
        self.predictive_completing.set(false);
    }

    /// The gesture was abandoned: spring the leaving scene back to fully visible, then drop the
    /// preview once the animation settles (checked at the start of each build).
    fn cancel_predictive(&self) {
        if self.predictive.peek().is_none() {
            return;
        }
        self.predictive_cancelled.set(true);
        let Some(spec) = self.active_spec.peek() else {
            return;
        };
        let tick = self.transition_tick.clone();
        crate::animation::push_animatable_with_done(
            self.progress.clone(),
            1.0,
            crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                spec.duration,
                spec.interpolator.clone(),
            )),
            move || tick.set(tick.peek().wrapping_add(1)),
        );
    }

    /// Clear a cancelled preview once its spring-back reached the leaving scene.
    fn finish_cancelled_predictive(&self) {
        if self.predictive.peek().is_none() || !self.predictive_cancelled.get() {
            return;
        }
        if self.progress.peek() > 0.999 {
            self.predictive.set(None);
            self.previous.set(None);
            self.active_spec.set(None);
        }
    }

    /// Detects navigation changes and starts transitions (called every frame — a scene key change means a navigation).
    /// `prev_frame` = the scene object rendered on the previous frame (the leaving layer holds it directly — strategy-chain switches / off-stack
    /// entries also render correctly, mirroring Nav3 sceneMap's scene cache); `None` = first frame.
    /// **entries unchanged (only the scene shape/strategy changed) → instant switch**: rendering both layers with the same contentKey
    /// would collide in the non-macro node key space (dup-key), and an instant switch on a shape change matches platform convention.
    /// The spec is frozen into a snapshot when the transition starts (mirroring when Nav3 evaluates transitionSpec) —
    /// mid-flight config changes do not affect the running transition.
    fn detect(
        &self,
        target: &SceneHolder<K>,
        forward: bool,
        spec: &NavTransitionSpec,
        prev_frame: Option<SceneHolder<K>>,
    ) {
        // Progress advance (animation-driven — update_animations every frame)
        let _p = self.progress.get();
        // Whether entries changed: unchanged (only the scene shape/strategy changed) → instant switch
        let entries_changed = prev_frame
            .as_ref()
            .map(|p| !same_entry_ids(p.scene.entries(), target.scene.entries()))
            .unwrap_or(false);
        let instant = spec.is_instant() || !entries_changed;
        if target.key != self.current_key.peek() {
            if instant || prev_frame.is_none() {
                // Instant switch (None togetherWith None / shape change / first frame): no animation,
                // no old page — clear the in-progress transition (prevents an off-stack ghost page being rendered after switching back
                // to the animated spec) and orphan animations
                crate::animation::cancel_animation(&self.progress);
                self.progress.as_raw().set_backchannel(0.0);
                self.active_spec.set(None);
                self.previous.set(None);
            } else {
                // The old scene unconditionally enters the transition — with exit==None the old scene is kept as-is until the transition ends
                // (mirrors ExitTransition.None "keeps the content unchanged").
                // Snapshots the previous frame's scene object directly (Arc-held — a popped entry also renders its real
                // content, mirroring Nav3 sceneMap's scene cache)
                self.previous.set(Some(SceneHolder {
                    key: self.current_key.peek(),
                    scene: std::sync::Arc::clone(&prev_frame.as_ref().unwrap().scene),
                }));
                self.forward.set(forward);
                self.active_spec.set(Some(spec.clone()));
                // Reset the progress start to 1.0 (old page fully visible) — the previous animation ended with progress at 0,
                // without the reset push_animatable sees peek==target(0), skips directly, and the animation never starts.
                //
                // When navigating again mid-transition (including a reverse redirect) the roles swap: this frame's current (visibility `1 - p`) becomes
                // previous (visibility `p'`), and both naive approaches are wrong —
                //  - keep p: each scene's visibility jumps by `|1 - 2p|` within one frame (measured 0.7732 → 0.2134 and
                //    0.2268 → 0.7866; a jump of 0.546 at p = 0.227);
                //  - reset to 1.0: this frame renders the old page fully visible, then the next frame's running clock pulls it back to a mid-flight value, flashing for a frame.
                // The correct start is `1 - p` with the clock **restarted** (the old clock's phase belongs to the previous transition), keeping both layers' visibility continuous.
                // When navigating again mid-transition (including a reverse redirect) the roles swap: this frame's current (visibility `1 - p`) becomes
                // previous (visibility `p'`), and both naive approaches are wrong —
                //  - keep p: each scene's visibility jumps by `|1 - 2p|` within one frame (measured with the stable scene key:
                //    0.770 → 0.216, a jump of 0.554);
                //  - reset to 1.0: this frame renders the old page fully visible, then the next frame's running clock pulls it back to a mid-flight value, flashing for a frame.
                // The correct start is `1 - p` with the clock **restarted** (the old clock's phase belongs to the previous transition), keeping both layers' visibility continuous.
                if crate::animation::has_animation_for_state(self.progress.state_id()) {
                    let p = self.progress.peek().clamp(0.0, 1.0);
                    crate::animation::cancel_animation(&self.progress);
                    self.progress.as_raw().set_backchannel(1.0 - p);
                } else {
                    self.progress.as_raw().set_backchannel(1.0);
                }
                // Transition animation: 1→0 (using the spec's duration/easing curve — custom duration/easing)
                push_animatable(
                    self.progress.clone(),
                    0.0,
                    crate::animation::AnimationSpec::Tween(crate::animation::TweenSpec::new(
                        spec.duration,
                        spec.interpolator.clone(),
                    )),
                );
            }
            self.current_key.set(target.key);
        }
        // Completion check: transition ended → remove the old page, clear the spec snapshot
        if self.previous.peek().is_some() && self.progress.peek() < 0.001 {
            self.previous.set(None);
            self.active_spec.set(None);
        }
    }

    /// Renders the two-scene transition (computing each layer per the enter/exit primitives of the spec snapshot — mirrors Compose
    /// AnimatedContent's ContentTransform: the enter primitive applies to the new scene and the exit primitive
    /// to the old scene; with `exit == None` the old scene renders statically until the transition ends).
    ///
    /// Layer order mirrors Nav3's directional z order ("z-index increases during navigate and
    /// decreases during pop", androidx NavDisplay.android.kt): on push the new scene is on top, on
    /// pop the old scene is on top. (Nav3's ContentTransform.targetContentZIndex user override is
    /// currently ignored by androidx; winia does not support it either — the directional z order is the only rule.)
    ///
    /// During the transition a full-size click-blocking layer is rendered: winia hit testing does not account for graphics_layer translation
    /// (the layout hit box stays in place), so buttons in a sliding scene can be mis-tapped mid-transition (e.g. rapid back taps clearing the stack).
    /// The translation baseline = the container width (reported by `on_size_changed`, mirroring Compose onSizeChanged).
    fn render(
        &self,
        ctx: &mut ComposeCtx,
        previous_scene: Option<&dyn Scene<K>>,
        current_scene: &dyn Scene<K>,
        render_entry: &dyn Fn(&mut ComposeCtx, &NavEntry<K>, bool),
        spec: &NavTransitionSpec,
    ) {
        // This display's identity, for namespacing the scenes it publishes (see `layer_scene_id`): the
        // registry behind scene tags is shared and keyed by id alone, so two displays rendering the same
        // route must not publish the same id. Allocated once in `init` (outside the scene-keyed group, which
        // would otherwise hand out a new id on every navigation).
        let host_id = self.host_id;
        // Transition spec: prefer the snapshot frozen at start; when no transition is running, use the current config
        // (there previous is None and every formula settles under the active gate, so the values have no effect)
        let spec = self
            .active_spec
            .peek()
            .clone()
            .unwrap_or_else(|| spec.clone());
        let prev = self.previous.peek();
        let forward = self.forward.peek();
        // Transition in progress = previous non-empty — the cur layer's translation is gated on this: at rest (start / no transition)
        // progress is not guaranteed to be 0 (with no transition it must settle back)
        let active = prev.is_some();
        // Container width (the fill_max_size layer's measured width) — first-frame measurement happens before rendering, so peek gives the true value
        let width = ctx.remember(|| 0.0f32);
        // Renders a single transition layer (graphics_layer animation closure — peeks progress/width each frame with zero recomposition)
        let render_layer = |ctx: &mut ComposeCtx, scene: &dyn Scene<K>, is_prev: bool| {
            let progress = self.progress.clone();
            let width = width.clone();
            // Scene identity, computed here so the wrapper modifier can carry it as a tag: the shared
            // transition system reads a subtree's scene from a `SceneTag` in its ANCESTRY, because a
            // marker's own modifier element is built once and reused (a captured id freezes).
            //
            // The id must identify THIS published layer, not just the scene: the registry behind it
            // (`NAV_SCENE_VIS`) is process-global and keyed by id alone, so a plain hash of the scene key
            // collides whenever two hosts render the same route (two NavDisplays on one screen) or one
            // host pushes the same route twice (the two layers then share a scene key). The last publisher
            // wins such a collision, and the other end is classified by the wrong `is_prev` — which is the
            // "paired the leaving end with itself" failure. The host id is per NavDisplay instance, the
            // role distinguishes the leaving layer from the entering one.
            let layer_scene_id = layer_scene_id(host_id, scene.scene_key(), is_prev);
            let m = Modifier::new()
                .fill_max_size()
                .scene_tag(layer_scene_id)
                .graphics_layer(move || {
                    let p = progress.peek();
                    let w = width.peek().max(1.0);
                    let mut params = GraphicsLayerParams::default();
                    if is_prev {
                        // Exit primitives (mirrors ExitTransition)
                        match spec.exit {
                            NavExit::None => {}
                            NavExit::FadeOut => params.alpha = p,
                            NavExit::SlideOut { target_offset_x } => {
                                params.translation_x = target_offset_x.resolve(w) * (1.0 - p);
                            }
                            NavExit::SlideAndFadeOut { target_offset_x } => {
                                params.translation_x = target_offset_x.resolve(w) * (1.0 - p);
                                params.alpha = p;
                            }
                            NavExit::ScaleOut { target_scale } => {
                                // p=1 (transition start) scale=1.0 → p=0 (end) scale=target
                                params.scale_x = 1.0 + (target_scale - 1.0) * (1.0 - p);
                                params.scale_y = 1.0 + (target_scale - 1.0) * (1.0 - p);
                            }
                        }
                    } else {
                        // Enter primitives (mirrors EnterTransition) — gated on active:
                        // at rest with no transition, progress's resting value is semantically invalid and must settle back
                        match spec.enter {
                            NavEnter::None => {}
                            NavEnter::FadeIn => {
                                if active {
                                    params.alpha = 1.0 - p;
                                }
                            }
                            NavEnter::SlideIn { initial_offset_x } => {
                                if active {
                                    params.translation_x = initial_offset_x.resolve(w) * p;
                                }
                            }
                            NavEnter::SlideAndFadeIn { initial_offset_x } => {
                                if active {
                                    params.translation_x = initial_offset_x.resolve(w) * p;
                                    params.alpha = 1.0 - p;
                                }
                            }
                            NavEnter::ScaleIn { initial_scale } => {
                                if active {
                                    // p=1 (start) scale=initial → p=0 (end) scale=1.0
                                    params.scale_x =
                                        initial_scale + (1.0 - initial_scale) * (1.0 - p);
                                    params.scale_y =
                                        initial_scale + (1.0 - initial_scale) * (1.0 - p);
                                }
                            }
                        }
                    }
                    params
                });
            crate::layout::components::Column::new()
                .modifier(m)
                .build(ctx, |ctx| {
                    // The scene key drives the slot identity (mirrors Nav3 AnimatedSceneKey(KClass, key)
                    // — a scene switch = a composition identity switch): when the strategy chain switches, the scene key
                    // changes → the slot is replaced → the leaving/entering layers each render fresh (otherwise, with the inner
                    // group's params unchanged, a Skip would replay the old subtree). Pane-level draining inside a scene (e.g.
                    // a detail pane's leaving layer) is OR-ed with the scene layer's is_prev (the whole layer sliding out) —
                    // either being true makes the state pool read-only
                    ctx.key(scene.scene_key(), |ctx| {
                        // Publish this layer as a SCENE for the shared-transition system: during a nav
                        // transition the outgoing and incoming scenes are composed at once, so a
                        // marked key exists on both sides and the flight system cannot tell which end
                        // is which by tree order. Visibility is a closure, not a snapshot: this layer
                        // animates through a render-time `graphics_layer`, so its compose does not
                        // re-run every frame and a captured value would go stale mid-transition.
                        let layer_is_prev = is_prev;
                        let layer_active = active;
                        let layer_progress = self.progress.clone();
                        let scene_id = layer_scene_id;
                        let visibility = std::sync::Arc::new(move || {
                            let p = layer_progress.peek().clamp(0.0, 1.0);
                            // p runs 1 (just started) → 0 (settled). The leaving layer fades with p,
                            // the entering one with 1 - p; with no transition running the current
                            // layer is fully visible.
                            if layer_is_prev {
                                if layer_active { p } else { 0.0 }
                            } else if layer_active {
                                1.0 - p
                            } else {
                                1.0
                            }
                        });
                        crate::components::shared_transition::with_nav_scene(
                            crate::components::shared_transition::NavSceneInfo {
                                id: scene_id,
                                scene_key: scene.scene_key(),
                                visibility,
                                is_prev: layer_is_prev,
                            },
                            || {
                                let layer_render =
                                    |ctx: &mut ComposeCtx, e: &NavEntry<K>, draining: bool| {
                                        render_entry(ctx, e, draining || is_prev);
                                    };
                                scene.content(ctx, &layer_render);
                            },
                        );
                    });
                });
        };
        crate::layout::components::Stack::new()
            .modifier(Modifier::new().fill_max_size().on_size_changed({
                let width = width.clone();
                move |w, _| width.set(w)
            }))
            .build(ctx, |ctx| {
                // Each layer's SLOT identity must cover everything its subtree closes over: the scene
                // itself, the role it plays (leaving or entering) and whether a transition is running.
                // The scene key alone is not enough — the two Stack children swap roles by direction, so
                // the same scene can occupy the same child slot in a different role, and a Skip would
                // then reuse the previous frame's `is_prev`/`active` closures (measured symptom: the
                // flight paired the leaving end with itself). With the full identity a Skip is safe, which
                // is what the `SceneTag` equality arm now allows.
                let layer_key = |scene: &dyn Scene<K>, is_prev: bool| -> u64 {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    std::hash::Hash::hash(&(scene.scene_key(), is_prev, active), &mut hasher);
                    std::hash::Hasher::finish(&hasher)
                };
                if forward {
                    // push: the new scene on the upper layer (mirrors Nav3 "z-index increases during navigate")
                    if let Some(p) = previous_scene {
                        let k = layer_key(p, true);
                        ctx.key(k, |ctx| render_layer(ctx, p, true));
                    }
                    let k = layer_key(current_scene, false);
                    ctx.key(k, |ctx| render_layer(ctx, current_scene, false));
                } else {
                    // pop: the popped old scene on the upper layer (mirrors Nav3 "decreases during pop")
                    let k = layer_key(current_scene, false);
                    ctx.key(k, |ctx| render_layer(ctx, current_scene, false));
                    if let Some(p) = previous_scene {
                        let k = layer_key(p, true);
                        ctx.key(k, |ctx| render_layer(ctx, p, true));
                    }
                }
                // Input-blocking layer during the transition: hit testing does not account for graphics_layer translation (the layout hit box
                // stays in place) — buttons in a sliding scene can be mis-tapped mid-transition (e.g. rapid back taps clearing the stack).
                // The fallback is only needed when a primitive actually displaces content: `fade`/`none` do not move the hit box,
                // and blocking them would only make the whole screen unresponsive during the transition (measured: with an 800ms fade,
                // the entering page's Back button is untappable for ~800ms), while Compose's AnimatedContent/NavDisplay
                // never inserts such a layer.
                let displaces = matches!(
                    self.active_spec.peek().as_ref().unwrap_or(&spec).exit,
                    NavExit::SlideOut { .. }
                        | NavExit::SlideAndFadeOut { .. }
                        | NavExit::ScaleOut { .. }
                ) || matches!(
                    self.active_spec.peek().as_ref().unwrap_or(&spec).enter,
                    NavEnter::SlideIn { .. }
                        | NavEnter::SlideAndFadeIn { .. }
                        | NavEnter::ScaleIn { .. }
                );
                if active && displaces {
                    crate::layout::components::Column::new()
                        .modifier(Modifier::new().fill_max_size().clickable(|| {}))
                        .build(ctx, |_| {});
                }
            });
    }
}

// ═══════════════════════════════════════════════════════════
// Scene / SceneStrategy — multi-entry rendering (mirrors Nav3's Scene/SceneStrategy,
// the androidx.navigation3.scene package)
// ═══════════════════════════════════════════════════════════

/// Scene — the concrete layout rendering one or more NavEntries (mirrors Nav3's `Scene` trait).
///
/// Scene instances are computed from entries by [`SceneStrategy`]; the same entry can be rendered by different Scenes,
/// and during a transition only the latest target scene renders it (dedup — mirrors Nav3's contentKey override rule).
///
/// **Important**: implementations should have data-class semantics (same key = same scene) — scene_key drives the top-level transition.
pub trait Scene<K: NavKey>: 'static {
    /// The scene identity. **Must include the implementing-type distinction** (mirrors Nav3 AnimatedSceneKey(KClass, key):
    /// same type + same key = same scene; different types are different scenes even with the same key).
    /// Built-in scenes use a deterministic hash of "type tag + entry contentKey".
    fn scene_key(&self) -> u64;

    /// The entries this scene can render (mirrors Nav3 Scene.entries — during a transition an entry is rendered only by
    /// the latest target scene)
    fn entries(&self) -> &[NavEntry<K>];

    /// The previous scene's entries (mirrors Nav3 Scene.previousEntries — the source of the old scene's content during
    /// predictive back / transitions). In winia the leaving scene is held by NavTransition
    /// (previous_scene) — this method is for custom scenes that need explicit access to the previous scene's content;
    /// the default returns empty (built-in scene transitions are managed by NavTransition and do not rely on this).
    fn previous_entries(&self) -> &[NavEntry<K>] {
        &[]
    }

    /// Scene-level metadata (mirrors Nav3 Scene.metadata — **default = the top-of-stack entry's
    /// metadata**; transition override precedence: in-transition NavEntry.metadata > Scene.metadata >
    /// the NavDisplay default). Custom scenes may override it to provide scene-level transition/decoration info.
    fn metadata(&self) -> &NavMetadata {
        self.entries()
            .last()
            .map(|e| e.metadata_ref())
            .unwrap_or_else(|| empty_nav_metadata())
    }

    /// Renders the scene content: its own decoration + calling `render_entry` one by one (each entry at most once).
    /// `render_entry` is provided by NavDisplay (wrapped with state scoping + the decorator chain);
    /// `draining=true` is for leaving content whose **same contentKey is already rendered elsewhere** — skip
    /// ctx.key (avoiding a two-instance dup-key) and keep the state pool read-only (the equivalent, on winia's slot
    /// table, of Nav3's contentKey dedup + movableContent composition semantics).
    fn content(
        &self,
        ctx: &mut ComposeCtx,
        render_entry: &dyn Fn(&mut ComposeCtx, &NavEntry<K>, bool),
    );
}

const SINGLE_PANE_SCENE_TAG: &str = "winia/nav/SinglePaneScene";
const LIST_DETAIL_SCENE_TAG: &str = "winia/nav/ListDetailScene";

/// Static empty metadata (a fallback reference for Scene::metadata's default impl — avoids per-frame allocation)
fn empty_nav_metadata() -> &'static NavMetadata {
    static EMPTY: std::sync::LazyLock<NavMetadata> = std::sync::LazyLock::new(NavMetadata::new);
    &EMPTY
}

/// Single-pane scene (mirrors Nav3's `SinglePaneScene`) — renders the top-of-stack entry
struct SinglePaneScene<K: NavKey> {
    entries: Vec<NavEntry<K>>,
}

impl<K: NavKey> Scene<K> for SinglePaneScene<K> {
    fn scene_key(&self) -> u64 {
        fnv_hash(&(
            SINGLE_PANE_SCENE_TAG,
            self.entries.last().map(|e| e.content_key()),
        ))
    }

    fn entries(&self) -> &[NavEntry<K>] {
        &self.entries
    }

    fn content(
        &self,
        ctx: &mut ComposeCtx,
        render_entry: &dyn Fn(&mut ComposeCtx, &NavEntry<K>, bool),
    ) {
        if let Some(e) = self.entries.last() {
            render_entry(ctx, e, false);
        }
    }
}

/// Two-pane scene (mirrors Nav3's `ListDetailSceneStrategy` scene) — list = second from last,
/// detail = **top of stack**, side by side; entries = [list, detail] (takes the last two at construction, see
/// [`ListDetailStrategy`])
struct ListDetailScene<K: NavKey> {
    entries: Vec<NavEntry<K>>,
}

impl<K: NavKey> Scene<K> for ListDetailScene<K> {
    fn scene_key(&self) -> u64 {
        // The scene key includes the list/detail contentKeys — **a detail change means a scene change**,
        // going through the NavDisplay scene-level transition (per transition_spec/pop_transition_spec).
        // Note: Compose's ListDetail scene key is constant with zero animation of pane content (pane-level
        // animation needs movableContent-level infrastructure — winia's slot table lacks it for now, see roadmap P1-9);
        // winia uses a whole-scene transition (the list pane fades with the scene) as the best look under the current infrastructure
        fnv_hash(&(
            LIST_DETAIL_SCENE_TAG,
            self.entries.first().map(|e| e.content_key()),
            self.entries.last().map(|e| e.content_key()),
        ))
    }

    fn entries(&self) -> &[NavEntry<K>] {
        &self.entries
    }

    fn content(
        &self,
        ctx: &mut ComposeCtx,
        render_entry: &dyn Fn(&mut ComposeCtx, &NavEntry<K>, bool),
    ) {
        let (Some(list), Some(detail)) = (self.entries.first(), self.entries.get(1)) else {
            return;
        };
        crate::layout::components::Row::new()
            .modifier(Modifier::new().fill_max_size())
            .build(ctx, |ctx| {
                crate::layout::components::Column::new()
                    .modifier(Modifier::new().fill_max_height().layout_weight(2.0))
                    .build(ctx, |ctx| render_entry(ctx, list, false));
                crate::layout::components::Column::new()
                    .modifier(Modifier::new().fill_max_height().layout_weight(3.0))
                    .build(ctx, |ctx| render_entry(ctx, detail, false));
            });
    }
}

/// Scene strategy — computes a scene from entries (mirrors Nav3's `SceneStrategy` fun interface).
///
/// Returning `None` means this strategy declines and the next in the chain is tried; when all return `None`,
/// SinglePane is the fallback (mirrors `calculateSceneWithSinglePaneFallback`).
///
/// Usage: `NavDisplay::scene_strategies(vec![...])` / `add_scene_strategy(...)`.
pub trait SceneStrategy<K: NavKey>: Send + Sync + 'static {
    /// Called with non-empty entries; on take-over, returns the scene owning these entries
    fn calculate_scene(&self, entries: &[NavEntry<K>]) -> Option<Box<dyn Scene<K>>>;
}

/// Scene decorator strategy (mirrors Nav3's `SceneDecoratorStrategy`) — appends content to the computed
/// scene (e.g. a bottom nav bar, a global Toolbar); **dialog (overlay) scenes are exempt**
/// (Nav3 semantics: the overlay scene animates independently and takes no part in scene decoration).
///
/// Implementation: `decorate_scene` receives the original scene and returns a **wrapped new scene** — the new scene's
/// `content` first renders the decoration (e.g. the bottom bar) and then delegates to the original scene's content; `scene_key`
/// /`entries` pass through unchanged (decoration does not change the scene identity). Chained application: the strategy list in order
/// wraps one by one (later additions wrap outermost).
///
/// Usage: `NavDisplay::scene_decorator_strategies(vec![...])`.
pub trait SceneDecoratorStrategy<K: NavKey>: Send + Sync + 'static {
    /// Decorates the given scene — returns a new scene (may or may not include the original scene's content).
    ///
    /// ⚠ **Implementations must pass `scene_key()` and `entries()` through unchanged** (delegate to the inner scene):
    /// - a changed scene_key → NavDisplay sees a new scene → triggers a **spurious transition animation** (per-frame
    ///   decoration rebuilds must not change the scene identity either);
    /// - wrong entries → missing/misplaced rendering (entry dedup and state scoping both follow entries).
    /// The wrapper only needs to append decoration in `content()` + delegate to inner; the `metadata()` default
    /// impl reads entries (automatically correct after pass-through).
    fn decorate_scene(&self, scene: Box<dyn Scene<K>>) -> Box<dyn Scene<K>>;
}

/// Strategy chain evaluation + SinglePane fallback (mirrors Nav3's `calculateSceneWithSinglePaneFallback`)
pub(crate) fn calculate_scene<K: NavKey>(
    strategies: &[Box<dyn SceneStrategy<K>>],
    entries: &[NavEntry<K>],
) -> Box<dyn Scene<K>> {
    for s in strategies {
        if let Some(scene) = s.calculate_scene(entries) {
            return scene;
        }
    }
    Box::new(SinglePaneScene {
        entries: entries.to_vec(),
    })
}

/// The SinglePane strategy — renders the top of the stack (mirrors Nav3's `SinglePaneSceneStrategy`;
/// also the implementation of the strategy-chain fallback semantics)
pub struct SinglePaneStrategy;

impl<K: NavKey> SceneStrategy<K> for SinglePaneStrategy {
    fn calculate_scene(&self, entries: &[NavEntry<K>]) -> Option<Box<dyn Scene<K>>> {
        Some(Box::new(SinglePaneScene {
            entries: entries.to_vec(),
        }))
    }
}

/// The ListDetail strategy — two panes on wide screens (list + detail).
///
/// Mirrors Nav3's ListDetailSceneStrategy (large-screen list-detail layout):
/// - stack ≥2 items: takes over, list = second from last, detail = top of stack, two panes side by side
/// - stack 1 item: returns None (declines — the strategy chain continues, ultimately SinglePane falls back)
///
/// Difference from Nav3: Nav3 uses entry metadata to tag the list/detail roles and decide the pane assignment;
/// winia uses **position heuristics** (second from last = list, top of stack = detail) — when the same route is
/// pushed repeatedly (e.g. `Detail(1)`, `Detail(2)`), the "list pane" semantics follow position rather than role tags.
pub struct ListDetailStrategy;

impl<K: NavKey> SceneStrategy<K> for ListDetailStrategy {
    fn calculate_scene(&self, entries: &[NavEntry<K>]) -> Option<Box<dyn Scene<K>>> {
        if entries.len() >= 2 {
            // list = second from last, detail = top of stack — **only the last two are taken** (on a deeper stack the
            // right pane follows the stack top; entries the scene does not hold are rendered by the lower scene)
            Some(Box::new(ListDetailScene {
                entries: vec![
                    entries[entries.len() - 2].clone(),
                    entries[entries.len() - 1].clone(),
                ],
            }))
        } else {
            None
        }
    }
}

// ═══════════════════════════════════════════════════════════
// Direction decision (mirrors NavDisplay.isPop list diffing)
// ═══════════════════════════════════════════════════════════

/// Whether the new stack is a **pop** relative to the old one — mirrors Nav3's `NavDisplay.isPop` (list diffing,
/// replacing the length heuristic: `set_stack` full-stack replacement and equal-length replacement no longer misjudge the direction):
/// - first elements differ → whole-stack replacement, not a pop (navigate)
/// - the new stack is longer → navigate, not a pop
/// - the new stack is a shorter **prefix subset** of the old one → pop
/// - same length but diverging midway → replacement, not a pop
///
/// The empty-stack side is a winia extension (Nav3 requires a non-empty stack): old stack empty = push; clearing = pop.
pub(super) fn is_pop<K: NavKey>(old: &[K], new: &[K]) -> bool {
    match (old.first(), new.first()) {
        (None, None) => false,
        (None, Some(_)) => false,
        (Some(_), None) => true,
        (Some(o), Some(n)) => {
            if o != n {
                return false; // whole-stack replacement
            }
            if new.len() > old.len() {
                return false; // navigate
            }
            let diverging = new.iter().zip(old.iter()).position(|(a, b)| a != b);
            diverging.is_none() && new.len() != old.len() // prefix subset → pop
        }
    }
}

/// Whether two groups of entries have the same content identity (identical contentKey sequences) — used to decide
/// scene shape/strategy switches (entries unchanged)
fn same_entry_ids<K: NavKey>(a: &[NavEntry<K>], b: &[NavEntry<K>]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.content_key() == y.content_key())
}

// ═══════════════════════════════════════════════════════════
// NavDisplay — a projection of state (mirrors Nav3's NavDisplay)
// ═══════════════════════════════════════════════════════════

/// route hash → entry meta (the value of NavDisplay's cross-frame remembered map) — removed keys are
/// not in the current frame's entries, so on_pop cleanup and pop-direction transition overrides both take the previous frame's map
#[derive(Clone, PartialEq)]
struct EntryRouteMeta {
    content_key: u64,
    transition_spec: Option<NavTransitionSpec>,
    pop_transition_spec: Option<NavTransitionSpec>,
}

/// Navigation display — observes the back stack, generates content with entry_provider, and renders via SceneStrategy.
///
/// Mirrors Nav3's `NavDisplay(backStack, entryProvider, sceneStrategy, ...)`:
/// - `back_stack`: the observed navigation state (reads register dependencies — changes recompose automatically)
/// - `entry_provider`: the route → NavEntry mapping (mirrors Nav3's entryProvider)
/// - `scene_strategy`: Scene computation (default SinglePane — renders the top-of-stack entry;
///   `ListDetailStrategy` can do two panes)
/// - transitions: under SinglePane a stack-top change goes through the NavTransition two-page transition — the spec is
///   given via `transition_spec` / `pop_transition_spec` (mirroring Nav3 transitionSpec /
///   popTransitionSpec's ContentTransform: enter/exit primitives in pairs; default fade)
/// - decorators: `RememberStateDecorator` (state keeping) is included by default; custom decorators added via
///   `add_decorator` **chain-wrap** the entry content together with the default decorators (the first is outermost),
///   and `on_pop` is a broadcast
///
/// Usage:
/// ```rust
/// NavDisplay::new(&back_stack, |ctx, key| match key {
///     Route::Home => NavEntry::new(key.clone(), |ctx, _| Text::new("Home").build(ctx)),
///     ...
/// })
/// .scene_strategies(vec![Box::new(ListDetailStrategy)])
/// .build(ctx);
/// ```
pub struct NavDisplay<'a, K: NavKey> {
    back_stack: &'a NavBackStack<K>,
    entry_provider: Box<dyn Fn(&mut ComposeCtx, &K) -> NavEntry<K> + 'a>,
    scene_strategies: Vec<Box<dyn SceneStrategy<K>>>,
    /// The scene-level decorator strategy chain (mirrors Nav3 sceneDecoratorStrategies — wraps the
    /// computed scene in order; dialog scenes are exempt)
    scene_decorator_strategies: Vec<Box<dyn SceneDecoratorStrategy<K>>>,
    entry_decorators: Vec<Box<dyn NavEntryDecorator<K>>>,
    /// The push transition (mirrors Nav3 transitionSpec) — default fade (Nav3's own default)
    transition_spec: NavTransitionSpec,
    /// The pop transition (mirrors Nav3 popTransitionSpec) — default fade
    pop_transition_spec: NavTransitionSpec,
}

impl<'a, K: NavKey> NavDisplay<'a, K> {
    pub fn new(
        back_stack: &'a NavBackStack<K>,
        entry_provider: impl Fn(&mut ComposeCtx, &K) -> NavEntry<K> + 'a,
    ) -> Self {
        Self {
            back_stack,
            entry_provider: Box::new(entry_provider),
            // No custom strategies by default — with an empty strategy chain, SinglePane is the fallback (mirrors Nav3's default
            // listOf(SinglePaneSceneStrategy()) fallback semantics)
            scene_strategies: Vec::new(),
            // No scene decorator strategies by default (mirrors Nav3 sceneDecoratorStrategies defaulting to empty)
            scene_decorator_strategies: Vec::new(),
            // Default state holder (Nav3's default rememberSaveableStateHolderNavEntryDecorator),
            // then the entry lifecycle decorator (Nav3's internal
            // rememberBackStackAwareLifecycleNavEntryDecorator). The order matters: the key has to be
            // established first, or the entry owner's slot would not be stable per content key.
            entry_decorators: vec![
                Box::new(RememberStateDecorator),
                Box::new(super::decorator::BackStackAwareDecorator),
            ],
            // Default transition = fade (mirrors the Nav3 NavDisplay default — fadeIn togetherWith fadeOut;
            // horizontal sliding is given explicitly by the caller, see NavTransitionSpec::horizontal_slide)
            transition_spec: NavTransitionSpec::fade(),
            pop_transition_spec: NavTransitionSpec::fade(),
        }
    }

    /// Sets the push transition (mirrors Nav3's `transitionSpec` — the `ContentTransform` of the new page entering +
    /// the old page exiting). For pop use [`Self::pop_transition_spec`] (when unset,
    /// Nav3's default fade applies; the two are usually given as a pair of opposite-direction specs,
    /// see [`NavTransitionSpec::horizontal_slide`] / [`NavTransitionSpec::shared_axis`]).
    pub fn transition_spec(mut self, spec: NavTransitionSpec) -> Self {
        self.transition_spec = spec;
        self
    }

    /// Sets the pop transition (mirrors Nav3's `popTransitionSpec` — the transition for the back/pop direction).
    pub fn pop_transition_spec(mut self, spec: NavTransitionSpec) -> Self {
        self.pop_transition_spec = spec;
        self
    }

    /// Sets the scene strategy chain (tried in order; the first non-None takes over; when all are None, SinglePane
    /// falls back — mirrors Nav3's `sceneStrategies: List<SceneStrategy>`). Swappable at runtime
    /// (e.g. adaptive layouts); an in-progress transition is unaffected (the spec is already snapshotted).
    pub fn scene_strategies(mut self, strategies: Vec<Box<dyn SceneStrategy<K>>>) -> Self {
        self.scene_strategies = strategies;
        self
    }

    /// Appends a single scene strategy to the end of the chain (a convenience version of [`Self::scene_strategies`])
    pub fn add_scene_strategy(mut self, strategy: Box<dyn SceneStrategy<K>>) -> Self {
        self.scene_strategies.push(strategy);
        self
    }

    /// Sets the scene decorator strategy chain (mirrors Nav3's `sceneDecoratorStrategies` — wraps the
    /// computed scene in order; **dialog scenes are exempt** — the overlay animates independently and takes no part in decoration).
    /// Later additions wrap outermost (earlier ones get wrapped first).
    pub fn scene_decorator_strategies(
        mut self,
        strategies: Vec<Box<dyn SceneDecoratorStrategy<K>>>,
    ) -> Self {
        self.scene_decorator_strategies = strategies;
        self
    }

    /// Appends a single scene decorator strategy to the end of the chain
    pub fn add_scene_decorator(mut self, strategy: Box<dyn SceneDecoratorStrategy<K>>) -> Self {
        self.scene_decorator_strategies.push(strategy);
        self
    }

    /// Adds an entry decorator (RememberStateDecorator is included by default; custom ones can be appended,
    /// e.g. lifecycle/state cleanup — mirrors Nav3's entryDecorators list)
    pub fn add_decorator(mut self, decorator: impl NavEntryDecorator<K>) -> Self {
        self.entry_decorators.push(Box::new(decorator));
        self
    }

    /// Renders the current Scene (default SinglePane: the top-of-stack entry; ListDetail: two panes; an empty stack renders nothing)
    /// A SinglePane stack-top change transitions per `transition_spec` / `pop_transition_spec`
    /// (default fade — mirrors Nav3's own default; see [`NavTransitionSpec`]).
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx) {
        // Observe the back stack — changes trigger recomposition
        let stack = self.back_stack.stack();
        // The entry state pool (stable across frames — NavDisplay's remember; Arc<Mutex> interior mutability,
        // independent of composition slots — mirrors Nav3 SaveableStateHolder's external state pool)
        let entry_pool: State<
            std::sync::Arc<std::sync::Mutex<HashMap<(u64, u32, std::any::TypeId), Box<dyn Any>>>>,
        > = ctx.remember(|| std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())));
        let entry_pool = entry_pool.get();
        // The result bus (stable across frames — mirrors Nav3 rememberResultEventBus; one bus per
        // NavDisplay instance, entry content reads it through RESULT_EVENT_BUS_SCOPE)
        let result_bus: State<ResultEventBus> = ctx.remember(ResultEventBus::new);
        let result_bus = result_bus.get();
        // Builds entries for the whole stack (mirrors Nav3 rememberDecoratedNavEntries — built in full:
        // the route meta map needs the contentKey/transition overrides of non-rendered entries; navigation stacks are
        // short, so the cost is acceptable. ⚠ entry_provider should be a pure function: same key → same contentKey/overrides)
        let entries: Vec<NavEntry<K>> = stack
            .iter()
            .map(|k| (self.entry_provider)(ctx, k))
            .collect();
        // Content keys on the back stack this frame — what lets a decorator tell an entry that is still
        // on the stack from one that is only draining out of it. Both the page and dialog paths need it.
        let stack_keys: std::sync::Arc<Vec<u64>> =
            std::sync::Arc::new(entries.iter().map(|e| e.content_key()).collect());
        // The route hash → entry meta map (remembered across frames — removed keys are not in the current
        // entries: on_pop's contentKey and the pop-direction transition override both take the previous frame's map)
        let route_meta = ctx.remember_backchannel(HashMap::new);
        let old_meta: HashMap<u64, EntryRouteMeta> = route_meta.peek().clone();
        // on_pop: compares against the previous frame's stack — removed entries trigger the decorator callback + state pool cleanup
        // (mirrors Nav3 onPop(contentKey): removeState cleanup on pop)
        let prev_stack: State<Vec<K>> = ctx.remember(|| Vec::new());
        let prev = prev_stack.get();
        if prev != stack {
            for key in prev.iter() {
                if !stack.contains(key) {
                    // Resolve the contentKey from the previous frame's map; when another on-stack instance with the same
                    // contentKey exists, no cleanup/no callback (mirrors Nav3 onPop's trigger condition "the last
                    // instance of that contentKey is popped" — state keeping for multi-instance shared contentKeys)
                    let kh = key_hash(key);
                    let ck = old_meta.get(&kh).map(|m| m.content_key).unwrap_or(kh);
                    let still_shared = entries.iter().any(|e| e.content_key() == ck);
                    if !still_shared {
                        clear_entry_state(ck, &entry_pool);
                        for d in &self.entry_decorators {
                            d.on_pop(ck);
                        }
                    }
                }
            }
            prev_stack.set(stack.clone());
        }
        // Update route->entry meta map (peek/clone reads only — Backchannel,
        // no notify needed).
        route_meta.set(
            entries
                .iter()
                .map(|e| {
                    (
                        key_hash(e.key()),
                        EntryRouteMeta {
                            content_key: e.content_key(),
                            transition_spec: e.transition_spec_override(),
                            pop_transition_spec: e.pop_transition_spec_override(),
                        },
                    )
                })
                .collect(),
        );
        // ⚠ An empty stack does not return early: the dialog block (below) must unconditionally run Dialog::build
        // (parameterized by visible) — with an empty stack the dialog is the only entry, and a programmatic pop-close relies on
        // record_overlay_active(id,false) → sync removing the overlay; an early return would leave
        // the closed dialog behind forever (a leak). Base scene rendering is skipped when `scene: Option` is empty.
        // Separates the contiguous **dialog entries** at the top of the stack (mirrors Nav3 DialogSceneStrategy — from the stack top,
        // collecting contiguous dialog markers downward; deeper dialog entries render as ordinary entries):
        // the base part goes through the scene/transition main path, and the dialog part renders as a modal overlay (the main tree does not render its content)
        let dialog_len = if stack.is_empty() {
            0 // empty stack: no dialog (the dialog build below only needs to record active=false)
        } else {
            stack
                .iter()
                .rev()
                .zip(entries.iter().rev())
                .take_while(|(_, e)| e.is_dialog())
                .count()
        };
        let base_len = stack.len() - dialog_len;
        let dialog_entries: Vec<NavEntry<K>> = entries[base_len..].to_vec();
        // The strategy chain computes the base scene (tried in order, SinglePane fallback — mirrors
        // calculateSceneWithSinglePaneFallback). Held in an Arc — the transition's leaving layer
        // references the previous frame's scene object directly (mirrors Nav3 sceneMap)
        let scene: Option<std::sync::Arc<dyn Scene<K>>> = (base_len > 0).then(|| {
            let mut scene = calculate_scene(&self.scene_strategies, &entries[..base_len]);
            // The scene decorator strategy chain (mirrors Nav3 sceneDecoratorStrategies — wrapped in order;
            // later ones wrap outermost; dialog scenes do not pass through here)
            for d in &self.scene_decorator_strategies {
                scene = d.decorate_scene(scene);
            }
            scene.into()
        });
        if let Some(scene) = &scene {
            // Navigation transition state machine (remembered across frames — keyed by scene key)
            let transition = NavTransition::init(ctx, scene.scene_key());
            // Starting or finishing a predictive gesture must re-render; progress itself stays silent.
            let _predictive_active = transition.predictive.get();
            // Subscribe to the motion-completion wake-up (see `transition_tick`).
            let _settled = transition.transition_tick.get();
            // Direction: isPop list diffing (mirrors NavDisplay.isPop)
            let forward = !is_pop(&prev, &stack);
            // Transition spec: the transitioning entry's override > the NavDisplay default (mirrors Nav3's precedence
            // "transitioning NavEntry.metadata > NavDisplay defaults" — the foreground = the last entry of
            // the pushed new scene on push / the popped old entry on pop; the old entry's override comes from the previous frame's map)
            let spec = if forward {
                scene
                    .entries()
                    .last()
                    .and_then(|e| e.transition_spec_override())
                    .unwrap_or(self.transition_spec)
            } else {
                let popped = prev.last().and_then(|k| old_meta.get(&key_hash(k)));
                popped
                    .and_then(|m| m.pop_transition_spec.clone())
                    .unwrap_or_else(|| self.pop_transition_spec.clone())
            };
            // The scene object rendered on the previous frame (source of the leaving layer) — must be read before last_scene is updated
            let last_scene = ctx.remember_backchannel(|| None);
            let prev_frame = last_scene.peek().clone().unwrap_or_else(|| {
                // No previous scene on the first frame — fall back to the current scene (the first-frame key is necessarily the same, so no transition triggers)
                SceneHolder {
                    key: scene.scene_key(),
                    scene: std::sync::Arc::clone(scene),
                }
            });
            let scene_holder = SceneHolder {
                key: scene.scene_key(),
                scene: std::sync::Arc::clone(scene),
            };
            // A cancelled gesture springs back; a committed one finishes its remaining tween.
            transition.finish_cancelled_predictive();
            transition.finish_completed_predictive();
            // The incoming scene for a predictive pop, computed from the stack MINUS its top entry.
            // Building it here keeps `calculate_scene` pure and the back stack untouched.
            let pop_incoming = (base_len > 1).then(|| {
                let scene = calculate_scene(&self.scene_strategies, &entries[..base_len - 1]);
                SceneHolder {
                    key: scene.scene_key(),
                    scene: std::sync::Arc::from(scene),
                }
            });
            let pop_outgoing = SceneHolder {
                key: scene_holder.key,
                scene: std::sync::Arc::clone(scene),
            };
            let pop_spec = self.pop_transition_spec.clone();
            // Enabled whenever there is something to pop, including during a normal transition:
            // disabling it there would unregister the platform callback and a back press would
            // fall through to the system (finishing the activity) instead of popping.
            let can_pop = base_len > 1;
            {
                let transition = transition.clone();
                let stack = self.back_stack.clone();
                let incoming = pop_incoming;
                let outgoing = pop_outgoing;
                let spec = pop_spec;
                crate::back::predictive_back_handler(
                    ctx,
                    can_pop && incoming.is_some(),
                    move |update| match update {
                        crate::back::BackUpdate::Started(event) => {
                            if let Some(incoming) = incoming.clone() {
                                transition.begin_predictive_pop(
                                    incoming,
                                    outgoing.clone(),
                                    spec.clone(),
                                    event.progress,
                                );
                            }
                        }
                        crate::back::BackUpdate::Progressed(event) => {
                            transition.update_predictive(event.progress)
                        }
                        crate::back::BackUpdate::Completed => {
                            stack.pop();
                            transition.complete_predictive();
                        }
                        crate::back::BackUpdate::Cancelled => transition.cancel_predictive(),
                    },
                );
            }
            // Detect navigation changes and start transitions (during a gesture preview the gesture drives it — do not let the clock steal progress)
            if transition.predictive.peek().is_none() {
                transition.detect(&scene_holder, forward, &spec, Some(prev_frame));
            }
            // Renders the two-scene transition (Stack layering: the old scene exits + the new scene enters)
            // State scoping: both scenes' entries are provided during the transition (the sliding-out layer is read-only — draining)
            let decorators = &self.entry_decorators;
            let entry_pool = entry_pool.clone();
            let result_bus = result_bus.clone();

            let render_entry = |ctx: &mut ComposeCtx, entry: &NavEntry<K>, draining: bool| {
                let counter = ctx.remember_backchannel(|| 0u32);
                counter.set(0); // reset every frame — seq is assigned by call order within the entry (stable slot key)
                let scope = EntryStateScope {
                    pool: entry_pool.clone(),
                    key: entry.content_key(),
                    counter,
                    draining,
                };
                // CompositionLocal provides — PopGuard pops the stack automatically (panic/nesting safe).
                // Draining content is **rendered bare**: skip ctx.key (it would dup-key when the same
                // contentKey is already rendered elsewhere) and keep the state pool read-only (the draining
                // scope — a remember_entry_state miss does not enter the pool), mirroring Nav3's contentKey dedup + movableContent semantics
                NAV_BACK_STACK_SCOPE.provides(stack_keys.clone(), || {
                    ENTRY_STATE_SCOPE.provides(scope, || {
                        // Result bus scope (Nav3's ResultEventBusNavEntryDecorator provides
                        // LocalResultEventBus; entry content reads it through result_event_bus()).
                        RESULT_EVENT_BUS_SCOPE.provides(result_bus.clone(), || {
                            // Draining scope, so one-shot effects can skip the exit frames.
                            DRAINING_SCOPE.provides(draining, || {
                                // The exit layer goes through the decorator chain too, but only
                                // decorators that opt in with `wraps_draining()` run: the state holder
                                // must stay out (no key, read-only pool).
                                wrap_entry(ctx, entry, decorators, draining);
                            });
                        });
                    });
                });
            };
            // The scene key drives the render statement's composition identity (keyed_stmt): on a strategy/scene
            // switch the scene key changes → the render statement group is replaced → a forced Enter (otherwise the
            // statement group's params comparison cannot see the strategy change → a Skip replays the old subtree). The
            // inner ctx.key(scene_key) likewise applies to the scene content subtree
            let preview_scene = transition
                .predictive
                .peek()
                .map(|pop| pop.incoming.scene.clone());
            let render_current: &dyn Scene<K> = match preview_scene.as_deref() {
                Some(scene) => scene,
                None => scene.as_ref(),
            };
            let render_key = preview_scene
                .as_ref()
                .map(|scene| scene.scene_key())
                .unwrap_or(scene_holder.key);
            ctx.key(render_key, |ctx| {
                transition.render(
                    ctx,
                    transition
                        .previous_scene()
                        .as_ref()
                        .map(|h| h.scene.as_ref()),
                    render_current,
                    &render_entry,
                    &spec,
                );
            });
            // Record this frame's scene (next frame's exit source).
            last_scene.set(Some(scene_holder));
        }
        // Dialog overlay: the top-of-stack dialog entry registers as a modal overlay (rendered above the main tree,
        // which does not render its content; dismiss = pop). winia overlay v1 is single-layer →
        // only the topmost one renders; ⚠ the overlay content is rendered by an independent Composer — a plain
        // ctx.remember inside the entry does not persist across frames (remember_entry_state pooled state is unaffected).
        // ⚠ build must be **called unconditionally** (parameterized by visible): the overlay sync depends on
        // record_overlay_active(id, active) — after a pop with dialog_len=0 it records
        // active=false → sync removes the overlay. A conditional build (if dialog_len>0) would make
        // the registrant Skip → sync treats it as "no record, keep" → the closed dialog lingers.
        // But there is content to render only when a top dialog exists — with visible=false the build renders nothing
        let dialog_visible = dialog_len > 0;
        let dialog_top = (dialog_len > 0)
            .then(|| dialog_entries.last().cloned())
            .flatten();
        let bs = self.back_stack.clone();
        let pool = entry_pool.clone();
        // The top dialog's key — used for the dismiss callback's idempotency guard (a direct key equality comparison —
        // K: PartialEq + Eq; no hash: avoids an FNV collision punching through the guard and wrongly popping the entry below)
        let dialog_key = dialog_top.as_ref().map(|t| t.key.clone());
        // Dialog properties (mirrors Nav3 dialog(dialogProperties) — dismiss_on_click_outside)
        let dialog_dismiss_outside = dialog_top
            .as_ref()
            .and_then(|t| t.dialog_properties())
            .map(|p| p.dismiss_on_click_outside)
            .unwrap_or(true);
        let dialog_content: Option<(u64, NavEntry<K>)> = dialog_top.map(|t| (t.content_key(), t));
        let dialog_stack = stack_keys.clone();
        let mut dialog = crate::overlay::Dialog::new(dialog_visible);
        if !dialog_dismiss_outside {
            dialog = dialog.dismiss_on_outside(false);
        }
        dialog
            .on_dismiss_request(move || {
                // Dismiss idempotency guard: an outside click / the overlay-close sync / an explicit button pop
                // can all trigger on_dismiss — pop only while the dialog top is still the stack top,
                // otherwise a repeated pop would wrongly pop the entry below (measured: after a button close, the sync
                // fired on_dismiss again → Detail got popped along with it)
                let guard_bs = bs.clone();
                let is_dialog_top = match (&dialog_key, guard_bs.top()) {
                    (Some(dk), Some(tk)) => dk == &tk,
                    _ => false,
                };
                if is_dialog_top {
                    guard_bs.pop();
                }
            })
            .build(ctx, move |ctx| {
                if let Some((ck, entry)) = &dialog_content {
                    let counter = ctx.remember_backchannel(|| 0u32);
                    counter.set(0);
                    let scope = EntryStateScope {
                        pool: pool.clone(),
                        key: *ck,
                        counter,
                        draining: false,
                    };
                    NAV_BACK_STACK_SCOPE.provides(dialog_stack.clone(), || {
                        ENTRY_STATE_SCOPE.provides(scope, || {
                            RESULT_EVENT_BUS_SCOPE.provides(result_bus.clone(), || {
                                DRAINING_SCOPE.provides(false, || {
                                    // A dialog entry is still a back-stack entry, so it gets the same
                                    // entry lifecycle the page entries get. Only the lifecycle
                                    // decorator runs here: the overlay's own composer has no shared
                                    // state-holder slot, and the state holder never applied to
                                    // dialogs anyway.
                                    super::decorator::BackStackAwareDecorator.wrap(
                                        ctx,
                                        entry,
                                        &|ctx| entry.build(ctx),
                                    );
                                });
                            });
                        });
                    });
                }
            });
    }
}
