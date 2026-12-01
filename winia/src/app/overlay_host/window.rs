use super::*;

// ── Top-level popup layers (Popup/Dialog/DropdownMenu) ──

/// Give every overlay that can be dismissed a back handler at `BackPriority::Overlay`.
///
/// The handler calls the same callback the host would call for a dismissal request. A layer with
/// `dismiss_on_back_press = false` registers it disabled, so the event falls through to the page
/// (Compose's behaviour: a dialog that does not consume back lets the activity handle it).
fn wrap_overlay_content(
    content: Arc<dyn Fn(&mut ComposeCtx)>,
    on_dismiss: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    enabled: bool,
    window_id: u64,
    overlay_id: u64,
    defers_to_content: bool,
) -> Arc<dyn Fn(&mut ComposeCtx)> {
    Arc::new(move |ctx| {
        let callback = on_dismiss.clone();
        crate::back::overlay_back_handler(ctx, enabled, move || {
            if defers_to_content {
                // The content owns the exit: hand it the dismissal request and let it stop composing.
                if let Some(callback) = callback.clone() {
                    callback();
                }
            } else {
                // The host owns the exit animation; `on_dismiss` alone would remove it instantly.
                super::request_back_close(window_id, overlay_id);
            }
        });
        content(ctx);
    })
}

impl OverlayWindow {
    pub(crate) fn new_with_composer(desc: crate::overlay::OverlayDesc, composer: Composer) -> Self {
        let back_enabled = desc.dismiss_on_back_press && desc.on_dismiss.is_some();
        let window_id = composer.window_id();
        let content = wrap_overlay_content(
            desc.content,
            desc.on_dismiss.clone(),
            back_enabled,
            window_id,
            desc.id,
            desc.dismiss_defers_to_content,
        );
        Self {
            id: desc.id,
            host: desc.host,
            surface: OverlaySurface::InWindow,
            composer,
            anchor_slot: desc.anchor_slot,
            direction: desc.direction,
            position: desc.position,
            offset: desc.offset,
            dismiss_on_back_press: desc.dismiss_on_back_press,
            dismiss_defers_to_content: desc.dismiss_defers_to_content,
            anchor_slide: desc.anchor_slide,
            modal: desc.modal,
            dismiss_on_outside: desc.dismiss_on_outside,
            click_passthrough: desc.click_passthrough,
            fit_around_anchor: desc.fit_around_anchor,
            match_anchor_width: desc.match_anchor_width,
            on_dismiss: desc.on_dismiss,
            content,
            local_snapshot: desc.local_snapshot,
            screen_pos: (0.0, 0.0),
            anchor_rect: None,
            hovered_slots: std::collections::HashSet::new(),
            pressed_interaction: None,
            // progress is driven only when an enter or exit spec exists (0->1
            // enter, 1->0 exit); otherwise None means always visible (instant).
            progress: (desc.enter_anim.is_some() || desc.exit_anim.is_some())
                .then(|| crate::runtime::state::Animating::new(0.0)),
            enter_anim: desc.enter_anim,
            exit_anim: desc.exit_anim,
            closing: false,
            closing_since: None,
            focused_id: None,
            focused_slot_key: None,
            focus_scope: desc.focus_scope,
            claimed_keyboard: false,
        }
    }

    /// Undo a close in progress: this overlay is visible again, so its show-progress goes back to 1.
    ///
    /// The exit tween drove it to 0 and nothing else brings it back — the enter animation is pushed
    /// only when an overlay is CREATED or when its animation specs flip None<->Some. Without this the
    /// overlay is drawn at alpha 0 while `hit_overlay` (which never looks at alpha) keeps swallowing
    /// clicks in its rect and `keyboard_scope` keeps granting it the keyboard: an invisible panel you
    /// cannot get rid of, reached by closing and letting the caller re-declare the overlay.
    pub(crate) fn resume_after_close(&mut self) {
        self.closing = false;
        self.closing_since = None;
        // It is the keyboard's owner again, so the page's suspended focus has to be suspended afresh
        // (the release already handed it back).
        self.claimed_keyboard = false;
        let Some(progress) = self.progress.clone() else {
            return;
        };
        match &self.enter_anim {
            Some(spec) => {
                crate::animation::push_animatable_handle(progress, 1.0, spec.animation_spec());
            }
            // No enter animation to replay: the render path reads progress for the exit spec too, so
            // a stale 0 would keep it hidden — show it outright.
            None => progress.as_raw().set_backchannel(1.0),
        }
    }

    pub(crate) fn restart_enter(&mut self) {
        if self.closing {
            return;
        }
        let Some(progress) = self.progress.clone() else {
            return;
        };
        crate::animation::cancel_animation_by_id(progress.state_id());
        progress.as_raw().set_backchannel(0.0);
        if let Some(spec) = &self.enter_anim {
            crate::animation::push_animatable_handle(progress, 1.0, spec.animation_spec());
        } else {
            progress.as_raw().set_backchannel(1.0);
        }
    }

    fn update(&mut self, desc: crate::overlay::OverlayDesc) {
        self.host = desc.host;
        // A desc only reaches this method while its overlay is still DECLARED (a closing overlay is not
        // re-registered), so the caller bringing one back — open, close, open again inside the exit fade,
        // where the id is reused — has to cancel the pending close: leaving `closing` set kept the overlay
        // un-interactive (`hit_overlay` skips closing ones) and let the fade remove it a moment after it
        // was reopened, which showed as a panel flashing.
        let was_closing = self.closing;
        self.closing = false;
        self.closing_since = None;
        self.anchor_slot = desc.anchor_slot;
        self.position = desc.position;
        self.anchor_slide = desc.anchor_slide;
        self.offset = desc.offset;
        self.modal = desc.modal;
        self.focus_scope = desc.focus_scope;
        self.dismiss_on_outside = desc.dismiss_on_outside;
        self.dismiss_on_back_press = desc.dismiss_on_back_press;
        self.dismiss_defers_to_content = desc.dismiss_defers_to_content;
        self.click_passthrough = desc.click_passthrough;
        self.fit_around_anchor = desc.fit_around_anchor;
        self.match_anchor_width = desc.match_anchor_width;
        self.on_dismiss = desc.on_dismiss;
        let back_enabled = self.dismiss_on_back_press && self.on_dismiss.is_some();
        self.content = wrap_overlay_content(
            desc.content,
            self.on_dismiss.clone(),
            back_enabled,
            self.composer.window_id(),
            self.id,
            self.dismiss_defers_to_content,
        );
        self.local_snapshot = desc.local_snapshot;
        // Animation spec update (when a reused overlay's specs change) — rebuild
        // progress on None<->Some flip (None->Some: new driver; Some->None:
        // leftover State retired — render falls to the `_` branch, always visible,
        // and close removes instantly with has_exit=false).
        let old_progress = self.progress.clone();
        let spec_flipped = desc.enter_anim.is_some() != self.enter_anim.is_some()
            || desc.exit_anim.is_some() != self.exit_anim.is_some();
        self.enter_anim = desc.enter_anim;
        self.exit_anim = desc.exit_anim;
        if spec_flipped {
            // Cancel any in-flight animation on the old progress handle
            // (otherwise it lingers as an orphan until timeout — P1-4).
            if let Some(old) = old_progress {
                crate::animation::cancel_animation_by_id(old.state_id());
            }
            self.progress = (self.enter_anim.is_some() || self.exit_anim.is_some())
                .then(|| crate::runtime::state::Animating::new(0.0));
            // Update is the reuse path — overlay is already visible; progress=0
            // would render as apply(0) hidden. If the new spec has no enter
            // animation, keep it fully visible (Backchannel-equivalent direct
            // write on the Animating handle — same stored value); otherwise the
            // caller will push the 0->1 enter animation.
            if let Some(p) = self.progress.as_ref()
                && self.enter_anim.is_none()
            {
                p.as_raw().set_backchannel(1.0);
            }
        }
        // The caller brought back an overlay that was fading out (open, close, open inside the exit):
        // the fade has to be undone, not just the flag.
        if was_closing {
            self.resume_after_close();
        }
    }
}

/// Sync overlays after the main tree composes: match by id (preserving State) — add/update/remove.
/// Removal is decided by the `active=false` recorded explicitly during composition (Popup/Dialog/DropdownMenu
/// build always runs `record_overlay_active`) — an active close (visible/expanded=false) → remove;
/// a registrant that Skips (build did not run → no record this frame) → keep (the flicker root cause:
/// the old retain mistook Skip frames for an active close).
pub(crate) fn sync_overlay_desc(pw: &mut PerWindow, desc: crate::overlay::OverlayDesc) {
    if matches!(pw.role, crate::app::WindowRole::NativePopup { .. }) {
        pw.native_popup_restore_focus = false;
    }
    if let Some(ov) = pw.overlay.layers.iter_mut().find(|o| o.id == desc.id) {
        // Reuse: `update` rebuilds progress when a spec flips (None↔Some) — if the new spec has an
        // enter animation, push 0→1 (otherwise `update` already wrote 1.0 through the Backchannel to keep it visible).
        let had_enter = ov.enter_anim.is_some();
        ov.update(desc);
        // ⚠ The caller just recomposed and handed us a NEW content closure, so the overlay's whole
        // content has to run again. An overlay is a separate composer: nothing inside it can see
        // that its closure was replaced, and a group re-enters only for state it read or
        // parameters it declared — so content built from values the caller captured (a filtered
        // list, a formatted string) kept what the FIRST closure captured. Marking the root alone
        // is not enough: the caller's lambda usually sits inside wrapper groups of its own (a
        // `Column`, a `Surface`), which declare nothing and would skip. Measured on
        // `search_bar_demo`: the fullscreen panel and the docked dropdown both stayed on their
        // first rows while the input field updated.
        //
        // Cost is bounded by how often the caller's group runs, not by this call: a screen whose
        // main tree composes every frame re-runs the overlay content every frame too, while one
        // that idles skips both composers. Nothing leaks across frames (`Slot::dirty` is consumed
        // by the pass that reads it), a `LazyColumn` keeps its scroll position, and a closing
        // overlay is not re-registered at all.
        ov.composer.mark_content_dirty();
        let now_has_enter = ov.enter_anim.is_some();
        if !had_enter
            && now_has_enter
            && let Some(p) = ov.progress.clone()
        {
            let spec = ov.enter_anim.as_ref().unwrap();
            crate::animation::push_animatable_handle(p, 1.0, spec.animation_spec());
        }
    } else {
        // New overlay: create it + start the enter animation (progress 0→1; no enter spec =
        // shown instantly — but when there IS an exit spec, set progress straight to 1.0, since the exit needs 1→0).
        // Share the main window's AdaptiveContext so the overlay reads the same window_size/density as the main window.
        let mut composer = Composer::new();
        #[cfg(target_os = "android")]
        composer.set_android_app(pw.composer.android_app.clone());
        composer.set_window_insets(pw.composer.window_insets());
        // One back table per window: a handler registered inside a dialog must compete with
        // the page's handlers, not be trapped in the overlay's private composer.
        composer.set_back_dispatcher(pw.composer.back_dispatcher());
        composer.adaptive = pw.composer.adaptive.clone();
        // The overlay is its own composer, but it belongs to the same window: frame_clock()
        // inside it has to wait on THIS window's frames rather than on window 0's.
        composer.set_window_id(pw.composer.window_id());
        // The overlay is its own composer but the same window, so its content must see that window's
        // lifecycle. Without this `lifecycle_state` inside a dialog answered `None`, and every effect
        // there was dead. The owner object is stable, so later transitions reach it on their own.
        composer.set_lifecycle_owner(Some(pw.lifecycle.clone()));
        // And it saves into the same place: overlay content that calls remember_saveable has to
        // be snapshotted with the page it belongs to.
        if let Some(registry) = pw.composer.saveable_registry() {
            composer.set_saveable_registry(registry);
        }
        let enter_anim = desc.enter_anim.clone();
        pw.overlay
            .layers
            .push(OverlayWindow::new_with_composer(desc, composer));
        if let Some(p) = pw.overlay.layers.last().and_then(|o| o.progress.clone()) {
            if let Some(spec) = &enter_anim {
                crate::animation::push_animatable_handle(p, 1.0, spec.animation_spec());
            } else {
                // No enter animation (but there is an exit one): show it fully at once (progress=1).
                p.as_raw().set_backchannel(1.0);
            }
        }
    }
}

pub(crate) fn sync_overlays(pw: &mut PerWindow, _recomposed: bool) {
    let descs = pw.composer.take_overlays();
    for desc in descs {
        if desc.host == crate::overlay::PopupHost::Native {
            if let Some(binding) = pw
                .overlay
                .native_popups
                .iter_mut()
                .find(|binding| binding.id == desc.id)
            {
                binding.anchor_slot = desc.anchor_slot;
                binding.direction = desc.direction;
                binding.position = desc.position;
                binding.offset = desc.offset;
                binding.fit_around_anchor = desc.fit_around_anchor;
                binding.match_anchor_width = desc.match_anchor_width;
                binding.active = true;
            }
            if let Some(index) = pw
                .overlay
                .layers
                .iter()
                .position(|layer| layer.id == desc.id)
            {
                pw.overlay.layers[index].on_dismiss.take();
                begin_overlay_close(pw, desc.id);
                pw.overlay.layers.remove(index);
            }
            pw.pending_native_overlays.push(desc);
        } else {
            if let Some(binding) = pw
                .overlay
                .native_popups
                .iter_mut()
                .find(|binding| binding.id == desc.id)
            {
                binding.active = false;
            }
            sync_overlay_desc(pw, desc);
        }
    }
    // Overlays recorded as active=false during composition → an active close → start the exit animation
    // (fire `on_dismiss` first; removal is done by `finish_closing_overlays` when the animation finishes —
    // if not reset, the overlay is kept and rendered to play the exit animation).
    let to_close: Vec<u64> = pw
        .composer
        .overlay_active
        .iter()
        .filter(|(_, active)| !**active)
        .map(|(&id, _)| id)
        .collect();
    for id in &to_close {
        if let Some(binding) = pw
            .overlay
            .native_popups
            .iter_mut()
            .find(|binding| binding.id == *id)
        {
            binding.active = false;
        } else {
            begin_overlay_close(pw, *id);
        }
    }
    // Exit-animation completion check: closing and progress≈0 (or no animation spec) → really remove.
    finish_closing_overlays(pw);
}
