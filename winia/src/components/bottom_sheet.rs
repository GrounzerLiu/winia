//! `ModalBottomSheet` — the bottom modal sheet (a full replica of Compose Material3
//! `ModalBottomSheet` semantics).
//!
//! Structure (aligned with Compose `ModalBottomSheet.kt` + `BottomSheet.kt`):
//! - **ModalBottomSheetDialog**: winia hosts it with `open_overlay` (modal scrim +
//!   full-screen content)
//! - **Scrim**: the overlay `modal` automatically renders a translucent scrim (fade in/out)
//! - **BottomSheet panel**: `SheetState` drives the offset → `graphics_layer`
//!   `translation_y` for vertical sliding (Hidden/PartiallyExpanded/Expanded anchors)
//! - **dragHandle**: the top handle (an M3 visual signature)
//! - **Dragging**: `sheet_gestures_enabled` — panel `on_drag` deltas feed into
//!   `SheetState::drag_delta`; `on_drag_end` settles
//!
//! Anchor computation (aligned with Compose `BottomSheetImpl`'s `draggableAnchors`):
//! - `Hidden at fullHeight` (the panel's top slides out past the viewport bottom)
//! - `PartiallyExpanded at fullHeight - min(fullHeight/2, sheetHeight)`
//! - `Expanded at max(0, fullHeight - sheetHeight)`
//!
//! Differences from Compose (winia downgrades):
//! - No suspend — `show/hide/expand/partial_expand` are `push_animatable` animation
//!   driven (not suspended). **No capability is missing**: the slide-finished moment
//!   is given by `on_dismiss_request`, which fires only after the panel finishes
//!   sliding (`clicking_the_scrim_dismisses_the_sheet_completely` pins this), so the
//!   "hide, then remove" caller pattern works; only the API shape differs (Compose's `suspend fun hide()` is awaitable, winia only offers a callback).
//! - **Exit is finished by the content itself** (`OverlayDesc::dismiss_defers_to_content`): Escape and
//!   outside clicks are handed by the overlay host to `on_dismiss` (the component's own `hide()`); the host **no longer**
//!   starts its own exit fade at the same time — removal waits until the panel finishes sliding and the caller flips `visible`.
//!   Previously the host did "callback + immediate fade", so the panel started fading out mid-slide (`ComposeAPK` has no
//!   such problem because `onDismissRequest` is always completed by the caller). A scrim click already went through the
//!   component's own scrim layer (also only `hide()`), so all three paths now behave identically.
//! - `sheetMaxWidth` is aligned (default `640.dp`; `Dp::from(f32::INFINITY)` means fill, centred)
//! - Drag velocity is estimated internally (winia drag events carry no native velocity)

use crate::components::sheet_state::{SheetState, SheetValue};
use crate::composable;
use crate::graphics::{Color, Shape};
use crate::layout::node::ContentAlignment;
use crate::modifier::Modifier;
use crate::overlay::{OverlayAnimSpec, OverlayDesc, PopupPosition, next_overlay_id};
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;
use crate::unit::Dp;
use std::sync::Arc;

/// Default sheet top corner radius (M3 `BottomSheetDefaults.ExpandedShape`, 28dp)
pub const SHEET_TOP_CORNER_RADIUS: f32 = 28.0;
/// Compose's `DragHandleVerticalPadding` (`SheetDefaults.kt:543`) — the handle box is the 32x4 bar plus
/// this on both sides. The modal sheet had 12, which made its handle 8 px shorter than the scaffold's.
pub const BOTTOM_SHEET_DRAG_HANDLE_VERTICAL_PADDING: f32 = 22.0;

/// The modal sheet's panel geometry in LOGICAL px: `(width, horizontal padding)` for a
/// `max_width` token inside a `window_width` window.
///
/// The unit is the reason this is a function rather than two lines at each call site. One dp
/// is one LOGICAL px in this framework, so the token is used as-is; `Dp::to_px` returns the
/// PHYSICAL value and asked for `density` times the intended width, which the `min` then
/// clipped to the whole window — a 640dp sheet filled an 800-wide window at 1.5x density
/// instead of centring at 640 with 80px margins. Both modal sheets (this one and
/// `BottomSheetScaffold`'s) go through here.
pub(crate) fn sheet_panel_geometry(max_width: Option<Dp>, window_width: f32) -> (f32, f32) {
    let sheet_w = max_width
        .map(|dp| dp.to_logical())
        .map(|w| w.min(window_width))
        .unwrap_or(window_width);
    (sheet_w, (window_width - sheet_w) / 2.0)
}

/// Bottom modal sheet (models Compose Material3 `ModalBottomSheet`).
pub struct ModalBottomSheet {
    on_dismiss_request: Option<Arc<dyn Fn() + Send + Sync>>,
    sheet_state: Option<SheetState>,
    /// Whether drag gestures are enabled (Compose `sheetGesturesEnabled`, default true)
    sheet_gestures_enabled: bool,
    /// Panel top corner radius
    corner_radius: f32,
    /// Panel background color (defaults to the theme surface)
    container_color: Option<Color>,
    /// Whether the top handle is shown (default true)
    drag_handle: bool,
    /// Max width (models `sheetMaxWidth = 640.dp`; `Dp::from(f32::INFINITY)` means `Unspecified`, i.e. fill)
    sheet_max_width: Option<Dp>,
    /// Whether to skip the partially-expanded anchor (aligns with Compose `sheetState: rememberModalBottomSheetState(skipPartiallyExpanded=...)`)
    skip_partially_expanded: bool,
    /// Whether visible (registers the overlay when true)
    visible: bool,
}

impl ModalBottomSheet {
    pub fn new(visible: bool) -> Self {
        Self {
            on_dismiss_request: None,
            sheet_state: None,
            sheet_gestures_enabled: true,
            corner_radius: SHEET_TOP_CORNER_RADIUS,
            container_color: None,
            drag_handle: true,
            sheet_max_width: Some(Dp(640.0)),
            skip_partially_expanded: false,
            visible,
        }
    }

    /// Scrim-click callback (models Compose `onDismissRequest` — fires after an outside click.
    /// Compose animates to Hidden first and then calls back; winia runs the sheet slide-down animation + callback)
    pub fn on_dismiss_request(mut self, cb: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_dismiss_request = Some(Arc::new(cb));
        self
    }

    /// Pass an explicit SheetState (models Compose `sheetState`; if omitted, remembered internally)
    pub fn sheet_state(mut self, s: SheetState) -> Self {
        self.sheet_state = Some(s);
        self
    }

    /// Whether drag gestures are enabled
    pub fn sheet_gestures_enabled(mut self, v: bool) -> Self {
        self.sheet_gestures_enabled = v;
        self
    }

    /// Panel top corner radius
    pub fn corner_radius(mut self, r: f32) -> Self {
        self.corner_radius = r;
        self
    }

    /// Panel background color (defaults to the theme surface)
    pub fn container_color(mut self, c: Color) -> Self {
        self.container_color = Some(c);
        self
    }

    /// Whether the top handle is shown
    pub fn drag_handle(mut self, v: bool) -> Self {
        self.drag_handle = v;
        self
    }

    /// Max width (models `sheetMaxWidth`, default `640.dp`; `Dp(f32::INFINITY)` means fill)
    pub fn sheet_max_width(mut self, w: Dp) -> Self {
        if w.0.is_infinite() {
            self.sheet_max_width = None;
        } else {
            self.sheet_max_width = Some(w);
        }
        self
    }

    /// Whether to skip the partially-expanded anchor (aligns with Compose `rememberModalBottomSheetState(skipPartiallyExpanded)`).
    /// true: the sheet only toggles between Expanded and Hidden (no Partial intermediate state; a downward drag folds straight to closed).
    pub fn skip_partially_expanded(mut self, skip: bool) -> Self {
        self.skip_partially_expanded = skip;
        self
    }

    /// #[composable]: registers the overlay (the modal bottom sheet) when `visible` is true.
    /// The panel shell (bottom alignment + radius + handle + offset sliding + dragging) is
    /// wrapped automatically by this component — the user only supplies the panel body content.
    /// ⚠ Parameterized `visible` (aligned with Popup/Dialog): build always runs and records active —
    /// `sync_overlays` removes the overlay when active=false (explicit close); no record keeps it (Skip)
    #[composable]
    pub fn build(self, ctx: &mut ComposeCtx, content: impl Fn(&mut ComposeCtx) + 'static) {
        let id = ctx.remember(next_overlay_id);
        // ⚠ These two remembers must come before `if !visible {return}` — otherwise they
        // never run while visible=false, `prev_visible` stays stuck at true, and the second
        // visible=true finds the edge check `!prev_visible` false → no show() → the panel
        // stays at Hidden(560) and never shows. Keeping them before the record keeps slots stable and updated each frame.
        let prev_visible: State<bool> = ctx.remember(|| false);
        let holder = ctx.remember(|| SheetState::new(SheetValue::Hidden));
        let should_show = self.visible && !prev_visible.get();
        ctx.record_overlay_active(id.get(), self.visible);
        prev_visible.set(self.visible);
        if !self.visible {
            return;
        }
        // SheetState: caller-supplied or internally remembered (the holder is stably remembered above)
        let caller_supplied_state = self.sheet_state.is_some();
        let sheet_state = match self.sheet_state {
            Some(s) => s,
            None => holder.get(),
        };
        // Apply skipPartiallyExpanded (refreshed on every build — handy for setting it before show;
        // SheetState.set_skip_partially_expanded takes effect during update_anchors)
        //
        // Only when the caller did not supply a state. With an external `sheet_state` the flag belongs
        // to THAT state — Compose has no `skipPartiallyExpanded` parameter on `ModalBottomSheet` at
        // all; it is fixed when the state is built (`rememberModalBottomSheetState(skipPartiallyExpanded)`,
        // `ModalBottomSheet.kt:241-252`). Writing the builder's `false` default unconditionally made
        // `state.set_skip_partially_expanded(true)` before the sheet silent: measured with a caller
        // state that had the flag on, `has_partially_expanded_state()` was true again after `build`,
        // i.e. the half-expanded anchor the caller removed came back.
        if !caller_supplied_state {
            sheet_state.set_skip_partially_expanded(self.skip_partially_expanded);
        }
        if should_show {
            sheet_state.show();
        }
        let gestures = self.sheet_gestures_enabled;
        let radius = self.corner_radius;
        let container_color = self.container_color;
        let drag_handle = self.drag_handle;
        let sheet_max_width = self.sheet_max_width; // aligned with Compose sheetMaxWidth=640.dp; centred on tablets; a 480-wide phone fills
        let on_dismiss_req = self.on_dismiss_request;
        // The content closure needs on_dismiss too — clone it (map would move the original away)
        let content_dismiss = on_dismiss_req.clone();
        ctx.open_overlay(OverlayDesc {
            host: crate::overlay::PopupHost::InWindow,
            id: id.get(),
            direction: None,
            anchor_slot: None,
            position: PopupPosition::Center, // the panel fill_max_size fills the overlay; the content Stack(End) hugs the bottom
            offset: (0.0, 0.0),
            anchor_slide: None,
            modal: true,
            // The modal sheet owns the keyboard while it is up: Tab works inside the sheet, and the
            // page behind the scrim cannot be reached.
            focus_scope: true,
            dismiss_on_outside: true,
            dismiss_on_back_press: true,
            // The panel slides itself out over ~250 ms and only then flips the caller's `visible`; an exit
            // fade starting next to that handler faded the sheet out mid-slide (the overlap the module doc
            // recorded). Escape and an outside press now call the handler and leave the removal to the
            // caller's own state — Compose's `onDismissRequest` contract.
            dismiss_defers_to_content: true,
            click_passthrough: false,
            // A modal sheet is anchored to the window edge by its own layout, not fitted around an anchor.
            fit_around_anchor: false,
            match_anchor_width: false,
            on_dismiss: on_dismiss_req.map(|cb| {
                let st = sheet_state.clone();
                let f: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    // hide only; visible=false is fired by the internal `shown && settled==Hidden` observer
                    // after the hide animation completes (keeps the slide-down visible; previously hide+cb
                    // overlapped immediately and closing skipped recompose, so the slide-down was invisible, only a fade)
                    st.hide();
                    let _ = cb; // kept for the observer (on_dismiss only hides)
                });
                f
            }),
            enter_anim: Some(OverlayAnimSpec::fade_only(
                std::time::Duration::from_millis(200),
            )),
            exit_anim: Some(OverlayAnimSpec::fade_only(
                std::time::Duration::from_millis(200),
            )),
            content: Arc::new(move |ctx| {
                let back_state = sheet_state.clone();
                crate::back::overlay_predictive_back_handler(
                    ctx,
                    back_state.is_visible(),
                    move |update| {
                        use crate::back::BackUpdate;
                        match update {
                            BackUpdate::Started(_) | BackUpdate::Progressed(_) => {
                                // A hide is already running: a second gesture must not drag it open.
                                if back_state.target_value() == SheetValue::Hidden {
                                    return;
                                }
                                let p = update.progress().clamp(0.0, 1.0);
                                let dd = back_state.anchored_draggable();
                                let from = dd.peek_position_of(&back_state.current_value());
                                let hidden = dd.peek_position_of(&SheetValue::Hidden);
                                if !from.is_nan() && !hidden.is_nan() {
                                    back_state.offset_state().set(from + (hidden - from) * p);
                                }
                            }
                            BackUpdate::Cancelled => {
                                let value = back_state.current_value();
                                back_state.anchored_draggable().animate_to(value);
                            }
                            BackUpdate::Completed => back_state.hide(),
                        }
                    },
                );
                let theme = crate::theme::WiniaTheme::colors();
                // Aligned with Compose BottomSheetDefaults.ContainerColor = surfaceContainerLow
                // + ExpandedShape 28dp + Elevation 1dp (SheetBottomTokens.DockedModalContainerElevation)
                let bg = container_color.unwrap_or(theme.surface_container_low);
                let st = sheet_state.clone();
                let anchors_st = sheet_state.clone();
                let drag_st = sheet_state.clone();
                let dismiss_cb = content_dismiss.clone();
                let sheet_h: State<f32> = ctx.remember(|| 0.0);
                // Only when full screen (sheetH≈fullH) does 28→0 transition; non-fullscreen keeps 28 (M3 goes square when full)
                // The progress baseline must be Partial→Expanded so half-expanded keeps 28 (Hidden→Expanded would drop the corners at Partial)
                let full_h = crate::layout::window_size().1;
                // The anchors depend on the WINDOW height as much as on the panel's, and `on_size_changed`
                // only fires when the panel's own measured size changes — a pure window resize does not
                // change a wrap-content panel. Compose rebuilds the anchors every layout pass from
                // `constraints.maxHeight` (`ModalBottomSheet.kt:295-300`), so a resize moves them for free;
                // measured before this, the partially expanded panel kept its top at 280 when the window
                // grew from 560 to 760, where half the height is 380. `window_size()` is a tracked read, so
                // this closure re-runs on a resize; both inputs go through one update.
                let anchors_input: crate::runtime::state::Backchannel<Option<(f32, f32)>> =
                    ctx.remember_backchannel(|| None);
                let sheet_h_now = sheet_h.get();
                // `0.0` means the panel has not been measured yet: the `on_size_changed` callback below
                // owns that first update (it has to slide the uninitialised sheet in from the bottom), and
                // running with a zero height here would install a Hidden-only anchor set first.
                if sheet_h_now > 0.0 && anchors_input.peek() != Some((full_h, sheet_h_now)) {
                    anchors_input.set(Some((full_h, sheet_h_now)));
                    anchors_st.update_anchors(full_h, sheet_h_now);
                }
                // winia's own rule (kept from the original implementation): an expanded sheet whose panel
                // reaches the window height drops its top corners. It is NOT from Material 3 — current M3
                // passes `shape` through untouched and never switches on the sheet's state (checked against
                // `SheetDefaults.kt` / `ModalBottomSheet.kt`), so this is a local choice, not an alignment.
                //
                // The radius is derived from the sheet's VALUE through tracked reads, so it is recomputed
                // when the sheet crosses an anchor — the offset alone would never recompose anything here
                // (the sheet expands by ANIMATING the offset), which is how the corners used to arrive
                // square only after some unrelated compose re-ran this closure.
                let clipped_full =
                    sheet_h.get() >= full_h - 1.0 && st.current_value() == SheetValue::Expanded;
                let cur_shape = Shape::TopRoundedRect {
                    radius: if clipped_full { 0.0 } else { radius },
                };
                // Drag/animation to Hidden → fires on_dismiss_request (aligned with Compose
                // `if (!state.isVisible) onDismissRequest()`). A remember + once latch
                // guarantees cb fires exactly once after settled reaches Hidden and the **animation
                // completes** (previously: settled flipped to Hidden early → parent visible=false →
                // the overlay vanished at once and the slide-down was cut off unseen. The
                // is_animation_running check strictly aligns with M3's "call back after the animation finishes").
                let shown: State<bool> = ctx.remember(|| false);
                let fired: State<bool> = ctx.remember(|| false);
                let settled_hidden = sheet_state.settled_value() == SheetValue::Hidden;
                if !settled_hidden {
                    shown.set(true);
                    fired.set(false);
                }
                // "The panel has slid out of view", measured GEOMETRICALLY while the hide runs: the
                // settle flag flips when the animation is *requested*, so the old
                // `!is_animation_running()` gate was only ever evaluated on that one compose — where the
                // tween is still registered — and the callback then never fired. That left the overlay
                // OPEN with nothing but its scrim drawn: a dim layer over the page that no further
                // interaction removed (reported by a user; the panel itself had already slid away).
                // Reading the offset TRACKED here is what makes the condition re-evaluate as the panel
                // slides, and only while a hide is in flight.
                let slid_out = if settled_hidden {
                    let dd = sheet_state.anchored_draggable();
                    let hidden_at = dd.peek_position_of(&SheetValue::Hidden);
                    let off = dd.offset();
                    !off.is_nan() && !hidden_at.is_nan() && off >= hidden_at - 0.5
                } else {
                    false
                };
                if shown.get()
                    && settled_hidden
                    && (slid_out || !sheet_state.is_animation_running())
                    && !fired.get()
                {
                    fired.set(true);
                    if let Some(cb) = &dismiss_cb {
                        (cb)();
                    }
                }
                // Full-screen container: Scrim (click to dismiss) + panel (offset positioning —
                // the panel is laid out at the top, translation_y = offset pushes it down: Expanded=
                // fullHeight-sheetHeight hugs the bottom, Hidden=fullHeight slides out of view.
                // ⚠ Do NOT bottom-align with Stack(End) — it double-offsets with the offset and pushes the panel off-screen.
                crate::layout::components::Stack::new()
                    .modifier(crate::modifier::Modifier::new().fill_max_size())
                    // The panel is centred by the BOX, not by an x inset in the panel's own modifier: this
                    // Stack used to align it to `Start`, which mirrors under RTL — in a 1200-wide window that
                    // put the panel's left edge at 560 (the right edge minus the sheet) and the 280 inset then
                    // pushed it to 840, i.e. 280 px of it outside the window. Measured on the demo through the
                    // debug server with RTL on: OLD x=840, now x=280 — the same 280 as LTR. A window narrower
                    // than `sheetMaxWidth` has an inset of 0, which is why only a wide one showed it.
                    // `TOP_CENTER` is symmetric, so the inset is not needed at all.
                    .content_alignment(ContentAlignment::TOP_CENTER)
                    .build(ctx, |ctx| {
                        // Scrim layer: fills the screen, transparent, click to dismiss (the overlay
                        // draws its own scrim above the panel; this layer only captures clicks —
                        // Compose Scrim semantics). hide only; after the slide-down finishes the
                        // `shown && settled==Hidden` observer fires onDismiss (keeps the slide-down
                        // visible; previously hide+cb immediately set visible=false, freezing closing so only a fade showed)
                        if dismiss_cb.is_some() {
                            let st_hide = st.clone();
                            crate::layout::components::Stack::new()
                                .modifier(Modifier::new().fill_max_size().clickable(move || {
                                    st_hide.hide();
                                }))
                                .build(ctx, |_| {});
                        }
                        // Panel (laid out at the top, pushed down by offset — a layout offset rather
                        // than graphics_layer: layout position matches rendering, so hit_test lands right)
                        // ⚠ graphics_layer translation does not take part in hit_test → the panel is
                        // laid out at the top but rendered at the bottom, misplacing clicks (clicks outside the panel miss the Scrim).
                        // sheetMaxWidth 640.dp centred on tablets (Compose semantics); a 480-wide phone fills
                        let (sheet_w, _centring_inset) =
                            sheet_panel_geometry(sheet_max_width, crate::layout::window_size().0);
                        let mut panel_mod = Modifier::new()
                            .width(sheet_w)
                            // Only the DRAG offset now: the centring comes from the container's
                            // `ContentAlignment::TOP_CENTER` above, which is direction-independent, whereas the
                            // inset this used to add was applied on top of a mirrored `Start`.
                            .absolute_offset(0.0, st.offset_state())
                            .shadow(1.0, cur_shape, false, Color::from_argb(40, 0, 0, 0))
                            // The panel's own surface is PAINTED by a draw node rather than composed into the
                            // modifier chain, because the radius cannot be composed here at all: this
                            // closure's reads of the sheet's state register NOTHING (they happen outside any
                            // composition group), so a "value-driven" shape never updates — measured twice,
                            // first as the original build-time shape and again as one derived from an
                            // explicit tracked read. Either way the corners went square only after an
                            // unrelated compose (a list scroll) re-ran this closure, and stayed square after
                            // collapsing. The CLIP behind it stays value-driven and can therefore lag the
                            // surface by one anchor crossing: do not paint content into the panel's top
                            // corners (docs/bottom-sheet.md, Known limits).
                            .draw_node(SheetPanelNode {
                                state: st.clone(),
                                color: bg,
                                radius,
                                window_height: full_h,
                            })
                            .clip(cur_shape);
                        // Height report → update anchors (window_size must be re-read inside the callback; the captured value goes stale after a resize)
                        let up_st = anchors_st.clone();
                        let sheet_h_for_size = sheet_h.clone();
                        panel_mod = panel_mod.on_size_changed(move |_w, h| {
                            sheet_h_for_size.set(h);
                            let s = up_st.clone();
                            s.update_anchors(crate::layout::window_size().1, h);
                        });
                        let mut panel_mod_with_nested = panel_mod;
                        if gestures {
                            #[derive(Clone)]
                            struct SheetNested {
                                st: crate::components::sheet_state::SheetState,
                            }
                            impl SheetNested {
                                /// How much of `delta_y` the sheet actually took, measured as the offset's
                                /// change: `scroll_delta` clamps to the anchors' [min, max], so a sheet
                                /// already at `Expanded` moves nothing and the list gets the rest.
                                /// `scroll_delta`, not `drag_delta`: a list scrolling inside the sheet is
                                /// not a gesture on the sheet, and marking it as one left `is_dragging` set
                                /// after any scroll that started no fling — after which a resize never moved
                                /// the sheet again.
                                fn consume(
                                    st: &crate::components::sheet_state::SheetState,
                                    delta_y: f32,
                                ) -> crate::nested_scroll::ScrollDelta
                                {
                                    if delta_y == 0.0 {
                                        return crate::nested_scroll::ScrollDelta::ZERO;
                                    }
                                    let before = st.offset();
                                    st.anchored_draggable().scroll_delta(delta_y);
                                    let consumed = st.offset() - before;
                                    crate::nested_scroll::ScrollDelta::new(0.0, consumed)
                                }
                            }
                            impl crate::nested_scroll::NestedScrollConnection for SheetNested {
                                fn on_pre_scroll(
                                    &self,
                                    available: crate::nested_scroll::ScrollDelta,
                                    source: crate::nested_scroll::NestedScrollSource,
                                ) -> crate::nested_scroll::ScrollDelta
                                {
                                    // Aligned with Compose M3: dragging up (available.y<0) expands the sheet first
                                    // (expands-first); the list only scrolls after the sheet has reached Expanded.
                                    // Compose's connection answers USER INPUT (`SheetDefaults.kt:454-470`),
                                    // and a wheel IS user input there — `dispatchMouseWheelScroll` uses
                                    // `NestedScrollSource.UserInput` (`MouseWheelScrollingLogic.kt:303-307`) —
                                    // so an upward wheel expands the sheet like a finger does. Only a fling or
                                    // an animation is excluded.
                                    if !source.is_user_input() || available.y >= 0.0 {
                                        return crate::nested_scroll::ScrollDelta::ZERO;
                                    }
                                    Self::consume(&self.st, available.y)
                                }
                                fn on_post_scroll(
                                    &self,
                                    _consumed: crate::nested_scroll::ScrollDelta,
                                    available: crate::nested_scroll::ScrollDelta,
                                    source: crate::nested_scroll::NestedScrollSource,
                                ) -> crate::nested_scroll::ScrollDelta
                                {
                                    // Downward drag / leftover delta after the list hits the top (collapse/close direction).
                                    // Measured with consumed — avoid over-consumption
                                    if !source.is_user_input() {
                                        return crate::nested_scroll::ScrollDelta::ZERO;
                                    }
                                    Self::consume(&self.st, available.y)
                                }
                                fn on_post_fling(
                                    &self,
                                    _consumed: crate::nested_scroll::ScrollVelocity,
                                    available: crate::nested_scroll::ScrollVelocity,
                                ) -> crate::nested_scroll::ScrollVelocity
                                {
                                    // Fling down then release: dispatch passes available.y = -vy (finger down → negative).
                                    // Collapsing the sheet (toward Hidden) needs a positive velocity (offset grows), hence the negation.
                                    // ⚠ Using available.y directly yields a negative velocity → toward Expanded → bounce back.
                                    self.st.settle_with_velocity(-available.y);
                                    crate::nested_scroll::ScrollVelocity::default()
                                }
                                fn on_pre_fling(
                                    &self,
                                    available: crate::nested_scroll::ScrollVelocity,
                                ) -> crate::nested_scroll::ScrollVelocity
                                {
                                    // Direction convention: dispatch passes available.y = -vy (finger up → positive).
                                    // Expanding the sheet needs velocity<0 (offset shrinks), hence the negation.
                                    // Drag up (available.y>0) with the sheet not yet Expanded → settle to expanded;
                                    // down (available.y<=0) or already expanded → pass through (to on_post_fling/the list).
                                    if available.y <= 0.0 {
                                        return crate::nested_scroll::ScrollVelocity::default();
                                    }
                                    let expanded_pos = self
                                        .st
                                        .anchored_draggable()
                                        .position_of(&SheetValue::Expanded);
                                    if !expanded_pos.is_nan() && self.st.offset() <= expanded_pos {
                                        return crate::nested_scroll::ScrollVelocity::default();
                                    }
                                    // Settle to expanded and consume the velocity (stops the list from stealing it — Compose M3 semantics)
                                    self.st.settle_with_velocity(-available.y);
                                    crate::nested_scroll::ScrollVelocity {
                                        x: 0.0,
                                        y: available.y,
                                    }
                                }
                            }
                            let sheet_conn = SheetNested {
                                st: drag_st.clone(),
                            };
                            panel_mod_with_nested = panel_mod_with_nested.nested_scroll(sheet_conn);
                        }
                        let panel_mod_with_gesture = panel_mod_with_nested;
                        // The whole panel is draggable (aligned with Compose anchoredDraggable — the entire
                        // panel Surface drags, not just the handle). Background/top-text/blank-area drags also
                        // drive the sheet; the list area goes through the inner scroll first (overlay_down hit-scroll priority, see `app.rs`); on_drag here is the fallback for non-scrolling areas.
                        //
                        // `gestures` gates this, not only the nested-scroll connection above. Compose
                        // puts BOTH behind one flag — `Modifier.nestedScroll(..)` is skipped and
                        // `anchoredDraggable(enabled = gesturesEnabled && currentValue != Hidden)`
                        // (`BottomSheet.kt:282,332`) — so a sheet built with gestures turned off cannot
                        // be dragged at all. Measured before this: `sheet_gestures_enabled(false)` and
                        // `true` both produced 2 drag-handler nodes in the tree, i.e. the flag only
                        // switched off the list-to-sheet routing while a finger on the panel still
                        // moved and collapsed it.
                        let panel_mod_with_panel_drag = if gestures {
                            let pd = drag_st.clone();
                            let pe = drag_st.clone();
                            panel_mod_with_gesture
                                .on_drag(move |_pos, (_dx, dy)| pd.drag_delta(dy))
                                .on_drag_end(move || {
                                    pe.settle_with_velocity(pe.last_velocity());
                                })
                        } else {
                            panel_mod_with_gesture
                        };
                        crate::layout::components::Column::new()
                            .modifier(panel_mod_with_panel_drag)
                            .build(ctx, |ctx| {
                                if drag_handle {
                                    // The handle is a drag affordance, so it follows the same flag as the
                                    // panel: with gestures off Compose has no `anchoredDraggable` at all
                                    // (`BottomSheet.kt:332`), and a handle that still moved the sheet
                                    // would be the only way left to drag it.
                                    let handle_mod = if gestures {
                                        let d = drag_st.clone();
                                        let e = drag_st.clone();
                                        Modifier::new()
                                            .fill_max_width()
                                            .padding_vertical(
                                                BOTTOM_SHEET_DRAG_HANDLE_VERTICAL_PADDING,
                                            )
                                            .on_drag(move |_pos, (_dx, dy)| d.drag_delta(dy))
                                            .on_drag_end(move || {
                                                e.settle_with_velocity(e.last_velocity());
                                            })
                                    } else {
                                        Modifier::new().fill_max_width().padding_vertical(
                                            BOTTOM_SHEET_DRAG_HANDLE_VERTICAL_PADDING,
                                        )
                                    };
                                    crate::layout::components::Row::new()
                                        .modifier(handle_mod)
                                        .arrangement(crate::layout::Arrangement::Center)
                                        .build(ctx, |ctx| {
                                            crate::layout::components::Stack::new()
                                                .modifier(
                                                    Modifier::new().size(32.0, 4.0).background(
                                                        // `SheetBottomTokens.DockedDragHandleColor =
                                                        // OnSurfaceVariant` (winia painted it with the dimmer
                                                        // `outline_variant`, and only the scaffold had been fixed).
                                                        theme.on_surface_variant,
                                                        Shape::RoundedRect { corner_radius: 2.0 },
                                                    ),
                                                )
                                                .build(ctx, |_| {});
                                        });
                                }
                                content(ctx);
                            });
                    });
            }),
            local_snapshot: Vec::new(),
        });
    }
}

impl Default for ModalBottomSheet {
    fn default() -> Self {
        Self::new(false)
    }
}

/// The sheet panel's own surface, painted on every frame.
///
/// winia's rule (kept from the original implementation; NOT Material 3 — current M3 passes `shape`
/// through untouched and never switches on the sheet's state): a panel that reaches the window height
/// drops its top corners.
///
/// It has to be painted here rather than composed, because the content closure CANNOT observe the sheet's
/// state: its reads happen outside any composition group and register nothing, so a shape derived from
/// them never updates (measured both as the original build-time shape and as one driven by an explicit
/// tracked read — the corners went square only after an unrelated compose re-ran the closure, and stayed
/// square after collapsing). Paint-time reads use `peek`, so nothing here marks a slot dirty.
#[derive(Clone)]
pub(crate) struct SheetPanelNode {
    pub(crate) state: SheetState,
    pub(crate) color: Color,
    /// The token radius (28 dp), used while the sheet is not full height.
    pub(crate) radius: f32,
    /// The window's client height as of the last COMPOSE. Passed in rather than read at paint time
    /// because `layout::window_size()` answers from a compose-time `AdaptiveContext` and falls back to
    /// `(800, 600)` outside one — in the draw phase that made a 560-tall panel look "not full" forever.
    pub(crate) window_height: f32,
}

impl SheetPanelNode {
    /// The radius this panel is painted with right now: `radius` until the panel fills the window, then
    /// `radius * (1 - progress)` so the corners reach square exactly when the sheet settles expanded (and
    /// come back on the way out).
    fn current_radius(&self, panel_height: f32) -> f32 {
        if panel_height < self.window_height - 1.0 {
            return self.radius;
        }
        // Progress is measured from the state the sheet came from: a sheet WITH a partially expanded
        // anchor keeps its radius while it sits there (the corners must not go square on the way
        // through), one without it (`skip_partially_expanded`) starts from Hidden.
        let from = if self.state.peek_has_partially_expanded_state() {
            SheetValue::PartiallyExpanded
        } else {
            SheetValue::Hidden
        };
        let p = self
            .state
            .anchored_draggable()
            .peek_progress(&from, &SheetValue::Expanded);
        if p.is_nan() {
            self.radius
        } else {
            self.radius * (1.0 - p.clamp(0.0, 1.0))
        }
    }
}

impl std::fmt::Debug for SheetPanelNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SheetPanelNode")
            .field("radius", &self.radius)
            .finish()
    }
}

impl crate::modifier::DrawNode for SheetPanelNode {
    fn draw(&self, canvas: &skia_safe::Canvas, rect: skia_safe::Rect) {
        let r = self
            .current_radius(rect.height())
            .clamp(0.0, rect.height() / 2.0);
        let rrect = skia_safe::RRect::new_rect_radii(
            rect,
            &[
                skia_safe::Vector::new(r, r),
                skia_safe::Vector::new(r, r),
                skia_safe::Vector::new(0.0, 0.0),
                skia_safe::Vector::new(0.0, 0.0),
            ],
        );
        let mut paint = skia_safe::Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(skia_safe::Color::from_argb(
            self.color.a,
            self.color.r,
            self.color.g,
            self.color.b,
        ));
        canvas.draw_rrect(rrect, &paint);
    }

    /// Static visual parameters only: the colour, the token radius and the window height. The radius it is
    /// PAINTED with is transient (read per frame) and must not enter the key, or every drag frame would
    /// re-run the group.
    fn node_key(&self) -> String {
        let argb = ((self.color.a as u32) << 24)
            | ((self.color.r as u32) << 16)
            | ((self.color.g as u32) << 8)
            | (self.color.b as u32);
        format!(
            "SheetPanelNode|{argb:08x}|{}|{}",
            self.radius, self.window_height
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unit::Density;

    #[test]
    fn the_panel_is_the_token_wide_and_centred_in_logical_px() {
        // At 1.5x density a 640dp sheet inside an 800-wide window is 640 logical px with 80px
        // of margin. The bug this pins asked for `Dp::to_px` (960 PHYSICAL) and the `min`
        // clipped it to the whole window, i.e. no margin and no maximum at all.
        crate::runtime::density::with_density(Density::from_density(1.5), || {
            assert_eq!(
                sheet_panel_geometry(Some(Dp(640.0)), 800.0),
                (640.0, 80.0),
                "the token is a logical length, not a physical one"
            );
        });
        assert_eq!(
            sheet_panel_geometry(Some(Dp(640.0)), 500.0),
            (500.0, 0.0),
            "narrower than the token: the sheet fills the window"
        );
        assert_eq!(
            sheet_panel_geometry(None, 500.0),
            (500.0, 0.0),
            "Unspecified (no maximum) fills"
        );
    }

    /// Counts the nodes in a composed+laid-out sheet's overlay tree that declare a drag handler.
    fn drag_nodes_in_sheet(gestures: bool) -> usize {
        let mut c = crate::runtime::composer::Composer::new();
        c.compose(move |ctx| {
            crate::layout::adaptive::set_window_size(800.0, 600.0);
            ModalBottomSheet::new(true)
                .sheet_gestures_enabled(gestures)
                .build(ctx, |ctx| {
                    crate::layout::components::Stack::new()
                        .modifier(Modifier::new().size(100.0, 400.0))
                        .build(ctx, |_| {});
                });
        });
        let overlays = c.take_overlays();
        assert_eq!(overlays.len(), 1, "a visible sheet registers one overlay");
        let content = &overlays[0].content;
        // An overlay composes in its own Composer, the way `sync_overlays` does it.
        let mut inner = crate::runtime::composer::Composer::new();
        inner.compose(|ctx| content(ctx));
        inner.layout(crate::layout::Constraints::new(0.0, 800.0, 0.0, 600.0));
        inner
            .arena_nodes()
            .iter()
            .filter(|n| n.modifier.has_drag_gesture())
            .count()
    }

    /// `sheet_gestures_enabled(false)` removes every drag handler, the handle's included.
    ///
    /// Compose gates both halves of the gesture behind that one flag: the nested-scroll connection is
    /// skipped, and `anchoredDraggable(enabled = gesturesEnabled && currentValue != Hidden)`
    /// (`BottomSheet.kt:282,332`) turns the drag off. winia's `if gestures` block covered only the
    /// nested-scroll connection, so the flag disabled the list-to-sheet routing while a finger on the
    /// panel — or on its handle — still dragged and collapsed the sheet. Measured before the fix:
    /// both builds produced 2 drag-handler nodes.
    #[test]
    fn turning_gestures_off_removes_every_drag_handler() {
        assert_eq!(
            drag_nodes_in_sheet(false),
            0,
            "gestures off: neither the panel nor the handle may declare a drag handler"
        );
        assert!(
            drag_nodes_in_sheet(true) > 0,
            "gestures on: the panel and the handle are draggable"
        );
    }

    /// A caller-supplied `SheetState` keeps its own `skip_partially_expanded`.
    ///
    /// Compose has no `skipPartiallyExpanded` parameter on `ModalBottomSheet` at all — the flag is
    /// fixed when the state is built (`rememberModalBottomSheetState(skipPartiallyExpanded)`,
    /// `ModalBottomSheet.kt:241-252`). winia wrote the builder's `false` default over the state on
    /// every build, so `state.set_skip_partially_expanded(true)` before showing the sheet was a silent
    /// no-op: measured with a caller state that had the flag on, the half-expanded anchor came back.
    #[test]
    fn a_caller_supplied_state_keeps_its_skip_partially_expanded() {
        let state = SheetState::new(SheetValue::Hidden);
        state.set_skip_partially_expanded(true);
        let supplied = state.clone();
        let mut c = crate::runtime::composer::Composer::new();
        c.compose(move |ctx| {
            crate::layout::adaptive::set_window_size(800.0, 600.0);
            ModalBottomSheet::new(true)
                .sheet_state(supplied.clone())
                .build(ctx, |ctx| {
                    crate::layout::components::Stack::new()
                        .modifier(Modifier::new().size(100.0, 400.0))
                        .build(ctx, |_| {});
                });
        });
        // Anchors are rebuilt on the next layout pass. This panel is TALLER than half the window
        // (600 of 800), which is exactly the case that acquires a partially-expanded anchor — so the
        // assertion below only holds if the caller's flag survived the build.
        state.update_anchors(800.0, 600.0);
        assert!(
            !state.has_partially_expanded_state(),
            "the caller's skip flag must survive the build"
        );
    }
}
