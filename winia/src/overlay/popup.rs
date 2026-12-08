use super::*;

// ═══════════════ Popup ═══════════════

/// Non-modal popup (mirrors Compose `Popup`) — positioned relative to an anchor
/// or the window; an outside click triggers `on_dismiss_request`. The anchor is
/// the previous sibling at the call site (e.g. the trigger button — popup
/// content follows it); falls back to window alignment when there is no sibling.
///
/// ```ignore
/// Popup::new()
///     .position(PopupPosition::BottomLeft)
///     .on_dismiss_request(|| show.set(false))
///     .build(ctx, |ctx| { /* popup content */ });
/// ```
pub struct Popup {
    pub(crate) visible: bool,
    pub(crate) host: PopupHost,
    pub(crate) position: PopupPosition,
    pub(crate) offset: (f32, f32),
    pub(crate) on_dismiss: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) dismiss_on_outside: bool,
    pub(crate) anchor_slot: Option<u64>,
    pub(crate) enter_anim: Option<OverlayAnimSpec>,
    pub(crate) exit_anim: Option<OverlayAnimSpec>,
}

impl Popup {
    /// `visible` is parameterized (mirrors `DropdownMenu::new(expanded)`): `build`
    /// **always executes** and records the active state — `sync_overlays` deletes
    /// the overlay on `active=false` (explicit close) vs retaining it when there
    /// is no record this frame (owner Skipped). Wrapping the call site in `if`
    /// (so `build` does not execute) makes Skip vs explicit close
    /// indistinguishable at the slot layer and breaks deletion/retention.
    pub fn new(visible: bool) -> Self {
        Self {
            visible,
            host: PopupHost::InWindow,
            position: PopupPosition::BottomLeft,
            offset: (0.0, 4.0),
            on_dismiss: None,
            dismiss_on_outside: true,
            anchor_slot: None,
            enter_anim: None,
            exit_anim: None,
        }
    }

    /// Select the surface that hosts this popup. The default is the owner window's overlay layer.
    ///
    /// `Native` requests a child native window and falls back to `InWindow` when the platform or
    /// window backend cannot honour the request. Changing the host of an open popup recreates its
    /// content composition; leave the host stable to preserve `remember` state.
    pub fn host(mut self, host: PopupHost) -> Self {
        self.host = host;
        self
    }

    pub fn position(mut self, p: PopupPosition) -> Self {
        self.position = p;
        self
    }

    pub fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = (x, y);
        self
    }

    pub fn on_dismiss_request(mut self, cb: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_dismiss = Some(Arc::new(cb));
        self
    }

    /// Whether a press OUTSIDE the popup dismisses it — `true` by default, like Compose's
    /// `PopupProperties.dismissOnClickOutside`.
    ///
    /// With `true` that press is consumed by the popup (it closes instead of reaching whatever it
    /// landed on), so a popup that should stay open while the rest of the window is used — a
    /// palette, a floating panel — passes `false` and the press falls through.
    pub fn dismiss_on_outside(mut self, v: bool) -> Self {
        self.dismiss_on_outside = v;
        self
    }

    /// Enter animation (default None = instant appear for menu-like semantics;
    /// dropdowns use `slide_down`).
    pub fn enter_animation(mut self, anim: Option<OverlayAnimSpec>) -> Self {
        self.enter_anim = anim;
        self
    }

    /// Exit animation (default None = instant disappear).
    pub fn exit_animation(mut self, anim: Option<OverlayAnimSpec>) -> Self {
        self.exit_anim = anim;
        self
    }

    /// Explicit anchor slot override. Needed because `#[composable]` pushes a
    /// fresh scope at `build` entry, so the default `prev_sibling_slot_key()`
    /// capture inside `build` always sees an empty scope (None) and the popup
    /// falls back to window alignment. Callers that need anchoring must capture
    /// `ctx.prev_sibling_slot_key()` in their own scope and pass it here:
    /// ```ignore
    /// Surface::new().build(ctx, |ctx| { /* anchor */ });
    /// let anchor = ctx.prev_sibling_slot_key();
    /// Popup::new(true).anchor_slot(anchor).build(ctx, |ctx| { /* ... */ });
    /// ```
    pub fn anchor_slot(mut self, slot: Option<u64>) -> Self {
        self.anchor_slot = slot;
        self
    }

    /// `#[composable]`: `remember` (overlay id) is keyed from the call site.
    /// `build` always executes (even when `visible=false`) — records
    /// `active=false` for `sync` to delete.
    #[composable]
    pub fn build(
        self,
        ctx: &mut crate::runtime::composer::ComposeCtx,
        content: impl Fn(&mut crate::runtime::composer::ComposeCtx) + 'static,
    ) {
        let id = ctx.remember(next_overlay_id);
        ctx.record_overlay_active(id.get(), self.visible);
        if !self.visible {
            return; // Closed: do not register an overlay — `sync` deletes on `active=false`.
        }
        // Explicit anchor wins; otherwise fall back to prev-sibling capture
        // (None inside build scope — kept for non-composable callers).
        let anchor = self.anchor_slot.or_else(|| ctx.prev_sibling_slot_key());
        ctx.open_overlay(crate::overlay::OverlayDesc {
            id: id.get(),
            host: self.host,
            // Anchor = caller-supplied (see `anchor_slot`); default = last sibling
            // in the current scope — always None inside build's own scope ->
            // window alignment.
            direction: None,
            anchor_slot: anchor,
            position: self.position,
            offset: self.offset,
            anchor_slide: None,
            modal: false,
            // A popup takes the keyboard only once something inside it was clicked (`keyboard_scope`
            // keeps it there while it lasts); it does not grab focus the moment it floats up.
            focus_scope: false,
            dismiss_on_outside: self.dismiss_on_outside,
            dismiss_on_back_press: true,
            dismiss_defers_to_content: false,
            click_passthrough: false,
            // A popup keeps winia's historic placement (below the anchor, no fitting).
            fit_around_anchor: false,
            match_anchor_width: false,
            on_dismiss: self.on_dismiss,
            enter_anim: self.enter_anim,
            exit_anim: self.exit_anim,
            content: Arc::new(content),
            local_snapshot: Vec::new(),
        });
    }
}

impl Default for Popup {
    fn default() -> Self {
        Self::new(false)
    }
}
