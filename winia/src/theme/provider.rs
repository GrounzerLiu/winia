use super::*;

// ═══════════════════════════════════════════════════════════
// Theme entry points
// ═══════════════════════════════════════════════════════════

/// How a window resolves its theme — the INTENT, captured where the window is created, as opposed to the
/// palette in force at that moment.
///
/// A window's content closure runs on every frame, so a palette captured as a value pins that window to
/// the colors it started with: measured on the demo, an `auto` window kept its dark colors while the
/// surface behind it flipped to light, because the per-frame wrapper re-provided the palette sampled when
/// the window was created. Recording the intent instead lets the wrapper resolve afresh each frame
/// (`Auto`), or re-provide a palette the application chose (`Fixed`).
#[derive(Clone, Debug, PartialEq)]
pub enum ThemeSpec {
    /// Follow the system — or the mode an application pinned through [`set_system_dark_mode`].
    Auto,
    /// Always this palette.
    Fixed(ThemeColors),
}

impl ThemeSpec {
    /// The palette this spec resolves to right now.
    pub fn colors(&self) -> ThemeColors {
        match self {
            ThemeSpec::Auto => system_theme_colors(),
            ThemeSpec::Fixed(colors) => *colors,
        }
    }
}

/// A window's theme: the intent to resolve (`ThemeSpec`), the typography and direction in force where the
/// window was declared, and the palette the intent last resolved to — SHARED between the `Window` node that
/// manages the window and the window itself.
///
/// The two sides live in different composers — the node runs in the tree that DECLARES the window and
/// re-samples all of it every frame (an application may switch which theme node wraps it), while the
/// content wrapper runs in the window's own composer and must see the same, current values. A palette
/// captured as a value pinned the window to its startup colors; an intent sampled once and then frozen
/// pinned it to its startup NODE (a sub-window whose declaring tree switched from `light` to `dark` stayed
/// light forever), and the same held for typography and direction, which the wrapper re-provided as the
/// DEFAULTS every frame — so a custom type scale around a `Window` node survived exactly one frame. Hence a
/// shared cell, written by whichever side knows more.
#[derive(Clone)]
pub struct WindowTheme(std::sync::Arc<std::sync::Mutex<ThemeCell>>);

/// What a window has already drawn with. Compared with the cell's current values to decide whether the tree
/// has to run again: a component resolved colors, type and direction when it built, so a change in ANY of
/// them is only visible after a recomposition.
#[derive(Clone, PartialEq)]
pub(crate) struct AppliedTheme {
    pub colors: ThemeColors,
    pub typography: Typography,
    pub direction: LayoutDirection,
}

pub(crate) struct ThemeCell {
    pub(crate) spec: ThemeSpec,
    pub(crate) typography: Typography,
    pub(crate) direction: LayoutDirection,
    /// The palette `spec` resolved to at `resolved_epoch`.
    pub(crate) colors: ThemeColors,
    /// The system-theme epoch `colors` was resolved at.
    pub(crate) resolved_epoch: u64,
    /// The declaring tree published something different and nobody has resolved it yet.
    pub(crate) spec_dirty: bool,
}

impl WindowTheme {
    /// A theme for `spec` with the default type scale and direction — a window's first frame has no earlier
    /// resolution to reuse, and `Window::build` publishes what it sampled before that frame runs.
    pub fn new(spec: ThemeSpec) -> Self {
        let colors = spec.colors();
        Self(std::sync::Arc::new(std::sync::Mutex::new(ThemeCell {
            spec,
            typography: Typography::default(),
            direction: LayoutDirection::Ltr,
            colors,
            resolved_epoch: system_theme_epoch(),
            spec_dirty: false,
        })))
    }

    /// The cell, never panicking on a poisoned lock: a panic inside a content closure would otherwise
    /// disable the window for the rest of the process (the app loop gives up rendering after 30 consecutive
    /// panics), and the cell holds no invariant a panic could leave half-written — every field is written
    /// under this same lock.
    pub(crate) fn cell(&self) -> std::sync::MutexGuard<'_, ThemeCell> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The intent in force.
    pub fn spec(&self) -> ThemeSpec {
        self.cell().spec.clone()
    }

    /// What this window would draw with right now. The honest starting point for a window whose first frame
    /// has NOT run yet (and whose theme was never compared): defaulting the typography and direction here
    /// would (a) re-run that first frame for nothing and (b) miss a later publish that changed a custom type
    /// scale back to the default, leaving the window on the old one until something else re-ran it.
    pub(crate) fn applied(&self) -> AppliedTheme {
        let cell = self.cell();
        AppliedTheme {
            colors: cell.colors,
            typography: cell.typography.clone(),
            direction: cell.direction,
        }
    }

    /// The palette to compose with — the last resolved one, deliberately not a fresh resolve: a frame
    /// that composes and still skips every group should not rebuild a Material color scheme.
    pub(crate) fn colors(&self) -> ThemeColors {
        self.cell().colors
    }

    /// Publish what the declaring tree sampled this frame. Returns whether anything moved — the window's
    /// own frame has to be scheduled in that case, because the change happened in ANOTHER composer (which
    /// leaves the window's composer with nothing pending).
    pub(crate) fn publish(
        &self,
        spec: ThemeSpec,
        typography: Typography,
        direction: LayoutDirection,
    ) -> bool {
        let mut cell = self.cell();
        if cell.spec == spec && cell.typography == typography && cell.direction == direction {
            return false;
        }
        cell.spec = spec;
        cell.typography = typography;
        cell.direction = direction;
        cell.spec_dirty = true;
        true
    }

    /// Bring the window's theme up to date — the system epoch moved, or the declaring tree published
    /// something else — and compare it with what the window has already drawn. Returns whether what was
    /// drawn is now WRONG; a `Fixed` window under a system change resolves the same palette and keeps the
    /// same type, so it answers `false` and costs nothing.
    pub(crate) fn refresh(&self, drawn: &mut AppliedTheme) -> bool {
        let epoch = system_theme_epoch();
        let mut cell = self.cell();
        if !cell.spec_dirty && cell.resolved_epoch == epoch {
            return false;
        }
        cell.spec_dirty = false;
        cell.resolved_epoch = epoch;
        let colors = cell.spec.colors();
        cell.colors = colors;
        if colors == drawn.colors
            && cell.typography == drawn.typography
            && cell.direction == drawn.direction
        {
            return false;
        }
        drawn.colors = colors;
        drawn.typography = cell.typography.clone();
        drawn.direction = cell.direction;
        true
    }

    /// Provide this window's theme for `content` — the wrapper its content composes under every frame.
    pub(crate) fn provide(&self, ctx: &mut ComposeCtx, content: impl FnOnce(&mut ComposeCtx)) {
        let (spec, colors, typography, direction) = {
            let cell = self.cell();
            (
                cell.spec.clone(),
                cell.colors,
                cell.typography.clone(),
                cell.direction,
            )
        };
        WiniaTheme::provide_resolved(spec, colors, typography, direction, ctx, content);
    }
}

thread_local! {
    /// The spec of the theme the running composition sits inside. A `Window` node samples it so the
    /// window's own content can keep resolving the same way on later frames.
    static CURRENT_THEME_SPEC: std::cell::RefCell<Option<ThemeSpec>> = std::cell::RefCell::new(None);
}

/// The theme spec of the enclosing composition, for a caller that has to carry it into a composition of
/// its own (a window). Falls back to the palette in force, so content created outside any theme node
/// behaves as it always did.
pub(crate) fn current_theme_spec() -> ThemeSpec {
    CURRENT_THEME_SPEC
        .with(|s| s.borrow().clone())
        .unwrap_or_else(|| ThemeSpec::Fixed(WiniaTheme::colors()))
}

/// Restores the enclosing spec when a theme provide ends (also on the panic path).
pub(crate) struct SpecGuard(Option<ThemeSpec>);

impl Drop for SpecGuard {
    fn drop(&mut self) {
        CURRENT_THEME_SPEC.with(|s| *s.borrow_mut() = self.0.take());
    }
}

pub struct WiniaTheme;

impl WiniaTheme {
    /// Auto-detect the system dark mode and provide the matching theme in a subtree.
    pub fn auto(ctx: &mut ComposeCtx, content: impl FnOnce(&mut ComposeCtx)) {
        // A TRACKED read: this scope becomes a dependent of the mode, so `set_system_dark_mode` (or the
        // platform's ThemeChanged) invalidates exactly the compositions that resolved a theme.
        let _ = SYSTEM_THEME_STATE.get();
        Self::provide_spec(
            ThemeSpec::Auto,
            Typography::default(),
            LayoutDirection::Ltr,
            ctx,
            content,
        );
    }

    /// Provide the light theme in a subtree.
    pub fn light(ctx: &mut ComposeCtx, content: impl FnOnce(&mut ComposeCtx)) {
        Self::with_theme(ThemeColors::default_light(), ctx, content);
    }

    /// Provide the dark theme in a subtree.
    pub fn dark(ctx: &mut ComposeCtx, content: impl FnOnce(&mut ComposeCtx)) {
        Self::with_theme(ThemeColors::default_dark(), ctx, content);
    }

    /// Provide a custom color scheme + LTR direction in a subtree.
    pub fn with_theme(
        colors: ThemeColors,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        Self::with_theme_typography_and_direction(
            colors,
            Typography::default(),
            LayoutDirection::Ltr,
            ctx,
            content,
        );
    }

    /// Provide a custom color scheme, Typography and LTR direction in a subtree.
    pub fn with_theme_and_typography(
        colors: ThemeColors,
        typography: Typography,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        Self::with_theme_typography_and_direction(
            colors,
            typography,
            LayoutDirection::Ltr,
            ctx,
            content,
        );
    }

    /// Provide a custom color scheme and layout direction in a subtree.
    pub fn with_theme_and_direction(
        colors: ThemeColors,
        direction: LayoutDirection,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        Self::with_theme_typography_and_direction(
            colors,
            Typography::default(),
            direction,
            ctx,
            content,
        );
    }

    /// Provide a complete theme of colors, Typography and layout direction in a subtree.
    pub fn with_theme_typography_and_direction(
        colors: ThemeColors,
        typography: Typography,
        direction: LayoutDirection,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        Self::provide_spec(
            ThemeSpec::Fixed(colors),
            typography,
            direction,
            ctx,
            content,
        );
    }

    /// The one place a theme reaches the locals: resolve the spec, provide the four locals, and record
    /// the spec for whoever has to carry this theme into a composition of its own (a window's content,
    /// which runs outside this closure on later frames).
    pub(crate) fn provide_spec(
        spec: ThemeSpec,
        typography: Typography,
        direction: LayoutDirection,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        let colors = spec.colors();
        Self::provide_resolved(spec, colors, typography, direction, ctx, content);
    }

    /// Provide a palette that has ALREADY been resolved, keeping the intent it came from — the per-frame
    /// wrapper a window's content composes under.
    ///
    /// Why not resolve here: a window recomposes for every interaction, and a Material scheme is not free
    /// to build, so an idle frame must not rebuild one just to provide the same colors again. The intent
    /// still travels (a `Window` node further down samples it), so a sub-window of a window that follows
    /// the system follows the system too.
    pub(crate) fn provide_resolved(
        spec: ThemeSpec,
        colors: ThemeColors,
        typography: Typography,
        direction: LayoutDirection,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        // A TRACKED read while the theme follows the system: it is what makes THIS composer a dependent of
        // the mode, and therefore what wakes the window at all when the mode changes — a composer with
        // nothing pending is never asked to redraw, and a frame never runs for it.
        if matches!(spec, ThemeSpec::Auto) {
            let _ = SYSTEM_THEME_STATE.get();
        }
        let on_surface = colors.on_surface;
        let _restore = SpecGuard(CURRENT_THEME_SPEC.with(|s| s.borrow_mut().replace(spec)));
        // ONE provide call, and the invalidation is the signals' job.
        //
        // This used to hand-roll it: keep the previous `(colors, typography, direction)` tuple in a
        // backchannel, compare by hand, and `mark_subtree_dirty` when it moved — because a local
        // does not invalidate its readers, and a theme switch that only decided what the NEXT reader
        // sees reached components that happened to read a state directly. Measured then: a
        // param-less group between the provider and the reader stayed on the previous palette after
        // the system mode moved. The dirty-subtree was also the only option available, since nobody
        // knew WHICH scopes read which local.
        //
        // Now each entry carries its own signal and `current()` subscribes on read, so the readers
        // that actually used a value are exactly the ones re-entered — no tuple to remember, no
        // subtree to dirty, and direction (previously in the tuple) is tracked too instead of going
        // through the ctx-less `direction::provides`.
        //
        // The previous values used to live in a backchannel keyed by `position_key`, because this
        // function also runs from a window's per-frame wrapper where there is no `#[composable]` call
        // site to key off. `ctx.provide` keys its entry through `next_provider_key`, which falls back
        // to the slot path for such a wrapper.
        //
        // Be honest about that fallback: a slot path DRIFTS with the structure, and a key that drifts
        // loses the site's memory — the new entry seeds itself with the current value, no change is
        // seen, and readers keep what they composed with. `position_key` had exactly the same
        // property, so this is not a regression; the frame makes up for it by re-resolving the theme
        // and calling `mark_content_dirty` when the epoch moves (`PerWindow::refresh_theme`), which
        // is what actually carries a switch into a window whose wrapper has no statement to key on.
        ctx.provide(
            &[
                crate::layout::direction::provided(direction),
                LOCAL_COLORS.provided(colors),
                LOCAL_TYPOGRAPHY.provided(typography),
                LOCAL_CONTENT_COLOR.provided(on_surface),
                // The motion scheme travels with the theme, as Compose's `LocalMotionScheme` does.
                // The theme provides the standard one; a subtree switches to expressive motion with
                // `WiniaTheme::with_motion_scheme`.
                LOCAL_MOTION_SCHEME.provided(MotionScheme::standard()),
            ],
            content,
        );
    }

    /// The motion scheme in force — Compose's `LocalMotionScheme.current`.
    pub fn motion_scheme() -> MotionScheme {
        LOCAL_MOTION_SCHEME.current()
    }

    /// Override the motion scheme for a subtree — Compose's
    /// `CompositionLocalProvider(LocalMotionScheme provides MotionScheme.expressive())`, which is how an
    /// application switches every animated component at once. The six springs a component asks for
    /// (`SpringSpec::spatial_*`/`effects_*`) resolve through here, so no component names its own numbers.
    pub fn with_motion_scheme(
        scheme: MotionScheme,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        LOCAL_MOTION_SCHEME.provide(scheme, ctx, content);
    }

    /// Override the Material Typography token in a subtree, without changing colors or layout direction.
    pub fn with_typography(
        typography: Typography,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        LOCAL_TYPOGRAPHY.provide(typography, ctx, content);
    }

    /// Override the content colour in a subtree (mirrors Compose `CompositionLocalProvider(LocalContentColor)`)
    ///
    /// Uses [`CompositionLocal::provide`], so a caller whose colour comes from state does not
    /// have to remember to dirty the subtree itself — a label that composed with the previous colour
    /// would otherwise keep painting it behind a container that had already moved on.
    pub fn with_content_color(
        color: Color,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        LOCAL_CONTENT_COLOR.provide(color, ctx, content);
    }

    /// Turn the tonal overlay in a subtree on or off (mirrors Compose `LocalTonalElevationEnabled`). When off, every
    /// `Surface` in the subtree stops tinting its `tonal_elevation` (Compose `ColorScheme.kt:1556`).
    pub fn with_tonal_elevation_enabled(
        enabled: bool,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        LOCAL_TONAL_ELEVATION_ENABLED.provide(enabled, ctx, content);
    }

    /// Whether the current subtree has the tonal overlay enabled (on by default — mirrors Compose `LocalTonalElevationEnabled`).
    pub(crate) fn tonal_elevation_enabled() -> bool {
        LOCAL_TONAL_ELEVATION_ENABLED.current()
    }

    /// Provide the absolute tonal elevation in a subtree (mirrors Compose `LocalAbsoluteTonalElevation provides
    /// absoluteElevation`, `Surface.kt:109`). Only `Surface` calls this itself — what it provides is "its own
    /// share plus what the parent already provided".
    pub(crate) fn with_absolute_tonal_elevation(
        elevation: f32,
        ctx: &mut ComposeCtx,
        content: impl FnOnce(&mut ComposeCtx),
    ) {
        LOCAL_ABSOLUTE_TONAL_ELEVATION.provide(elevation, ctx, content);
    }

    /// The tonal elevation accumulated from the parent layers (mirrors Compose `LocalAbsoluteTonalElevation.current`).
    pub(crate) fn absolute_tonal_elevation() -> f32 {
        LOCAL_ABSOLUTE_TONAL_ELEVATION.current()
    }

    /// Reads the current subtree's theme colours.
    pub fn colors() -> ThemeColors {
        LOCAL_COLORS.current()
    }
    /// Reads the current Material Typography token.
    pub fn typography() -> Typography {
        LOCAL_TYPOGRAPHY.current()
    }

    /// Reads the content colour of the current subtree (default theme on_surface)
    pub fn content_color() -> Color {
        LOCAL_CONTENT_COLOR.current()
    }
}
