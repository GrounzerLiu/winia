use super::*;

// ── PerWindow ──

static NEXT_WINDOW_ORDER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static FPS_LOG_ENABLED: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("WINIA_FPS_LOG").is_some());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowRole {
    RootOrChild,
    NativePopup {
        parent: winit::window::WindowId,
        overlay_id: u64,
    },
}

impl Default for WindowRole {
    fn default() -> Self {
        Self::RootOrChild
    }
}

pub(crate) struct PerWindow {
    pub(crate) composer: Composer,
    /// The window's insets controller: platform code writes system insets here, and the
    /// composition reads the same controller through its composer.
    pub(crate) insets: crate::window::insets::WindowInsetsController,
    #[cfg(target_os = "windows")]
    pub(crate) shell_window: Option<crate::app::window_shell::ShellWindow>,
    pub(crate) skia_window: Option<WgpuWindow>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) scale_factor: f64,
    /// Native surface transparency; transparent windows clear to alpha zero.
    pub(crate) transparent: bool,
    pub(crate) focused_id: Option<u64>,
    pub(crate) content: Box<dyn Fn(&mut ComposeCtx)>,
    /// Window-size state, split by scheduling semantic (see docs/state-handles.md):
    /// - `window_size_state`: Reactive — resize path `set()` notifies, driving
    ///   dependents (suite scaffolds reading `window_size()`) dirty for recompose.
    /// - `window_size_backchannel`: per-frame sync without notify (replaces the
    ///   old silent write on the shared State — same value, Backchannel write).
    pub(crate) window_size_state:
        std::cell::RefCell<Option<crate::runtime::state::State<(f32, f32)>>>,
    pub(crate) window_size_backchannel:
        std::cell::RefCell<Option<crate::runtime::state::Backchannel<(f32, f32)>>>,
    pub(crate) on_close: Option<Box<dyn FnMut() + Send>>,
    pub(crate) created_id: Option<u64>,
    /// This window's lifecycle owner (the five Compose states). Cloned into the Composer before each
    /// pass so a composable can read the state through `LocalLifecycle`.
    pub(crate) lifecycle: crate::runtime::lifecycle::LifecycleOwner,
    /// Whether the platform reports this window as occluded: hidden behind another window, minimised,
    /// or on another virtual desktop. Combined with `window_focused` to derive the lifecycle state.
    pub(crate) occluded: bool,
    /// Whether this window has been shown at least once. winia creates its native window hidden and
    /// reveals it after the first frame, and the platform's own `is_visible` does not distinguish that
    /// window from a revealed one reliably enough (it reported both states for the same window), so the
    /// reveal is recorded where it happens instead of polled.
    pub(crate) revealed: bool,
    /// Whether the platform reports this window as focused. Not the same as `focused_id`, which is the
    /// focused *node* inside the window.
    pub(crate) window_focused: bool,
    /// Whether this window had an active animation on the previous event-loop pass (forces one
    /// final frame when its last animation stops without waking static sibling windows).
    pub(crate) was_animating: bool,
    /// Stable key this window saves its saveable state under (see `PendingWindow::saveable_key`).
    pub(crate) saveable_key: Option<u64>,
    /// Key for state written to disk: only set when the window declared `.key(..)`.
    pub(crate) persist_key: Option<u64>,
    /// The declaring composer's window id; `Some(0)` for a root declaration.
    pub(crate) owner: Option<u64>,
    /// Monotonic platform-window creation order, independent of declarative and native id spaces.
    pub(crate) creation_order: u64,

    /// slot_key of the focused node.
    pub(crate) focused_slot_key: Option<u64>,
    /// The requester that captured focus, if any: while set, requests and moves from anyone else are
    /// refused, and `clear_focus(false)` does nothing. Compose's `FocusRequester.captureFocus()`.
    pub(crate) captured_focus: Option<u64>,
    /// In-app drag and drop: the press that may become a drag, and the drag itself.
    pub(crate) drag_and_drop: crate::input::drag_and_drop::DragAndDropState,
    /// `focusRestorer()` memory: restorer node slot_key → the slot_key of the descendant that had
    /// focus. Survives the subtree being removed, which is the whole point.
    pub(crate) focus_restore: std::collections::HashMap<u64, (u64, u64)>,
    pub(crate) focus_restore_generation: u64,
    /// Restorer slot_keys present in the previous frame: a restore happens on RE-ENTRY (the subtree
    /// was gone last frame), not whenever focus happens to be empty — otherwise Escape could never
    /// clear focus, because the restorer would bring it straight back.
    pub(crate) focus_restore_present: std::collections::HashSet<u64>,
    /// This window's modifier state (ModifiersChanged is tracked per WindowId).
    pub(crate) modifiers: winit::keyboard::ModifiersState,
    /// Slots of the currently hovered hoverable nodes (**nesting is supported** — a Tooltip
    /// anchor container and the Button inside it can be hovered at once; before the fix only the
    /// innermost was stored, so an outer nested hoverable never got Enter (with hoverable on the
    /// Tooltip anchor, the inner Button stole the event)).
    pub(crate) hovered_slots: std::collections::HashSet<u64>,
    /// The cursor currently applied to the window — `set_cursor` is a platform call, so it is
    /// only made when the hovered node asks for something different.
    pub(crate) cursor_icon: crate::input::PointerIcon,
    /// The current press interaction (the clickable's bound source plus the pressed node's slot;
    /// released on Up or when the pointer leaves the slop).
    pub(crate) pressed_interaction:
        Option<(u64, crate::input::interaction::MutableInteractionSource)>,
    /// Slot of the node Focus was emitted for (the old node gets an Unfocus when focus changes).
    pub(crate) focused_interaction_slot: Option<u64>,
    /// What this window draws with, and what it has already drawn with (see `WindowThemeState`).
    pub(crate) theme: WindowThemeState,
    /// The frame's clock: when it last rendered and last asked to, how fast it should be
    /// going, and whether it has given up (see `FrameClock`).
    pub(crate) clock: FrameClock,
    /// The pointer and gesture state: what is down, what a gesture locked onto, and the
    /// sessions it opened (see `GestureState` — fourteen fields that used to be here).
    pub(crate) input: GestureState,
    /// The wheel's page-step gate: how much travel the current gesture has banked toward the next
    /// page, per window (see `WheelPager`).
    pub(crate) wheel: WheelPager,
    /// The overlay host: the layers, and the interaction state that only makes sense against
    /// them (see `OverlayHost` — the group that used to be ten fields here).
    pub(crate) overlay: OverlayHost,
    pub(crate) role: WindowRole,
    /// Native popup descriptors waiting for AppState to create or update their child windows.
    pub(crate) pending_native_overlays: Vec<crate::overlay::OverlayDesc>,
    pub(crate) native_popup_restore_focus: bool,
    /// True after the native popup's first successful frame; prevents restarting its enter animation.
    pub(crate) native_popup_presented: bool,
}

impl PerWindow {
    /// Refresh this window's system insets from Android.
    ///
    /// The call reads the Activity's root WindowInsets over JNI. It is intentionally best-effort:
    /// a window that is not attached yet, or a platform error, leaves the previous value untouched.
    #[cfg(target_os = "android")]
    pub(crate) fn sync_android_insets(&mut self) {
        let Some(app) = self.composer.android_app.clone() else {
            return;
        };
        match crate::platform::android::insets::read(&app) {
            Ok(insets) => {
                if let Some(raw) = self.created_id {
                    crate::app::window_state::observed_insets(
                        crate::app::window_state::WindowId::new(raw),
                        insets,
                    );
                } else {
                    self.insets.set(insets);
                }
            }
            Err(err) => log::warn!("failed to read Android window insets: {err:?}"),
        }
    }

    /// The one teardown shared by every close path.
    ///
    /// Snapshot saveable state while the composition is alive, run the application's after-the-fact
    /// callback, unregister the window, and drop everything keyed by it. The caller removes the
    /// entry from the window map and decides whether the last window ends the process.
    pub(crate) fn finalize(
        &mut self,
        window_id: winit::window::WindowId,
        saveable: &mut std::collections::HashMap<
            u64,
            std::collections::HashMap<String, crate::runtime::saveable::SavedValue>,
        >,
    ) {
        // The documented order: snapshot first, then the after-the-fact callback. The callback is
        // not a veto point and must not be able to change what the window saves.
        if let Some(registry) = self.composer.saveable_registry() {
            let saved = registry.perform_save();
            // An empty snapshot is still authoritative: it clears a previous disk/memory snapshot
            // when the new composition no longer registers any saveable values.
            if let Some(key) = self.persist_key {
                crate::runtime::saveable::persist::save_saved(key, &saved);
            }
            if let Some(key) = self.saveable_key {
                saveable.insert(key, saved);
            }
        }
        if crate::app::window_state::WindowCapabilities::platform().multi_window
            && let (Some(key), Some(raw)) = (self.persist_key, self.created_id)
            && let Some(geometry) = crate::app::window_state::capture_geometry(
                crate::app::window_state::WindowId::new(raw),
            )
        {
            crate::app::window_geometry::save(key, geometry);
        }
        // Read the registration before `on_close`: its wrapper unregisters the id, so checking after
        // the callback would always say "not created" and leave `destroy()` without a tombstone.
        // The window is going away: observers get Pause/Stop/Destroy before anything below tears the
        // platform state they might read.
        self.lifecycle
            .move_to(crate::runtime::lifecycle::LifecycleState::Destroyed);
        let created_id = self.created_id;
        let was_created =
            created_id.is_some_and(|id| crate::app::window::CREATED.lock().unwrap().remove(&id));
        if let Some(ref mut cb) = self.on_close {
            cb();
        }
        #[cfg(target_os = "windows")]
        drop(self.shell_window.take());
        if let Some(ref sw) = self.skia_window {
            crate::accessibility::uninstall(&**sw, window_id.into_raw() as u64);
        }
        if let Some(created_id) = created_id {
            // A tombstone only makes sense while the declaration is still composing. The
            // declaration-removal path unregisters the id before calling this, so it must not leave
            // one behind.
            if was_created {
                crate::app::window::mark_destroyed(created_id);
            }
            crate::app::window_state::forget(crate::app::window_state::WindowId::new(created_id));
        }
        let raw = window_id.into_raw() as u64;
        crate::app::overlay_host::retain_back_close_requests(|w| w != raw);
        crate::effect::forget_window(raw);
        crate::runtime::state::forget_paint_window(raw);
        crate::debug::remove_tree(raw);
    }

    /// Derive the lifecycle target from the platform facts this host has and move there.
    ///
    /// The mapping is the desktop column of the table in `runtime::lifecycle`: no native window is
    /// `Initialized`, an occluded window is not visible (`Created`), an unfocused one is visible but not
    /// interactive (`Started`), and only a focused, unoccluded window is `Resumed`. A host with finer
    /// information may call `move_to` on the owner itself instead of this.
    #[cfg(not(target_os = "android"))]
    pub(crate) fn sync_lifecycle(&mut self) {
        // `Occluded` is not delivered for every way a window can stop being visible (Windows does not
        // send it for a minimise), so the platform's own answer is consulted as well. Polling it here
        // keeps the mapping in one place instead of growing a second set of event arms.
        let minimized = self
            .skia_window
            .as_ref()
            .and_then(|window| window.window().is_minimized())
            .unwrap_or(false);
        let target = crate::runtime::lifecycle::desktop_state(
            self.created_id.is_some(),
            self.revealed && !minimized && !self.occluded,
            self.window_focused,
        );
        self.lifecycle.move_to(target);
    }

    /// Android's backend delivers none of the desktop facts, so the owner is driven only by the
    /// Activity callbacks (`apply_lifecycle_event`). Deriving here would move a paused window back to
    /// `STARTED` on the next pass.
    #[cfg(target_os = "android")]
    pub(crate) fn sync_lifecycle(&mut self) {}

    /// Apply one Activity lifecycle callback to this window.
    ///
    /// On Android the Activity is the authority, so this is the only path that moves the owner there;
    /// `sync_lifecycle` deliberately does nothing on that platform (the desktop facts it reads are not
    /// delivered by Android's window backend, and deriving from them would fight this).
    pub(crate) fn apply_lifecycle_event(
        &mut self,
        event: crate::runtime::lifecycle::LifecycleEvent,
    ) {
        use crate::runtime::lifecycle::LifecycleEvent;
        // A recreated Activity starts a new lifecycle on the same window. `Destroyed` is otherwise
        // terminal, so without this the window would never regain working effects.
        if event == LifecycleEvent::Create {
            self.lifecycle.restart();
        }
        match event {
            LifecycleEvent::Start | LifecycleEvent::Resume => self.revealed = true,
            LifecycleEvent::Stop | LifecycleEvent::Destroy => self.revealed = false,
            LifecycleEvent::Create | LifecycleEvent::Pause => {}
        }
        crate::runtime::lifecycle::android::apply(&self.lifecycle, event);
    }

    /// Record platform focus and move the lifecycle state accordingly.
    pub(crate) fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.sync_lifecycle();
    }

    /// Record platform occlusion (hidden, minimised, off-desktop) and move accordingly.
    pub(crate) fn set_occluded(&mut self, occluded: bool) {
        let was_occluded = self.occluded;
        self.occluded = occluded;
        self.sync_lifecycle();
        if !occluded && !self.clock.render_disabled {
            if let Some(ref mut sw) = self.skia_window {
                if was_occluded || sw.renderer_occluded() {
                    sw.clear_occluded();
                    self.clock.force_redraw = true;
                    sw.request_redraw();
                }
            }
        }
    }

    pub(crate) fn new(
        content: Box<dyn Fn(&mut ComposeCtx)>,
        width: f32,
        height: f32,
        theme: crate::theme::ThemeColors,
    ) -> Self {
        // A window built without a `Window` node: its palette is whatever the caller passed, so the intent
        // is that palette (nothing to follow), and its type scale is the default.
        let theme = WindowThemeState::from_theme(theme);
        let insets = crate::window::insets::WindowInsetsController::new();
        let mut composer = Composer::new();
        composer.set_window_insets(insets.clone());
        PerWindow {
            composer,
            insets,
            #[cfg(target_os = "windows")]
            shell_window: None,
            skia_window: None,
            width,
            height,
            scale_factor: 1.0,
            transparent: false,
            focused_id: None,
            content,
            window_size_state: std::cell::RefCell::new(None),
            window_size_backchannel: std::cell::RefCell::new(None),
            on_close: None,
            created_id: None,
            lifecycle: crate::runtime::lifecycle::LifecycleOwner::default(),
            occluded: false,
            revealed: false,
            window_focused: false,
            was_animating: false,
            saveable_key: None,
            persist_key: None,
            owner: None,
            creation_order: NEXT_WINDOW_ORDER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            theme,
            focused_slot_key: None,
            captured_focus: None,
            drag_and_drop: Default::default(),
            focus_restore: std::collections::HashMap::new(),
            focus_restore_generation: 0,
            focus_restore_present: std::collections::HashSet::new(),
            input: GestureState::default(),
            wheel: WheelPager::default(),
            overlay: OverlayHost::default(),
            role: WindowRole::RootOrChild,
            pending_native_overlays: Vec::new(),
            native_popup_restore_focus: false,
            native_popup_presented: false,
            clock: FrameClock::default(),
            modifiers: Default::default(),
            hovered_slots: std::collections::HashSet::new(),
            cursor_icon: crate::input::PointerIcon::DEFAULT,
            pressed_interaction: None,
            focused_interaction_slot: None,
        }
    }
    pub(crate) fn created_id(&self) -> Option<u64> {
        self.created_id
    }

    /// Focus sync: when `focused_slot_key` changes, emit Unfocus for the old focused node and
    /// Focus for the new one (called after layout, once recomposition has refreshed the flags).
    pub(crate) fn sync_focus_interaction(&mut self) {
        let new_slot = self.focused_slot_key;
        if new_slot == self.focused_interaction_slot {
            return;
        }
        if let Some(old) = self.focused_interaction_slot.take() {
            let nodes = self.composer.arena_nodes();
            if let Some(r) = self.composer.layout_root_idx()
                && let Some(nid) = crate::layout::node::find_node_id_by_slot_key(nodes, r, old)
                && let Some(idx) = crate::layout::node::find_node_by_id(nodes, r, nid)
                && let Some(src) = nodes[idx].modifier.focusable_interaction()
            {
                src.emit_unfocus();
            }
        }
        if let Some(new) = new_slot {
            let nodes = self.composer.arena_nodes();
            if let Some(r) = self.composer.layout_root_idx()
                && let Some(nid) = crate::layout::node::find_node_id_by_slot_key(nodes, r, new)
                && let Some(idx) = crate::layout::node::find_node_by_id(nodes, r, nid)
                && let Some(src) = nodes[idx].modifier.focusable_interaction()
            {
                src.emit_focus();
                self.focused_interaction_slot = Some(new);
            }
        }
    }

    /// Overlay focus interaction sync (mirrors sync_focus_interaction against the
    /// overlay arenas): without it, overlay inputs never report is_focused() —
    /// no cursor, no blink, no focused colors. Tracks (overlay id, slot); called
    /// after layout_overlays (slot resolution needs overlay layout done).
    /// Deliver `on_focus_changed` callbacks after this frame's focus sync (main tree + overlays).
    pub(crate) fn dispatch_focus_changed(&mut self) {
        // The capture is a per-window fact; every arena reports it so a node knows whether its own
        // focus is being held by a capture.
        let captured = self.captured_focus;
        if let Some(root) = self.composer.layout_root_idx() {
            crate::layout::node::dispatch_focus_changed(
                self.composer.arena_nodes_mut(),
                root,
                captured,
            );
        }
        for ov in self.overlay.layers.iter_mut() {
            if let Some(root) = ov.composer.layout_root_idx() {
                crate::layout::node::dispatch_focus_changed(
                    ov.composer.arena_nodes_mut(),
                    root,
                    captured,
                );
            }
        }
    }

    /// Remember the focused descendant of every `focusRestorer()` subtree, and restore it when the
    /// subtree comes back with nothing focused inside.
    ///
    /// Keyed by the restorer node's `slot_key`, which is what survives a removal: a screen returning
    /// from navigation rebuilds its nodes with the same slots, so the entry still points inside it.
    pub(crate) fn sync_focus_restorers(&mut self) {
        // A capture freezes focus: restoring into it would be the very steal the capture exists to
        // prevent.
        if self.captured_focus.is_some() {
            return;
        }
        let mut present_now: std::collections::HashSet<u64> = std::collections::HashSet::new();
        let mut restore = std::mem::take(&mut self.focus_restore);
        self.focus_restore_generation = self.focus_restore_generation.wrapping_add(1);
        let generation = self.focus_restore_generation;
        let overlay = keyboard_scope(self);
        // The page is restored only while it OWNS the keyboard and has no focus at all: an overlay
        // owning focus means the page is out of reach, and a focused node means the slot-key
        // restore in the frame already placed it deliberately.
        if let Some(root) = self.composer.layout_root_idx() {
            // Seed from the CURRENT focus: the pass only writes when it restores, and starting from
            // `None` would clear the window's focus on every frame that did not restore (which is
            // what made the arrow keys stop moving: they read `focused_id` as the starting node).
            let mut focused = self.focused_id;
            let mut slot = self.focused_slot_key;
            let can_restore = overlay.is_none();
            Self::sync_restorers_in(
                self.composer.arena_nodes_mut(),
                root,
                &mut restore,
                generation,
                &self.focus_restore_present,
                can_restore,
                &mut present_now,
                &mut focused,
                &mut slot,
            );
            self.focused_id = focused;
            self.focused_slot_key = slot;
            if let Some(fid) = self.focused_id {
                self.apply_ime_for_focus_in(None, Some(fid));
            }
        }
        if let Some(i) = overlay {
            let ov = &mut self.overlay.layers[i];
            if let Some(root) = ov.composer.layout_root_idx() {
                let can_restore = true;
                let mut focused = ov.focused_id;
                let mut slot = ov.focused_slot_key;
                Self::sync_restorers_in(
                    ov.composer.arena_nodes_mut(),
                    root,
                    &mut restore,
                    generation,
                    &self.focus_restore_present,
                    can_restore,
                    &mut present_now,
                    &mut focused,
                    &mut slot,
                );
                ov.focused_id = focused;
                ov.focused_slot_key = slot;
            }
        }
        // A restorer subtree can be gone for a long time (a screen off the back stack). Ten seconds
        // of frames is long enough to return to it and short enough to keep the map bounded.
        let current = self.focus_restore_generation;
        restore.retain(|_, (_, seen)| current.wrapping_sub(*seen) <= 600);
        self.focus_restore = restore;
        self.focus_restore_present = present_now;
    }

    fn sync_restorers_in(
        nodes: &mut Vec<crate::layout::node::LayoutNode>,
        root: usize,
        restore: &mut std::collections::HashMap<u64, (u64, u64)>,
        generation: u64,
        previous: &std::collections::HashSet<u64>,
        can_restore: bool,
        present_now: &mut std::collections::HashSet<u64>,
        focused_id: &mut Option<u64>,
        focused_slot_key: &mut Option<u64>,
    ) {
        let mut restorers = Vec::new();
        crate::layout::node::collect_focus_restorers(nodes, root, &mut restorers);
        for restorer in restorers {
            let key = nodes[restorer].slot_key;
            present_now.insert(key);
            match crate::layout::node::focused_descendant(nodes, restorer) {
                Some(focused) => {
                    let slot = nodes[focused].slot_key;
                    restore.insert(key, (slot, generation));
                }
                None => {
                    // A restore belongs to a RE-ENTRY: the restorer was absent last frame and is back
                    // now. A subtree that stayed present must not take focus on its own, or a cleared
                    // focus (Escape) would be restored on the very next frame.
                    if !can_restore || previous.contains(&key) {
                        continue;
                    }
                    let Some(&(slot, _)) = restore.get(&key) else {
                        continue;
                    };
                    let Some(target) =
                        crate::layout::node::find_node_id_by_slot_key(nodes, restorer, slot)
                    else {
                        continue;
                    };
                    if crate::layout::node::focus_node_by_id(nodes, root, target) {
                        *focused_id = Some(target);
                        *focused_slot_key = Some(slot);
                    }
                }
            }
        }
    }

    pub(crate) fn sync_overlay_focus_interaction(&mut self) {
        let cur: Option<(u64, u64)> = (0..self.overlay.layers.len()).rev().find_map(|i| {
            let ov = &self.overlay.layers[i];
            if ov.closing {
                return None;
            }
            ov.focused_slot_key.map(|s| (ov.id, s))
        });
        if cur == self.overlay.focused_interaction {
            return;
        }
        if let Some((old_id, old_slot)) = self.overlay.focused_interaction.take()
            && let Some(ov) = self.overlay.layers.iter().find(|o| o.id == old_id)
        {
            let nodes = ov.composer.arena_nodes();
            if let Some(r) = ov.composer.layout_root_idx()
                && let Some(nid) = crate::layout::node::find_node_id_by_slot_key(nodes, r, old_slot)
                && let Some(idx) = crate::layout::node::find_node_by_id(nodes, r, nid)
                && let Some(src) = nodes[idx].modifier.focusable_interaction()
            {
                src.emit_unfocus();
            }
        }
        if let Some((id, slot)) = cur
            && let Some(ov) = self.overlay.layers.iter().find(|o| o.id == id)
        {
            let nodes = ov.composer.arena_nodes();
            if let Some(r) = ov.composer.layout_root_idx()
                && let Some(nid) = crate::layout::node::find_node_id_by_slot_key(nodes, r, slot)
                && let Some(idx) = crate::layout::node::find_node_by_id(nodes, r, nid)
                && let Some(src) = nodes[idx].modifier.focusable_interaction()
            {
                src.emit_focus();
                self.overlay.focused_interaction = Some((id, slot));
            }
        }
    }

    /// Sync the IME switch to the given focused node (shared by Tab, the arrow keys, Escape and
    /// focus requests) — the framework only forwards mechanically: the IME is enabled when the
    /// node declares an `ime_callback`, and disabled otherwise.
    pub(crate) fn apply_ime_for_focus(&self, fid: Option<u64>) {
        self.apply_ime_for_focus_in(None, fid);
    }

    /// IME for a node in a SPECIFIC arena (`None` = the main tree).
    ///
    /// The arena has to be named: node ids are unique across arenas, so an overlay node id resolved
    /// against the main arena finds nothing and yields "no IME" — measured as the arrow keys turning
    /// the IME off while moving focus inside a dialog's text field.
    pub(crate) fn apply_ime_for_focus_in(&self, overlay: Option<usize>, fid: Option<u64>) {
        let root = match overlay {
            Some(i) => self
                .overlay
                .layers
                .get(i)
                .and_then(|ov| ov.composer.layout_root_idx()),
            None => self.composer.layout_root_idx(),
        };
        let wants_ime = match (root, fid) {
            (Some(r), Some(fid)) => {
                let nodes = match overlay {
                    Some(i) => self.overlay.layers[i].composer.arena_nodes(),
                    None => self.composer.arena_nodes(),
                };
                crate::layout::node::find_node_by_id(nodes, r, fid)
                    .map(|idx| node_or_descendant_wants_ime(nodes, idx))
                    .unwrap_or(false)
            }
            _ => false,
        };
        if let Some(ref sw) = self.skia_window {
            set_ime_enabled(sw, wants_ime);
        }
    }

    /// Re-query the refresh rate of the display this window is on and update the frame interval
    /// (follows the window across screens). Moved/ScaleFactorChanged fire in bursts, so this is
    /// debounced to 300ms; a failed query keeps the old value (a transient failure must not
    /// downgrade a high-refresh display to 60fps).
    pub(crate) fn refresh_frame_interval(&mut self) {
        const RECHECK_MIN: std::time::Duration = std::time::Duration::from_millis(300);
        let now = std::time::Instant::now();
        if now.duration_since(self.clock.last_refresh_check) < RECHECK_MIN {
            let due = self.clock.last_refresh_check + RECHECK_MIN;
            self.clock.pending_refresh_check_at = Some(match self.clock.pending_refresh_check_at {
                Some(existing) => existing.min(due),
                None => due,
            });
            return;
        }
        self.run_refresh_interval_check(now);
    }

    /// Run a scheduled trailing refresh-rate check if its deadline has elapsed.
    pub(crate) fn poll_pending_refresh_check(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        let due = self.clock.pending_refresh_check_at?;
        if now >= due {
            self.run_refresh_interval_check(now);
            self.clock.pending_refresh_check_at
        } else {
            Some(due)
        }
    }

    fn run_refresh_interval_check(&mut self, now: std::time::Instant) {
        self.clock.pending_refresh_check_at = None;
        self.clock.last_refresh_check = now;
        let Some(ref sw) = self.skia_window else {
            return;
        };
        let Some(interval) = current_frame_interval(sw) else {
            return;
        };
        if interval != self.clock.frame_interval {
            debug_log!(
                "[refresh] frame_interval {:?} -> {:?}",
                self.clock.frame_interval,
                interval
            );
            self.clock.frame_interval = interval;
            self.clock.next_frame_deadline = rephase_deadline_for_interval(
                self.clock.next_frame_deadline,
                self.clock.last_render_time,
                now,
                interval,
            );
            self.clock.last_request_time = now.checked_sub(interval).unwrap_or(now);
            if let Some(ref sw) = self.skia_window {
                sw.request_redraw();
            }
        }
    }

    /// Fire a deferred tap (Compose delays onTap until the double-tap window ends when onDoubleTap
    /// exists). Called on timeout or when another node is pressed; component-local coordinates are
    /// resolved against the current layout tree.
    pub(crate) fn fire_pending_tap(&mut self, t: crate::input::gesture::PendingTap) {
        let action = crate::input::gesture::GestureAction::Tap(t.pos);
        // A deferred tap belongs to the arena its node was pressed in (main tree or that popup's
        // layer), and its `pos` is layer-local for a popup — the space the tracker recorded it in.
        match t.overlay_id {
            None => {
                let nodes = self.composer.arena_nodes();
                let Some(r) = self.composer.layout_root_idx() else {
                    return;
                };
                fire_gesture_action(nodes, r, t.slot_key, action);
            }
            Some(id) => {
                let Some(i) = self.overlay.layers.iter().position(|o| o.id == id) else {
                    return;
                };
                let ov = &self.overlay.layers[i];
                let nodes = ov.composer.arena_nodes();
                let Some(r) = ov.composer.layout_root_idx() else {
                    return;
                };
                fire_gesture_action(nodes, r, t.slot_key, action);
            }
        }
        if let Some(ref sw) = self.skia_window {
            sw.request_redraw();
        }
    }

    /// Escape: close the topmost overlay, or — with no overlay open — drop the page's focus.
    ///
    /// The one implementation, called by the real `KeyboardInput` path and by the debug server's
    /// `k Escape`: this branch used to exist twice, and the copy kept the old "always clear focus"
    /// rule, so a keyboard round trip driven over the debug server measured behaviour the framework
    /// no longer had.
    ///
    /// Closing an overlay does NOT touch the page's focus: the page keeps it while the overlay owns
    /// the keyboard (see `claim_keyboard_for_overlay`), so a keyboard user who opened a panel and
    /// dismissed it is still where they were instead of having to tab back. Clearing the focus is
    /// what Escape does when there is nothing to close (the collapsed field loses its ring).
    pub(crate) fn escape_key(&mut self) -> bool {
        // A drag in flight takes Escape first: cancel it and leave focus, overlays and the back
        // dispatcher untouched (the drag is the most transient thing on screen).
        if self.drag_and_drop.cancel() {
            if let Some(ref sw) = self.skia_window {
                sw.request_redraw();
            }
            return true;
        }
        // With no open overlay, a page-level back handler gets Escape first. Overlay dismissal keeps
        // its existing begin-close path below so the exit animation still plays.
        if self.overlay.layers.iter().all(|overlay| overlay.closing)
            && self
                .composer
                .back_dispatcher()
                .dispatch(crate::back::BackUpdate::Completed)
        {
            return true;
        }
        if let Some(i) = self.overlay.layers.iter().rposition(|o| !o.closing) {
            // A dismissal is a REQUEST: the component hides itself in `on_dismiss` and flips the
            // caller's `visible`. With no handler nobody can complete it, and starting one anyway
            // faded the overlay out only to have the deadline hand it back — the key is left to the
            // overlay's own handlers instead (a component that wants Escape can still see it).
            if self.overlay.layers[i].on_dismiss.is_none() {
                return false;
            }
            // `dismissOnBackPress = false` SWALLOWS the key. This is a deliberate divergence, and the
            // reason is structural rather than a quote: Compose runs a dialog in its OWN window, so
            // with the flag false its `onKeyUp` simply falls through to `super` (`BasicEdgeToEdge
            // Dialog.android.kt:227,235`) and there is no page behind to reach anyway. winia draws the
            // dialog as an overlay over the live page, so letting the key through would hand an Escape
            // the dialog deliberately kept to the page under its scrim — where it would clear that
            // page's focus. (Note that `AlertDialog` does not even go through
            // `BasicEdgeToEdgeDialog`: it reaches `androidx.compose.ui.window.Dialog` via
            // `DefaultBasicAlertDialogOverride`, `AlertDialog.kt:165-172`.)
            //
            // Ordering matters and is not an accident: with no `on_dismiss_request` there is nothing
            // for a dismissal to ask, so the handler check above wins and the key is left alone even
            // when this flag is off.
            if !self.overlay.layers[i].dismiss_on_back_press {
                return true;
            }
            let id = self.overlay.layers[i].id;
            // A content that owns its exit gets the request and nothing else: the bottom sheet slides down
            // first and only then flips the caller's `visible`, which stops composing the overlay and
            // removes it. Starting the host's own exit fade here made the panel fade out where it stood
            // (the overlap the bottom sheet's module doc recorded) — Compose has no flag for this because
            // `onDismissRequest` is always the caller's to complete.
            if self.overlay.layers[i].dismiss_defers_to_content {
                if let Some(cb) = self.overlay.layers[i].on_dismiss.clone() {
                    cb();
                }
                return true;
            }
            begin_overlay_close(self, id);
            return true;
        }
        if self.focused_id.is_some() {
            if let Some(r) = self.composer.layout_root_idx() {
                crate::layout::node::clear_focus(self.composer.arena_nodes_mut(), r);
            }
            self.focused_id = None;
            self.focused_slot_key = None;
            // After Escape clears focus, turn the IME off (so it is not left enabled).
            self.apply_ime_for_focus(None);
            return true;
        }
        false
    }

    /// Tab / Shift+Tab: move focus one step inside whichever arena owns the keyboard.
    ///
    /// The arena is chosen by [`keyboard_scope`] — an overlay that already holds focus keeps it, else
    /// the topmost overlay that declares itself a focus scope takes the key, else the main tree. This
    /// is the ONE implementation: the real `KeyboardInput` path and the debug server's `k Tab` both
    /// call it, because a second copy of the rule silently goes stale (it did: the debug copy kept
    /// walking the main tree after this rule changed, so a UI test driving Tab over the debug server
    /// measured the copy, not the framework).
    /// Restore the focus that `focused_slot_key` identifies after a recomposition.
    ///
    /// A node that can no longer take focus (or disappeared) must also have the arena flags cleared:
    /// setting only `focused_id`/the slot to None leaves the tree with a focus ring and a
    /// semantics "focused" node that the window does not know about.
    pub(crate) fn restore_focus_by_slot_key(&mut self) {
        let Some(slot_key) = self.focused_slot_key else {
            return;
        };
        let Some(r) = self.composer.layout_root_idx() else {
            return;
        };
        let nodes = self.composer.arena_nodes_mut();
        let restored =
            crate::layout::node::find_node_id_by_slot_key(nodes, r, slot_key).map(|new_id| {
                (
                    new_id,
                    crate::layout::node::focus_node_by_id(nodes, r, new_id),
                )
            });
        match restored {
            Some((new_id, true)) => {
                self.focused_id = Some(new_id);
                debug_log!("[focus] restored by slot_key id={}", new_id);
            }
            _ => {
                crate::layout::node::clear_focus(nodes, r);
                self.focused_id = None;
                self.focused_slot_key = None;
            }
        }
    }

    pub(crate) fn tab_move_focus(&mut self, shift: bool) {
        let _ = self.focus_move(if shift {
            crate::focus::FocusDirection::Previous
        } else {
            crate::focus::FocusDirection::Next
        });
    }

    /// The single executor behind Tab, the arrow keys, the debug server and `FocusManager`.
    ///
    /// Everything focus-related goes through here so a rule can only be implemented once: sequential
    /// movement, the geometric search, and entering or leaving a focus group.
    pub(crate) fn focus_move(&mut self, direction: crate::focus::FocusDirection) -> bool {
        use crate::focus::FocusDirection;
        // A capture freezes focus: Compose refuses other moves while one is held.
        if self.captured_focus.is_some() {
            return false;
        }
        let overlay = keyboard_scope(self);
        let from = self.focused_in(overlay);

        // 1. An explicit target for this direction wins over any search (Compose resolves
        //    `focusProperties { next/left/enter/... }` before geometry).
        if let Some(from) = from
            && let Some(target) = self.directed_target_in(overlay, from, direction)
            && self.focus_by_requester(overlay, target)
        {
            return true;
        }

        let moved = match direction {
            FocusDirection::Next => self.tab_move_focus_impl(false),
            FocusDirection::Previous => self.tab_move_focus_impl(true),
            FocusDirection::Left => self.focus_move_directional(FocusDir::Left),
            FocusDirection::Right => self.focus_move_directional(FocusDir::Right),
            FocusDirection::Up => self.focus_move_directional(FocusDir::Up),
            FocusDirection::Down => self.focus_move_directional(FocusDir::Down),
            FocusDirection::In => self.focus_move_group(true),
            FocusDirection::Out => self.focus_move_group(false),
            // Enter/Exit had their only meaning in step 1; without a declared target there is
            // nowhere to go, which is the same answer Compose gives.
            FocusDirection::Enter | FocusDirection::Exit => false,
        };

        // 2. `exit`: focus left this node's subtree, so the node's exit target takes over.
        if moved
            && let (Some(from), Some(to)) = (from, self.focused_in(overlay))
            && to != from
            && !self.is_within(overlay, from, to)
            && let Some(exit) = self.exit_target_in(overlay, from)
            && self.focus_by_requester(overlay, exit)
        {
            return true;
        }

        // 3. `enter`: the node that just received focus may forward it once.
        if moved
            && let Some(to) = self.focused_in(overlay)
            && let Some(enter) = self.enter_target_in(overlay, to)
            && enter != to
        {
            self.focus_by_requester(overlay, enter);
        }

        moved
    }

    /// The id of the focused node in the keyboard scope.
    fn focused_in(&self, overlay: Option<usize>) -> Option<u64> {
        match overlay {
            Some(i) => self.overlay.layers[i].focused_id,
            None => self.focused_id,
        }
    }

    /// Whether `id` lives inside the subtree of `ancestor_id` in the keyboard scope's arena.
    fn is_within(&self, overlay: Option<usize>, ancestor_id: u64, id: u64) -> bool {
        let (nodes, root) = match overlay {
            Some(i) => (
                self.overlay.layers[i].composer.arena_nodes(),
                self.overlay.layers[i].composer.layout_root_idx(),
            ),
            None => (self.composer.arena_nodes(), self.composer.layout_root_idx()),
        };
        let Some(root) = root else {
            return false;
        };
        let Some(ancestor) = crate::layout::node::find_node_by_id(nodes, root, ancestor_id) else {
            return false;
        };
        crate::layout::node::find_node_by_id(nodes, ancestor, id).is_some()
    }

    fn directed_target_in(
        &self,
        overlay: Option<usize>,
        from_id: u64,
        direction: crate::focus::FocusDirection,
    ) -> Option<u64> {
        let (nodes, root) = self.scope_arena(overlay);
        let root = root?;
        crate::layout::node::directed_target(nodes, root, from_id, direction)
    }

    fn exit_target_in(&self, overlay: Option<usize>, from_id: u64) -> Option<u64> {
        let (nodes, root) = self.scope_arena(overlay);
        let root = root?;
        crate::layout::node::exit_target(nodes, root, from_id)
    }

    fn enter_target_in(&self, overlay: Option<usize>, to_id: u64) -> Option<u64> {
        let (nodes, root) = self.scope_arena(overlay);
        let root = root?;
        crate::layout::node::enter_target(nodes, root, to_id)
    }

    /// The keyboard scope's arena and root, or an empty selection when there is none.
    fn scope_arena(
        &self,
        overlay: Option<usize>,
    ) -> (&[crate::layout::node::LayoutNode], Option<usize>) {
        match overlay {
            Some(i) => (
                self.overlay.layers[i].composer.arena_nodes(),
                self.overlay.layers[i].composer.layout_root_idx(),
            ),
            None => (self.composer.arena_nodes(), self.composer.layout_root_idx()),
        }
    }

    /// The focus properties of `id`, when the node declares any.
    fn focus_properties_in(
        &self,
        overlay: Option<usize>,
        id: u64,
    ) -> Option<crate::focus::FocusProperties> {
        let (nodes, root) = match overlay {
            Some(i) => (
                self.overlay.layers[i].composer.arena_nodes(),
                self.overlay.layers[i].composer.layout_root_idx(),
            ),
            None => (self.composer.arena_nodes(), self.composer.layout_root_idx()),
        };
        let root = root?;
        let idx = crate::layout::node::find_node_by_id(nodes, root, id)?;
        nodes[idx].modifier.focus_properties_of()
    }

    /// Focus the node carrying `requester_id`, refusing when it is missing or cannot focus.
    fn focus_by_requester(&mut self, overlay: Option<usize>, requester_id: u64) -> bool {
        // The root index comes first so the arena borrow stays exclusive below.
        let root = match overlay {
            Some(i) => self.overlay.layers[i].composer.layout_root_idx(),
            None => self.composer.layout_root_idx(),
        };
        let Some(root) = root else {
            return false;
        };
        let nodes = match overlay {
            Some(i) => self.overlay.layers[i].composer.arena_nodes_mut(),
            None => self.composer.arena_nodes_mut(),
        };
        let Some(target) =
            crate::layout::node::find_node_id_by_focus_requester(nodes, root, requester_id)
        else {
            return false;
        };
        let slot = {
            if !crate::layout::node::focus_node_by_id(nodes, root, target) {
                return false;
            }
            crate::layout::node::find_node_by_id(nodes, root, target).map(|idx| nodes[idx].slot_key)
        };
        match overlay {
            Some(i) => {
                self.overlay.layers[i].focused_id = Some(target);
                self.overlay.layers[i].focused_slot_key = slot;
            }
            None => {
                self.focused_id = Some(target);
                self.focused_slot_key = slot;
            }
        }
        self.apply_ime_for_focus(Some(target));
        self.reveal_focused();
        true
    }

    /// `In`: the first focusable inside the nearest focus group; `Out`: the first outside it.
    ///
    /// Compose's `FocusDirection.In/Out` move across a group boundary rather than by geometry, which
    /// is what makes them usable in a grid where every cell is adjacent in all four directions.
    fn focus_move_group(&mut self, into: bool) -> bool {
        let overlay = keyboard_scope(self);
        let (current, root) = match overlay {
            Some(i) => (
                self.overlay.layers[i].focused_id,
                self.overlay.layers[i].composer.layout_root_idx(),
            ),
            None => (self.focused_id, self.composer.layout_root_idx()),
        };
        let (Some(fid), Some(r)) = (current, root) else {
            return false;
        };
        let target = {
            let nodes = match overlay {
                Some(i) => self.overlay.layers[i].composer.arena_nodes(),
                None => self.composer.arena_nodes(),
            };
            let Some(group) = crate::layout::node::nearest_group_ancestor(nodes, r, fid) else {
                return false;
            };
            if into {
                crate::layout::node::first_focusable_in_subtree(nodes, group)
                    .filter(|id| *id != fid)
            } else {
                crate::layout::node::first_focusable_outside(nodes, r, group)
            }
        };
        let Some(target) = target else {
            return false;
        };
        let slot = {
            let nodes = match overlay {
                Some(i) => self.overlay.layers[i].composer.arena_nodes_mut(),
                None => self.composer.arena_nodes_mut(),
            };
            crate::layout::node::clear_focus(nodes, r);
            if !crate::layout::node::set_focus_by_id(nodes, r, target) {
                return false;
            }
            crate::layout::node::find_node_by_id(nodes, r, target).map(|idx| nodes[idx].slot_key)
        };
        match overlay {
            Some(i) => {
                self.overlay.layers[i].focused_id = Some(target);
                self.overlay.layers[i].focused_slot_key = slot;
            }
            None => {
                self.focused_id = Some(target);
                self.focused_slot_key = slot;
            }
        }
        self.apply_ime_for_focus(Some(target));
        self.reveal_focused();
        true
    }

    /// Clear focus in the keyboard scope; `force` is required while a capture is held.
    pub(crate) fn clear_focus_command(&mut self, force: bool) {
        if self.captured_focus.is_some() && !force {
            return;
        }
        if force {
            self.captured_focus = None;
        }
        match keyboard_scope(self) {
            Some(i) => {
                if let Some(r) = self.overlay.layers[i].composer.layout_root_idx() {
                    crate::layout::node::clear_focus(
                        self.overlay.layers[i].composer.arena_nodes_mut(),
                        r,
                    );
                }
                self.overlay.layers[i].focused_id = None;
                self.overlay.layers[i].focused_slot_key = None;
            }
            None => {
                if let Some(r) = self.composer.layout_root_idx() {
                    crate::layout::node::clear_focus(self.composer.arena_nodes_mut(), r);
                }
                self.focused_id = None;
                self.focused_slot_key = None;
            }
        }
        self.apply_ime_for_focus(None);
    }

    /// Apply a capture or free command.
    pub(crate) fn apply_capture_command(&mut self, command: crate::focus::FocusCommand) {
        let overlay = keyboard_scope(self);
        match command {
            crate::focus::FocusCommand::Capture(id) => {
                // Capturing with a requester no node carries would freeze focus forever, and
                // Compose treats an uninitialized requester as a programming error; ignore it
                // with a log instead of wedging the window.
                if self.requester_in_scope(overlay, id) {
                    self.captured_focus = Some(id);
                } else {
                    debug_log!("[focus] capture ignored: no node carries requester {id}");
                }
            }
            // Only the holder may release its own capture; a stray free from another node must
            // not hand focus back to the page behind a popup.
            crate::focus::FocusCommand::Free(id) => {
                if self.captured_focus == Some(id) {
                    self.captured_focus = None;
                }
            }
            _ => {}
        }
    }

    /// Drop a capture whose requester no longer resolves — the node was removed (a popup closed
    /// without freeing), so keeping it would refuse every future focus move.
    pub(crate) fn release_stale_capture(&mut self) {
        let Some(id) = self.captured_focus else {
            return;
        };
        let overlay = keyboard_scope(self);
        if !self.requester_in_scope(overlay, id) {
            self.captured_focus = None;
            debug_log!("[focus] capture released: requester {id} is gone");
        }
    }

    /// Whether a node in the keyboard scope carries `requester_id`.
    fn requester_in_scope(&self, overlay: Option<usize>, requester_id: u64) -> bool {
        let (nodes, root) = self.scope_arena(overlay);
        let Some(root) = root else {
            return false;
        };
        crate::layout::node::find_node_id_by_focus_requester(nodes, root, requester_id).is_some()
    }

    /// Sequential traversal; returns whether focus actually moved (it does not when nothing is
    /// focusable, and the caller must not claim a move happened).
    fn tab_move_focus_impl(&mut self, shift: bool) -> bool {
        let before = match keyboard_scope(self) {
            Some(i) => self.overlay.layers[i].focused_id,
            None => self.focused_id,
        };
        if let Some(i) = keyboard_scope(self) {
            let (new_id, new_slot, want_ime) = {
                let ov = &mut self.overlay.layers[i];
                match ov.composer.layout_root_idx() {
                    Some(r) => {
                        let nodes = ov.composer.arena_nodes_mut();
                        if shift {
                            focus_prev(nodes, r);
                        } else {
                            focus_next(nodes, r);
                        }
                        let fid = crate::layout::node::get_focus_id(nodes, r);
                        let (slot, want) = fid
                            .and_then(|f| crate::layout::node::find_node_by_id(nodes, r, f))
                            .map(|idx| {
                                (
                                    nodes[idx].slot_key,
                                    node_or_descendant_wants_ime(nodes, idx),
                                )
                            })
                            .unwrap_or((0, false));
                        (fid, fid.map(|_| slot), want)
                    }
                    None => (None, None, false),
                }
            };
            self.overlay.layers[i].focused_id = new_id;
            self.overlay.layers[i].focused_slot_key = new_slot;
            if let Some(ref sw) = self.skia_window {
                set_ime_enabled(sw, want_ime);
            }
        } else {
            let (new_id, new_slot) = self
                .composer
                .layout_root_idx()
                .map(|r| {
                    let nodes = self.composer.arena_nodes_mut();
                    if shift {
                        focus_prev(nodes, r);
                    } else {
                        focus_next(nodes, r);
                    }
                    let id = crate::layout::node::get_focus_id(nodes, r);
                    let slot = id.and_then(|fid| {
                        crate::layout::node::find_node_by_id(nodes, r, fid)
                            .map(|idx| nodes[idx].slot_key)
                    });
                    (id, slot)
                })
                .unwrap_or((None, None));
            self.focused_id = new_id;
            self.focused_slot_key = new_slot;
            self.apply_ime_for_focus(new_id);
        }
        self.reveal_focused();
        let after = match keyboard_scope(self) {
            Some(i) => self.overlay.layers[i].focused_id,
            None => self.focused_id,
        };
        after != before
    }

    /// Scroll the newly focused node into view. Compose's focus owner does this on every focus move;
    /// without it an arrow-key user can focus a row the viewport does not show.
    ///
    /// The keyboard-owning overlay is checked first (its arena owns focus while it is up), then the
    /// page - the same precedence `keyboard_scope` uses for keys.
    pub(crate) fn reveal_focused(&mut self) {
        if let Some(i) = keyboard_scope(self) {
            let ov = &mut self.overlay.layers[i];
            let (Some(root), Some(fid)) = (ov.composer.layout_root_idx(), ov.focused_id) else {
                return;
            };
            let nodes = ov.composer.arena_nodes_mut();
            if let Some(idx) = crate::layout::node::find_node_by_id(nodes, root, fid) {
                crate::layout::relocation::reveal_node(nodes, root, idx);
            }
            return;
        }
        let (Some(_root), Some(_fid)) = (self.composer.layout_root_idx(), self.focused_id) else {
            return;
        };
    }

    /// Focus one node id from UIA / any non-keyboard entry point: same bookkeeping as Tab (the
    /// single-focus invariant, `focused_id`/`focused_slot_key` and IME), and the target's arena is
    /// resolved (main first, then overlays topmost-first) instead of always assuming the page.
    pub(crate) fn focus_by_node_id(&mut self, node_id: u64) -> bool {
        if let Some(root) = self.composer.layout_root_idx() {
            let (ok, slot) = {
                let nodes = self.composer.arena_nodes_mut();
                let ok = crate::layout::node::focus_node_by_id(nodes, root, node_id);
                let slot = if ok {
                    crate::layout::node::find_node_by_id(nodes, root, node_id)
                        .map(|idx| nodes[idx].slot_key)
                } else {
                    None
                };
                (ok, slot)
            };
            if ok {
                self.focused_id = Some(node_id);
                self.focused_slot_key = slot;
                for ov in self.overlay.layers.iter_mut() {
                    if ov.focused_id.is_some() {
                        if let Some(r) = ov.composer.layout_root_idx() {
                            crate::layout::node::clear_focus(ov.composer.arena_nodes_mut(), r);
                        }
                        ov.focused_id = None;
                        ov.focused_slot_key = None;
                    }
                }
                self.apply_ime_for_focus(Some(node_id));
                self.reveal_focused();
                return true;
            }
        }
        for i in (0..self.overlay.layers.len()).rev() {
            let Some(root) = self.overlay.layers[i].composer.layout_root_idx() else {
                continue;
            };
            let (ok, slot, want_ime) = {
                let ov = &mut self.overlay.layers[i];
                let nodes = ov.composer.arena_nodes_mut();
                let ok = crate::layout::node::focus_node_by_id(nodes, root, node_id);
                let idx = if ok {
                    crate::layout::node::find_node_by_id(nodes, root, node_id)
                } else {
                    None
                };
                let slot = idx.map(|j| nodes[j].slot_key);
                let want = idx
                    .map(|j| node_or_descendant_wants_ime(nodes, j))
                    .unwrap_or(false);
                (ok, slot, want)
            };
            if ok {
                self.overlay.layers[i].focused_id = Some(node_id);
                self.overlay.layers[i].focused_slot_key = slot;
                if let Some(r) = self.composer.layout_root_idx() {
                    crate::layout::node::clear_focus(self.composer.arena_nodes_mut(), r);
                }
                self.focused_id = None;
                self.focused_slot_key = None;
                for j in 0..self.overlay.layers.len() {
                    if j == i || self.overlay.layers[j].focused_id.is_none() {
                        continue;
                    }
                    if let Some(r) = self.overlay.layers[j].composer.layout_root_idx() {
                        crate::layout::node::clear_focus(
                            self.overlay.layers[j].composer.arena_nodes_mut(),
                            r,
                        );
                    }
                    self.overlay.layers[j].focused_id = None;
                    self.overlay.layers[j].focused_slot_key = None;
                }
                if let Some(ref sw) = self.skia_window {
                    set_ime_enabled(sw, want_ime);
                }
                return true;
            }
        }
        false
    }

    /// Move focus with the arrow keys (Compose Desktop's directional navigation) — candidates are
    /// the focusable nodes in the half-plane of the requested direction, scored as
    /// `directional distance + cross-axis deviation × 2`.
    ///
    /// The arena is the same one Tab uses ([`keyboard_scope`]): while an overlay owns the keyboard —
    /// a modal one, or any overlay something inside was clicked into — the arrows move inside it too.
    /// Letting them walk the page behind a dialog would be the same focus leak Tab had.
    pub(crate) fn focus_move_directional(&mut self, dir: FocusDir) -> bool {
        let overlay = keyboard_scope(self);
        let (current, root) = match overlay {
            Some(i) => (
                self.overlay.layers[i].focused_id,
                self.overlay.layers[i].composer.layout_root_idx(),
            ),
            None => (self.focused_id, self.composer.layout_root_idx()),
        };
        let (Some(fid), Some(r)) = (current, root) else {
            return false;
        };

        let target = {
            let nodes = match overlay {
                Some(i) => self.overlay.layers[i].composer.arena_nodes(),
                None => self.composer.arena_nodes(),
            };
            let candidates = crate::layout::node::collect_focus_candidates(nodes, r);
            let Some((_, cur_cx, cur_cy)) = candidates.iter().find(|(id, _, _)| *id == fid) else {
                return false;
            };
            let mut best: Option<(f32, u64)> = None;
            for &(id, cx, cy) in &candidates {
                if id == fid {
                    continue;
                }
                let (dx, dy) = (cx - cur_cx, cy - cur_cy);
                let in_dir = match dir {
                    FocusDir::Right => dx > 0.0,
                    FocusDir::Left => dx < 0.0,
                    FocusDir::Down => dy > 0.0,
                    FocusDir::Up => dy < 0.0,
                };
                if !in_dir {
                    continue;
                }
                let (main, cross) = match dir {
                    FocusDir::Right | FocusDir::Left => (dx.abs(), dy.abs()),
                    FocusDir::Down | FocusDir::Up => (dy.abs(), dx.abs()),
                };
                let score = main + cross * 2.0;
                if best.map_or(true, |(s, _)| score < s) {
                    best = Some((score, id));
                }
            }
            best.map(|(_, id)| id)
        };
        let Some(target) = target else { return false };

        let (nodes, root) = match overlay {
            Some(i) => (self.overlay.layers[i].composer.arena_nodes_mut(), r),
            None => (self.composer.arena_nodes_mut(), r),
        };
        crate::layout::node::clear_focus(nodes, root);
        if crate::layout::node::set_focus_by_id(nodes, root, target) {
            let slot = crate::layout::node::find_node_by_id(nodes, root, target)
                .map(|idx| nodes[idx].slot_key);
            match overlay {
                Some(i) => {
                    self.overlay.layers[i].focused_id = Some(target);
                    self.overlay.layers[i].focused_slot_key = slot;
                }
                None => {
                    self.focused_id = Some(target);
                    self.focused_slot_key = slot;
                }
            }
            // The IME follows the component's declaration (focusing a text component with the arrow
            // keys opens it) — resolved in the arena the focus actually moved in (see
            // `apply_ime_for_focus_in`).
            self.apply_ime_for_focus_in(overlay, Some(target));
            return true;
        }
        false
    }

    /// Compose until nothing is left to compose, restoring focus across each pass. Returns whether any
    /// pass actually composed.
    ///
    /// The loop exists because a notification can arrive DURING composition (a tokio task's state write,
    /// an animation tick), and the frame has to consume those rather than lose them. Extracted from
    /// `recompose_layout_render` so the same handler can run it again after `layout()` — see the
    /// same-frame convergence there.
    pub(crate) fn recompose_until_stable(&mut self) -> bool {
        // A composition that keeps invalidating itself must not pin the frame thread in an
        // unbounded convergence loop. Once the budget is spent the remaining requests stay queued;
        // the writes that enqueued them already asked the window for a frame, so the next frame
        // continues from here.
        const MAX_COMPOSE_PASSES_PER_FRAME: u32 = 16;
        let mut any_composed = false;
        let mut passes: u32 = 0;
        loop {
            if passes >= MAX_COMPOSE_PASSES_PER_FRAME {
                if self.composer.has_pending_states() {
                    #[cfg(debug_assertions)]
                    eprintln!(
                        "[recompose] pass budget exhausted with {} state(s) pending; yielding to the next frame",
                        self.composer.pending_state_count()
                    );
                }
                break;
            }
            let did_compose = self.composer.recompose(|ctx| {
                // Window-size states: Reactive (notifying, for dependents) +
                // Backchannel (per-frame sync without notify). First frame
                // creates both via remember under a stable ctx.key.
                let slot = &self.window_size_state;
                let bslot = &self.window_size_backchannel;
                let existing = slot.borrow().clone();
                let size_state = existing.unwrap_or_else(|| {
                    ctx.key("winia_window_size_state", |ctx| {
                        let s = ctx.remember(|| (self.width, self.height));
                        *slot.borrow_mut() = Some(s.clone());
                        *bslot.borrow_mut() = Some(s.as_backchannel());
                        s
                    })
                });
                if let Some(b) = bslot.borrow().as_ref() {
                    crate::layout::adaptive::sync_window_size_state(b, (self.width, self.height));
                }
                crate::layout::adaptive::set_window_size_state(size_state);
                (self.content)(ctx);
            });
            any_composed |= did_compose;
            passes += 1;
            self.restore_focus_by_slot_key();
            // If new notifications were queued during composition, handle them with another pass.
            if !did_compose && !self.composer.has_pending_states() {
                break;
            }
        }
        any_composed
    }

    /// Incremental recomposition → restore focus → layout → render (used by RedrawRequested).
    /// Drains the notification queue until it is stable, so concurrent notifications from tokio
    /// tasks are not lost.
    /// Advance a drag selection's auto-scroll by one frame, then let the selection follow.
    ///
    /// Compose keeps scrolling while the pointer RESTS in a container's edge band
    /// (`SelectionManager.isSelectionAutoScrollEnabled`). A move-event-driven scroll would stop the
    /// moment the pointer stops, which is exactly the case that has to keep going, so this runs from
    /// the frame path and asks for the next frame itself.
    pub(crate) fn selection_autoscroll_tick(&mut self) {
        let Some(auto) = self.input.selection_autoscroll else {
            return;
        };
        if self.input.down.is_none() {
            self.input.selection_autoscroll = None;
            return;
        }
        let now = std::time::Instant::now();
        let dt = (now - auto.last_tick).as_secs_f32().min(0.05);
        let delta = auto.velocity * dt;
        self.input.selection_autoscroll = Some(crate::app::gesture::SelectionAutoScroll {
            last_tick: now,
            ..auto
        });
        let idx = (|| -> Option<usize> {
            let nodes = self.composer.arena_nodes();
            let r = self.composer.layout_root_idx()?;
            let id = crate::layout::node::find_node_id_by_slot_key(nodes, r, auto.slot)?;
            crate::layout::node::find_node_by_id(nodes, r, id)
        })();
        let Some(idx) = idx else {
            self.input.selection_autoscroll = None;
            return;
        };
        let (ax, ay) = {
            let nodes = self.composer.arena_nodes();
            if nodes[idx].modifier.vertical_scroll_state().is_some() {
                (0.0, delta)
            } else if nodes[idx].modifier.horizontal_scroll_state().is_some() {
                (delta, 0.0)
            } else {
                self.input.selection_autoscroll = None;
                return;
            }
        };
        let Some(root) = self.composer.layout_root_idx() else {
            return;
        };
        let density =
            crate::runtime::density::density_with_system_font_scale(self.scale_factor as f32);
        let consumed = crate::app::dispatch_nested_scroll_delta(
            self.composer.arena_nodes_mut(),
            root,
            idx,
            crate::nested_scroll::ScrollDelta::new(ax, ay),
            crate::nested_scroll::NestedScrollSource::Drag,
            density,
        );
        let moved = consumed.x != 0.0 || consumed.y != 0.0;
        // The selection is recomputed against the content the pointer is now over — the paragraph
        // clamps a pointer that has left the text, which is what extends the selection.
        if let Some(pos) = self.input.last_pos {
            crate::app::per_window::pointer::apply_text_selection_drag(self, pos);
        }
        if (moved || self.input.selection_autoscroll.is_some())
            && let Some(ref sw) = self.skia_window
        {
            sw.request_redraw();
        }
    }

    pub(crate) fn recompose_layout_render(
        &mut self,
        window_id: WindowId,
        after_draw: impl FnOnce(&[LayoutNode], usize),
    ) {
        #[cfg(feature = "fps")]
        let frame_started = std::time::Instant::now();
        let _focus_window = self.composer.focus_window(window_id.into_raw() as u64);
        // The frame clock is dispatched per window: `ComposeCtx::frame_clock()` uses it to bind
        // waiters to this window's frames.
        let _anim_owner = crate::animation::AnimationOwnerGuard::enter(window_id.into_raw() as u64);
        self.composer.set_window_id(window_id.into_raw() as u64);
        // Vsync study: render frame counter (renders per second — should be ~60 under Fifo).
        self.clock.frame_counter += 1;
        if *FPS_LOG_ENABLED {
            debug_log!(
                "[fps] render#{} compose#{} pending={}",
                self.clock.frame_counter,
                self.composer.compose_count(),
                self.composer.pending_state_count()
            );
        }
        // The user's "text size" setting (`Sp` scaling). winit only forwards `WM_SETTINGCHANGE` when
        // the THEME changed, so a text-size change never reaches the event loop: re-read it here,
        // throttled, and re-compose when it moved — `Sp` is resolved during composition.
        if crate::runtime::density::refresh_system_font_scale() {
            debug_log!(
                "[density] system text scale is now {}",
                crate::runtime::density::system_font_scale()
            );
            self.composer.request_recomposition(0);
        }
        // anim-trace frame barrier: stamps the frame number and a wall-clock timestamp, samples every
        // scene published this frame, and flushes the previous frame's records.
        //
        // With `anim-trace` off this is a no-op. With it ON it always runs — the ring that serves the
        // debug server's `tr` command is always fed — and only the FILE sink is gated on WINIA_ANIM_TRACE,
        // so a build with the feature and no env var records into memory and writes nothing.
        crate::debug::animation::begin_frame(
            self.clock.frame_counter,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
        );
        // Temporary: window node count (diagnosing main-window collapse).
        // Provide this window's Density (from `scale_factor`) for the whole compose + layout + draw
        // path, so `Dimension::Px` / `TextUnit::Px` use the window's sf during layout/rendering
        // rather than `standard(1.0)`.
        let density =
            crate::runtime::density::density_with_system_font_scale(self.scale_factor as f32);
        crate::runtime::density::with_density(density, || {
            // Update the current Composer's adaptive context; the thread-local singleton is no longer
            // overwritten.
            self.composer
                .set_adaptive_window_size(self.width, self.height);
            // Compose in a loop until no new pending state is left — this handles a concurrent task
            // finishing during composition (the second notification's state is queued only after the
            // first compose).
            // The theme is brought up to date HERE, immediately before the frame's recomposition: the marking
            // it does is what makes the next `recompose` re-run the content closure, so it has to land in the
            // same call as the compose. Doing it from the render handler instead consumed the change on a
            // frame whose compose had already happened, and the tree kept the old colors.
            self.refresh_theme();
            // Start the frame with no stale request: a request raised on a frame whose convergence hit its
            // pass cap would otherwise be consumed by this frame's loop BEFORE its own layout ran, costing a
            // compose the frame did not need.
            let _ = crate::runtime::composer::take_compose_after_layout();
            // Compose in a loop until no new pending state is left.
            #[cfg(feature = "fps")]
            let compose_started = std::time::Instant::now();
            let mut any_composed = self.recompose_until_stable();
            #[cfg(feature = "fps")]
            let compose_elapsed = compose_started.elapsed();
            self.composer
                .layout(Constraints::new(0.0, self.width, 0.0, self.height));
            // A layout pass can find that this frame's composition cannot fill the space it was measured in:
            // `LazyColumn` composes its window in `build` from the viewport the PREVIOUS measure wrote, so on
            // the frame the viewport grows the window is short and the new bottom is empty until the next
            // frame. Only a compose can add the items, so the policy that noticed asks for one — measured on
            // a viewport growing 400 -> 2500: the resize frame's bottom was empty, and covered once this loop
            // consumes the request (`docs/lazy-column.md`).
            //
            // The trigger is the REQUEST, not "composition is pending": a measure also writes back derived
            // values (the anchor), which are pending on nearly every scrolling frame, and converging on those
            // doubled the frame's compose+layout while scrolling (measured: 2 passes on 4 of 5 scroll
            // frames). The cap keeps a policy that asks on every pass from spinning the frame.
            let mut frame_passes: u8 = 1;
            for _ in 0..8 {
                if !crate::runtime::composer::take_compose_after_layout() {
                    break;
                }
                any_composed |= self.recompose_until_stable();
                self.composer
                    .layout(Constraints::new(0.0, self.width, 0.0, self.height));
                frame_passes += 1;
            }
            // Publish how many compose+layout rounds THIS frame took: the difference between one frame that
            // caught up with its own measurement (2) and the frame-by-frame lag it replaced (two frames of 1
            // each) is invisible in the tree, and it is exactly the property the convergence exists for.
            crate::debug::update_frame_passes(window_id.into_raw() as u64, frame_passes);
            #[cfg(feature = "fps")]
            let layout_elapsed = compose_started.elapsed();
            // Shared-element flights (Phase 2): fill ends, start flights, rewrite
            // per-frame visual snapshots, reap completed flights. Render reads
            // plain f32 snapshots — never subscribes (zero-recomposition rule).
            self.composer.poll_shared_flights();
            // Focus interaction sync (emit Focus/Unfocus — the focus flags were refreshed by
            // recomposition).
            self.sync_focus_interaction();

            // Top-level popups: sync (keep State by matching id) + compose + layout + position.
            // ⚠ The `recomposed` flag matters: on a frame where recompose was skipped (no pending
            // State change) the retain must not run — an empty `take_overlays` would delete overlays
            // that are still open (`dialog_open` unchanged), so the overlay disappears while the state
            // stays set and the next toggle click misfires ("needs two clicks to open").
            sync_overlays(self, any_composed);
            layout_overlays(self);
            // A modal overlay owns the keyboard from the frame it appears on and until it closes. The
            // arenas have to exist first, which is why this runs after `layout_overlays`.
            claim_keyboard_for_overlay(self);
            // Overlay focus interaction sync (needs overlay layout for slot resolve).
            self.sync_overlay_focus_interaction();
            self.release_stale_capture();
            self.dispatch_focus_changed();
            self.sync_focus_restorers();
            // Cross-composer Tier1 flights (Phase 4): match stashed sources with
            // overlay counterparts, drive active Tier1, free unmatched stashes.
            // Main composer first by convention (Tier1 flights live in its map).
            {
                let mut all: Vec<&mut crate::runtime::composer::Composer> =
                    Vec::with_capacity(1 + self.overlay.layers.len());
                all.push(&mut self.composer);
                for ov in self.overlay.layers.iter_mut() {
                    all.push(&mut ov.composer);
                }
                crate::runtime::composer::Composer::poll_cross_flights(&mut all);
            }
            // A flight that attached its layout override for the FIRST time this frame left the
            // entering end's parent stale WITHIN the frame: the override can only be attached by
            // the polls above — resolving a flight needs the target's measured rect — so the
            // layout that ran before them reported the target's NATURAL size to the parent, and
            // the rows below a starting hero dipped and snapped back on the next frame (seen in
            // `shared_transition_image_demo`). One extra pass per composer, taken once, makes the
            // frame coherent; this is winia's stand-in for Compose's lookahead pass, and it costs
            // a second measurement only on flight-start frames (everything else folds).
            if self.composer.take_layout_override_fresh() {
                self.composer
                    .layout(Constraints::new(0.0, self.width, 0.0, self.height));
            }
            for ov in self.overlay.layers.iter_mut() {
                if ov.composer.take_layout_override_fresh() {
                    ov.composer
                        .layout(Constraints::new(0.0, self.width, 0.0, self.height));
                }
            }

            let bg = self.theme.applied.colors.background;

            if let Some(root_idx) = self.composer.layout_root_idx() {
                let nodes = self.composer.arena_nodes();
                if let Some(ref mut sw) = self.skia_window {
                    let sf = self.scale_factor as f32;
                    let debug_window_id = window_id.into_raw() as u64;
                    let first_native_draw = matches!(self.role, WindowRole::NativePopup { .. })
                        && !self.native_popup_presented;
                    if crate::debug::screenshot_requested(debug_window_id) {
                        request_capture();
                    }
                    #[cfg(feature = "fps")]
                    let draw_started = std::time::Instant::now();
                    #[cfg(feature = "fps")]
                    let mut draw_elapsed = std::time::Duration::ZERO;
                    let drew = sw.draw(|surface| {
                        if first_native_draw
                            && let Some(overlay) = self.overlay.layers.first_mut()
                            && !overlay.closing
                        {
                            overlay.restart_enter();
                        }
                        // Draw order: main tree → overlays → main transition layer.
                        // Overlays always sit above the tree (an open dialog must
                        // not be covered by the base screen, in either mode), and
                        // while a cross-composer flight runs the main layer lands
                        // above both so the ghost flies over modal scrims
                        // (Compose zIndexInOverlay).
                        // NOTE: `render_overlays` expects the DEVICE context — it
                        // applies `scale` itself — so it must not run inside the
                        // tree's `canvas.scale(sf)`, or a HiDPI window would draw
                        // every overlay at sf² and at an sf²-offset origin.
                        let cross_active = self.composer.has_cross_flights();
                        let canvas = surface.canvas();
                        let clear = if self.transparent {
                            skia_safe::Color::TRANSPARENT
                        } else {
                            skia_safe::Color::from_argb(bg.a, bg.r, bg.g, bg.b)
                        };
                        canvas.clear(clear);
                        canvas.save();
                        canvas.scale((sf, sf));
                        render::render_with_menu(
                            nodes,
                            root_idx,
                            canvas,
                            self.input.selection_menu.as_ref(),
                            (self.width, self.height),
                        );
                        if !cross_active {
                            // Shared-element transition layer: detached sources AND
                            // elevated (render_in_overlay) endpoints, drawn rootless
                            // at their absolute positions, so they escape every
                            // ancestor clip / layer transform the tree walk is
                            // still under.
                            self.composer.render_layer(canvas);
                        }
                        canvas.restore();
                        render_overlays(
                            &self.overlay.layers,
                            canvas,
                            sf,
                            (self.width, self.height),
                        );
                        // A drag in flight paints its decoration above everything, centered on the
                        // pointer: the preview must not be clipped by the node it came from.
                        if let Some((preview, rect)) = self.drag_and_drop.preview_rect() {
                            canvas.save();
                            canvas.scale((sf, sf));
                            preview.paint(canvas, rect);
                            canvas.restore();
                        }
                        if cross_active {
                            canvas.save();
                            canvas.scale((sf, sf));
                            self.composer.render_layer(canvas);
                            canvas.restore();
                        }
                        // The FPS meter sits above everything and samples the frame that is already
                        // being painted; it never asks for one of its own.
                        #[cfg(feature = "fps")]
                        crate::fps::draw(canvas, sf);
                    });
                    // Run debug/semantics export outside sw.draw so paint/submit timings exclude it.
                    after_draw(nodes, root_idx);
                    #[cfg(feature = "fps")]
                    {
                        draw_elapsed = draw_started.elapsed();
                    }
                    if first_native_draw && drew {
                        self.native_popup_presented = true;
                    }
                    if sw.renderer_failed() {
                        sw.release_failed_renderer();
                    }
                    if !drew && sw.renderer_unavailable() {
                        // Pending completion sends its own redraw; a terminal failure must not keep
                        // force_redraw scheduling empty frames forever.
                        self.clock.force_redraw = false;
                    }
                    // The screenshot read-back happens after Graphite submission inside the wgpu draw,
                    // so it captures the frame that was submitted for presentation.
                    if drew && crate::debug::screenshot_requested(debug_window_id) {
                        if let Some((w2, h2, pixels)) = take_capture() {
                            crate::debug::update_pixels(debug_window_id, &pixels, w2, h2);
                        }
                        crate::debug::screenshot_done(debug_window_id);
                    }
                    #[cfg(feature = "fps")]
                    let frame_total = frame_started.elapsed();
                    #[cfg(feature = "fps")]
                    crate::fps::note_frame_time(frame_total.as_secs_f32() * 1000.0);
                    #[cfg(feature = "fps")]
                    if std::env::var_os("WINIA_FPS_LOG").is_some()
                        && frame_total >= std::time::Duration::from_millis(16)
                    {
                        eprintln!(
                            "[spike] total={:.2}ms compose={:.2}ms layout={:.2}ms draw={:.2}ms after_draw={:.2}ms",
                            frame_total.as_secs_f64() * 1000.0,
                            compose_elapsed.as_secs_f64() * 1000.0,
                            layout_elapsed.saturating_sub(compose_elapsed).as_secs_f64() * 1000.0,
                            draw_elapsed.as_secs_f64() * 1000.0,
                            frame_total
                                .saturating_sub(layout_elapsed)
                                .saturating_sub(draw_elapsed)
                                .as_secs_f64()
                                * 1000.0,
                        );
                    }
                    #[cfg(feature = "fps")]
                    if std::env::var_os("WINIA_FPS_TRACE").is_some() {
                        let total = frame_total;
                        debug_log!(
                            "[frame] total={:.2}ms compose={:.2}ms layout={:.2}ms draw={:.2}ms",
                            total.as_secs_f64() * 1000.0,
                            compose_elapsed.as_secs_f64() * 1000.0,
                            layout_elapsed.saturating_sub(compose_elapsed).as_secs_f64() * 1000.0,
                            draw_elapsed.as_secs_f64() * 1000.0
                        );
                    }
                    #[cfg(feature = "fps")]
                    let _ = &draw_elapsed;
                }
            }
        });

        // The context menu animates in and out: keep frames coming while it does, and drop it once
        // the close has finished (a press never sees a finished menu — `is_open` is false as soon as
        // it starts closing).
        if let Some(menu) = self.input.selection_menu.as_ref() {
            let now = std::time::Instant::now();
            let animating = menu.is_animating(now);
            let finished = menu.closing.is_some() && !animating;
            if finished {
                self.input.selection_menu = None;
            } else if animating && let Some(ref sw) = self.skia_window {
                sw.request_redraw();
            }
        }
    }
}

impl PerWindow {
    pub(crate) fn refresh_theme(&mut self) -> bool {
        if !self.theme.cell.refresh(&mut self.theme.applied) {
            return false;
        }
        // The window's own snapshot (the surface clear color) is `theme_applied.colors`, refreshed above;
        // the tree has to run again for the new values to reach the components that resolved them.
        self.composer.mark_content_dirty();
        for ov in &mut self.overlay.layers {
            ov.composer.mark_content_dirty();
        }
        if let Some(ref sw) = self.skia_window {
            sw.request_redraw();
        }
        true
    }
}
