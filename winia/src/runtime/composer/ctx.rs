use super::*;

// ── ComposeCtx ──

/// The composition context.
///
/// Passed to every composable function, used for:
/// - `remember()`: persist state across the composition
/// - `next_key()`: generate a unique composition key
///
/// Note: ComposeCtx does not implement Clone — the composition tree is traversed strictly as a tree.
pub struct ComposeCtx<'a> {
    composer: &'a mut Composer,
}

/// Safe Android-facing view of the activity that owns this composition.
///
/// The raw AndroidApp remains available through AndroidUi::app for low-level integrations.
/// Event-loop and input-iteration methods are intentionally not wrapped here: winit owns
/// poll_events and input_events_iter, so UI code must not compete for them.
#[cfg(target_os = "android")]
pub struct AndroidUi<'a> {
    pub(crate) app: &'a winit::platform::android::activity::AndroidApp,
}

#[cfg(target_os = "android")]
impl<'a> AndroidUi<'a> {
    pub(crate) fn new(app: &'a winit::platform::android::activity::AndroidApp) -> Self {
        Self { app }
    }

    /// The underlying activity handle for APIs not covered by this facade.
    pub fn app(&self) -> &winit::platform::android::activity::AndroidApp {
        self.app
    }

    /// The device's Android SDK level.
    pub fn sdk_version(&self) -> i32 {
        winit::platform::android::activity::AndroidApp::sdk_version()
    }

    /// True when the device runs at least the given Android API level.
    pub fn is_sdk_at_least(&self, level: i32) -> bool {
        self.sdk_version() >= level
    }

    /// Whether Android currently resolves this app to dark mode.
    pub fn is_system_dark_theme(&self) -> bool {
        crate::platform::android::theme::is_dark(self.app)
    }

    /// Show the soft keyboard.
    pub fn show_keyboard(&self) {
        self.app.show_soft_input(false);
    }

    /// Hide the soft keyboard.
    pub fn hide_keyboard(&self) {
        self.app.hide_soft_input(false);
    }

    /// The window content rectangle as (left, top, right, bottom).
    pub fn content_rect(&self) -> (i32, i32, i32, i32) {
        let rect = self.app.content_rect();
        (rect.left, rect.top, rect.right, rect.bottom)
    }

    /// Display density in dpi, when the platform reports one.
    pub fn density(&self) -> Option<u32> {
        self.app.config().density()
    }

    /// Run a closure on the Java main/UI thread.
    pub fn run_on_java_main_thread<F>(&self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        self.app.run_on_java_main_thread(Box::new(f));
    }
}

impl<'a> ComposeCtx<'a> {
    pub(crate) fn new(composer: &'a mut Composer) -> Self {
        Self { composer }
    }

    /// The frame clock of this composition's window.
    ///
    /// Prefer this over the process-wide `with_frame_nanos`: with more than one window the global
    /// clock wakes a waiter on ANY window's frame, while this one wakes it only on its own.
    pub fn frame_clock(&self) -> crate::effect::FrameClock {
        crate::effect::FrameClock::for_window(self.composer.window_id)
    }

    /// The insets controller owned by this composition's window.
    ///
    /// The platform backend writes system insets into this controller; UI code can read or
    /// customize it. All composers belonging to one window share the same controller.
    pub fn window_insets(&self) -> crate::window::insets::WindowInsetsController {
        self.composer.window_insets()
    }

    /// The window this composition belongs to.
    ///
    /// Window content always has one. A composer that is not bound to a window (the application
    /// root before any `Window` is declared, or a test composer) reports the zero id, which every
    /// `WindowId` accessor treats as unrealized.
    pub fn window_id(&self) -> crate::app::window_state::WindowId {
        crate::app::window_state::WindowId::new(self.composer.created_id())
    }

    /// Raw winit window id owning this composer (`0` when unwired or in tests).
    pub(crate) fn raw_window_id(&self) -> u64 {
        self.composer.window_id()
    }

    /// Every live window, in creation order.
    ///
    /// On Android this is also the compositing order inside the single Activity surface.
    pub fn windows(&self) -> Vec<crate::app::window_state::WindowId> {
        crate::app::window_state::windows_in_creation_order()
    }

    /// Choose what happens when the last window is destroyed.
    ///
    /// Process-wide, and `LastWindowPolicy::Exit` by default. Hiding a window never triggers it:
    /// only destruction does.
    pub fn set_last_window_policy(&self, policy: crate::app::window_state::LastWindowPolicy) {
        crate::app::window_state::set_last_window_policy(policy);
    }

    /// This composition's back handler table.
    ///
    /// The dispatcher is owned by the window; the main tree and every overlay composer share it,
    /// so a handler registered inside a dialog and one registered by the page land in the same
    /// table (ordering and overlay priority are the dispatcher's job).
    pub fn back(&self) -> crate::back::BackDispatcher {
        self.composer.back_dispatcher()
    }

    /// Access the Android activity that owns this composition.
    ///
    /// Returns None on desktop and on composers not attached to an Android window (for example a
    /// test composer). UI code should prefer the safe facade; raw activity methods remain available
    /// through AndroidUi::app.
    #[cfg(target_os = "android")]
    pub fn android(&self) -> Option<AndroidUi<'_>> {
        self.composer.android_app.as_ref().map(AndroidUi::new)
    }

    /// Access runtime permission state for this composition.
    ///
    /// Desktop returns Unsupported for every capability; Android uses the generated Java adapter.
    pub fn permissions(&self) -> crate::permissions::Permissions<'_> {
        #[cfg(target_os = "android")]
        {
            crate::permissions::Permissions::new(self.composer.android_app.as_ref())
        }
        #[cfg(not(target_os = "android"))]
        {
            crate::permissions::Permissions::new()
        }
    }

    /// The lifecycle owner visible to this composition: the nearest scoped owner, else the window's.
    ///
    /// A navigation entry provides its own owner for its subtree, so an effect that reads this inside
    /// an entry reports the entry's state rather than the window's. Outside any scope this is the
    /// window owner, and outside a window it is `None`.
    pub fn lifecycle_owner(&self) -> Option<crate::runtime::lifecycle::LifecycleOwner> {
        match crate::runtime::lifecycle::LIFECYCLE_OWNER_LOCAL.try_current() {
            Some(scoped) => scoped,
            None => self.composer.lifecycle_owner.clone(),
        }
    }

    /// The window's own owner, bypassing any scoped override.
    ///
    /// A scope that clamps its entries to the window state needs the uncapped value; effects should
    /// prefer [`Self::lifecycle_owner`].
    pub fn window_lifecycle_owner(&self) -> Option<crate::runtime::lifecycle::LifecycleOwner> {
        self.composer.lifecycle_owner.clone()
    }

    pub(crate) fn window_declarations(
        &self,
    ) -> crate::runtime::window_declarations::LifecycleState {
        self.composer.lifecycle.clone()
    }

    /// Remember a state in the composition. The first call runs `init` to create the State; subsequent recompositions return the same State instance as last time.
    pub fn remember<T: Clone + 'static>(&mut self, init: impl FnOnce() -> T) -> State<T> {
        let slot_key = self.next_remember_key();
        self.composer
            .slot_table
            .remember(slot_key, || State::new(init()))
    }

    /// Run `f` when the slot being composed RIGHT NOW is dropped — a lifecycle hook that costs no
    /// layout node.
    ///
    /// This is what effects use for their cleanup. The alternative the framework had first was an
    /// implicit leaf node carrying an `on_remove`: it worked, but the node was a real child of the
    /// enclosing container, so an effect inside a `Column(spacing = 10)` pushed its next sibling
    /// down by one spacing slot (measured: y 29 -> 39). Compose has the same shape of hook — a
    /// `RememberObserver` lives in the slot table and never materializes.
    ///
    /// Registering again at the same call site REPLACES the previous callback rather than stacking,
    /// which is what a recomposition needs.
    pub fn remember_on_forget(&mut self, f: impl FnOnce() + Send + 'static) {
        let slot_key = self.next_remember_key();
        self.composer
            .slot_table
            .remember_on_forget(slot_key, Box::new(f));
    }

    /// Tie a motion to the CURRENT slot: when the slot is forgotten — the branch changed shape, the
    /// component left the tree — the motion is removed from the engine.
    ///
    /// Compose expresses this with `DisposableEffect`. Without it a slot-owned animation keeps
    /// ticking, and keeps writing to a state nobody reads, until the whole `Composer` is dropped:
    /// a conditionally composed `animateFloatAsState` is the common case, and it used to outlive
    /// its composable by however long the window stayed open.
    ///
    /// The registration is unconditional. The key is `mix_key(statement, n)`, where `n` counts the
    /// `remember` calls made from that statement: registering only on the first pass would renumber
    /// every LATER `own_motion` of the same scope, leaving stale callbacks in the slot's forget map at
    /// keys nothing ever revisits. Re-registering is cheap and REPLACES the callback at the same key
    /// (see `remember_on_forget`).
    pub(crate) fn own_motion(&mut self, state_id: crate::runtime::state::StateId) {
        self.composer.animation_state_ids.insert(state_id);
        self.remember_on_forget(move || crate::animation::remove_animation_by_state(state_id));
    }

    /// Remember a callable whose placed state and nodes move between hosts without changing identity.
    /// The callable is initialized once, like `remember { movableContentOf { ... } }`; read dynamic
    /// values through State or an explicit latest-value channel rather than replacing its captures.
    ///
    /// An invocation conservatively enters its child scopes so current payloads and placement locals
    /// are applied. A completed composition with no placement disposes its stored state and nodes.
    ///
    /// Current winia restriction: a handle has one placement per composition, and movable invocation
    /// cannot be nested. Violations are rejected explicitly. Compose permits multiple independent
    /// placements of a callable; use separate handles for simultaneous copies in this minimal API.
    pub fn remember_movable_content(
        &mut self,
        content: impl Fn(&mut ComposeCtx) + Send + Sync + 'static,
    ) -> crate::runtime::movable::MovableContent {
        let slot_key = self.next_remember_key();
        self.composer.slot_table.remember_handle(slot_key, || {
            crate::runtime::movable::MovableContent::new(content)
        })
    }

    /// Compose this content here.
    /// Hand the slot table over to movable content #id — see
    /// [`MovableContent::compose`](crate::runtime::movable::MovableContent::compose).
    pub(crate) fn begin_movable(&mut self, id: u64) {
        self.composer.slot_table.validate_movable(id);
        let key = self.next_key();
        let caller_active = self.composer.slot_table.active_slot_key;
        let caller_group = self.composer.current_group_key;
        self.composer.slot_table.begin_movable(key, id);
        self.composer.movable_saved_skip_depth = self.composer.group_skip_stack.len();
        self.composer.movable_saved_path_counters =
            std::mem::take(&mut self.composer.path_counters);
        self.composer.movable_saved_remember_counters =
            std::mem::take(&mut self.composer.remember_path_counters);
        self.composer.movable_saved_provider_counters =
            std::mem::take(&mut self.composer.provider_path_counters);
        self.composer.movable_saved_params = std::mem::take(&mut self.composer.pending_params);
        self.composer.movable_saved_pending_next =
            std::mem::replace(&mut self.composer.pending_next, 0);
        self.composer.movable_saved_group_key = caller_group;
        self.composer.movable_saved_active = caller_active;
        // A placement owns its identities and dependency targets; inherited CompositionLocals remain
        // available, but caller statement/explicit-key/group stacks must not enter the stored tree.
        self.composer.movable_saved_scopes = std::mem::take(&mut self.composer.scope_source_stack);
        self.composer.movable_saved_stmts =
            STMT_STACK.with(|s| std::mem::take(&mut *s.borrow_mut()));
        self.composer.movable_saved_keys = std::mem::take(&mut self.composer.key_override_stack);
        self.composer.movable_saved_groups =
            GROUP_STACK.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let root = self.composer.slot_table.current_slot().key;
        self.composer.slot_table.active_slot_key = root;
        ACTIVE_SLOT_KEY.with(|s| s.set(root));
        self.composer.entered_compose_keys.insert(root);
        GROUP_STACK.with(|s| s.borrow_mut().push(root));
    }

    /// Restore caller stacks even if the caller catches a panic and continues this composition.
    pub(crate) fn abort_movable(&mut self) {
        self.composer.slot_table.abort_movable();
        self.restore_movable_context();
    }

    /// Give the slot table and invocation context back to the caller.
    pub(crate) fn end_movable(&mut self) {
        self.composer.slot_table.end_movable();
        self.restore_movable_context();
    }

    fn restore_movable_context(&mut self) {
        self.composer.scope_source_stack = std::mem::take(&mut self.composer.movable_saved_scopes);
        self.composer.key_override_stack = std::mem::take(&mut self.composer.movable_saved_keys);
        STMT_STACK
            .with(|s| *s.borrow_mut() = std::mem::take(&mut self.composer.movable_saved_stmts));
        GROUP_STACK
            .with(|s| *s.borrow_mut() = std::mem::take(&mut self.composer.movable_saved_groups));
        self.composer.path_counters =
            std::mem::take(&mut self.composer.movable_saved_path_counters);
        self.composer.remember_path_counters =
            std::mem::take(&mut self.composer.movable_saved_remember_counters);
        self.composer.provider_path_counters =
            std::mem::take(&mut self.composer.movable_saved_provider_counters);
        self.composer.pending_params = std::mem::take(&mut self.composer.movable_saved_params);
        self.composer.pending_next = self.composer.movable_saved_pending_next;
        self.composer
            .group_skip_stack
            .truncate(self.composer.movable_saved_skip_depth);
        self.composer.current_group_key = self.composer.movable_saved_group_key;
        self.composer.slot_table.active_slot_key = self.composer.movable_saved_active;
        ACTIVE_SLOT_KEY.with(|s| s.set(self.composer.movable_saved_active));
    }

    /// Remember a write-back channel: same slot stability as `remember`, but
    /// the stored value never notifies (Backchannel write). For measure/layout
    /// write-back and cross-frame staging (see docs/state-handles.md).
    pub fn remember_backchannel<T: Clone + 'static>(
        &mut self,
        init: impl FnOnce() -> T,
    ) -> crate::runtime::state::Backchannel<T> {
        let slot_key = self.next_remember_key();
        self.composer
            .slot_table
            .remember_handle(slot_key, || crate::runtime::state::Backchannel::new(init()))
    }

    /// Remember an animation-tick handle: recompose without waking the event
    /// loop (see docs/state-handles.md).
    pub fn remember_animating<T: Clone + PartialEq + 'static>(
        &mut self,
        init: impl FnOnce() -> T,
    ) -> crate::runtime::state::Animating<T> {
        let slot_key = self.next_remember_key();
        self.composer
            .slot_table
            .remember_handle(slot_key, || crate::runtime::state::Animating::new(init()))
    }

    /// Remember a draw-layer handle: writes land without recomposition
    /// (see docs/state-handles.md).
    pub fn remember_visual<T: Clone + 'static>(
        &mut self,
        init: impl FnOnce() -> T,
    ) -> crate::runtime::state::Visual<T> {
        let slot_key = self.next_remember_key();
        self.composer
            .slot_table
            .remember_handle(slot_key, || crate::runtime::state::Visual::new(init()))
    }

    /// Register a top-level overlay (called internally by Popup/Dialog/DropdownMenu) — collected during composition,
    /// after compose, app.rs picks it up and materializes/renders it independently
    pub fn open_overlay(&mut self, mut desc: crate::overlay::OverlayDesc) {
        // ⚠ Capture a CompositionLocal snapshot (inside the main tree's provides — Theme etc.) —
        // the overlay's independent Composer recomposes after the provides stack pops and cannot read the
        // main tree's implicit context; replaying the snapshot lets the overlay inherit the main tree's theme/direction/typography.
        desc.local_snapshot = crate::runtime::composition_local::capture();
        self.composer.overlays.push(desc);
    }

    /// Record the overlay's active state during composition (called whenever a Popup/Dialog build runs —
    /// recorded regardless of visible; a Skip frame's build does not run → no record this frame → sync keeps the previous frame).
    /// sync_overlays uses this to tell "the registering side was Skipped" (keep) apart from "actively closed with visible=false"
    /// (recorded false → delete) — the slot layer cannot distinguish them, so recording explicitly during composition is the only correct solution.
    pub fn record_overlay_active(&mut self, id: u64, active: bool) {
        self.composer.overlay_active.insert(id, active);
    }

    /// Remember a write-back channel under an EXPLICIT key.
    ///
    /// The sibling of [`ComposeCtx::remember_at_key`] for state a provider has to keep per frame about
    /// ITSELF: no notification (the composer is already running), and no stable-call-site lookup — that
    /// lookup panics outside a `#[composable]`/keyed context, which a provider cannot require, since
    /// `WiniaTheme::provide_resolved` also runs from a window's per-frame wrapper.
    ///
    /// The caller owns key uniqueness: use [`crate::runtime::composer::mix_key`] over the position's
    /// identity so two providers in one composer never share a slot.
    pub fn remember_backchannel_at_key<T: Clone + 'static>(
        &mut self,
        key: u64,
        init: impl FnOnce() -> crate::runtime::state::Backchannel<T>,
    ) -> crate::runtime::state::Backchannel<T> {
        self.composer.slot_table.remember_handle(key, init)
    }

    /// Install several locals at ONE composition site — Compose's
    /// `CompositionLocalProvider(A provides x, B provides y, content = ...)`.
    ///
    /// ```ignore
    /// ctx.provide(&[
    ///     LOCAL_CONTENT_COLOR.provided(color),
    ///     LOCAL_TEXT_STYLE.provided(merged),
    /// ], |ctx| { ... })
    /// ```
    ///
    /// One CALL is one slot position, so the values no longer nest. That nesting is what made three
    /// levels of providers overwrite each other's remembered value, and what forced
    /// `CompositionLocal::provide`'s per-site counter into existence in the first place.
    ///
    /// Each value compares against the previous pass under its OWN local's policy, and only a
    /// genuine move notifies — the readers that subscribed through `current()` are then re-entered
    /// by the runtime, on the next pass (the pending queue drains at the START of each pass).
    ///
    /// The list may change SHAPE between passes: entries are matched by LOCAL, so a provider whose
    /// values depend on a branch keeps working. A local that joins the list is seeded with the value
    /// it is given, a local that leaves it simply stops being on the stack, and reordering the array
    /// is not a change. (Matching by position instead would report every entry as moved and either
    /// panic or re-enter every reader on each pass.)
    pub fn provide<R>(
        &mut self,
        values: &[crate::runtime::composition_local::ProvidedValue],
        content: impl FnOnce(&mut ComposeCtx) -> R,
    ) -> R {
        // No values: nothing to install, and no slot to consume — a provider that compiled its
        // value list conditionally must not shift the keys of everything after it.
        if values.is_empty() {
            return content(self);
        }
        let key = self.next_provider_key();
        let entry = self.remember_backchannel_at_key(key, || {
            crate::runtime::state::Backchannel::new(
                crate::runtime::composition_local::seed_supplied(values),
            )
        });
        crate::runtime::composition_local::provide_all(values, &entry, || content(self))
    }

    /// A key for "the composition position we are at right now", mixed with `namespace`.
    ///
    /// A provider needs a per-SITE key: two `WiniaTheme::with_*` calls in one composer must not share
    /// the memory of what they last provided, or each would see the other's value as a change and dirty
    /// its subtree every frame. The position is the current group (a container's or scope's key, which
    /// is statement-derived and therefore stable) or, before any group, the slot path.
    pub fn position_key(&self, namespace: u64) -> u64 {
        let base = match GROUP_STACK.with(|s| s.borrow().last().copied()) {
            Some(key) => key,
            None => {
                // No group yet (a window's content wrapper is the common case): hash the slot path.
                let mut h: u64 = 0xcbf29ce484222325;
                for &idx in self.composer.slot_table.current_path() {
                    h ^= idx as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                h
            }
        };
        mix_key(base, namespace)
    }

    /// Invalidate everything composed INSIDE this position — what a `CompositionLocal` provider calls
    /// when the value it is about to provide differs from the previous frame's.
    ///
    /// Why a provider has to do this itself: `provides` only changes what the NEXT reader reads. A
    /// reader re-reads a local when its own group runs again, and a group is re-entered only when it is
    /// dirty. A container that declares nothing about itself (`start_restartable_group` with an
    /// unchanged modifier and no `ctx.changed`) is therefore Skipped and keeps the value it composed
    /// with — the layout, padding and colors it built from the old one. Marking the inner slots makes
    /// those readers run again.
    ///
    /// Call it only when the value actually changed: it costs a re-entry of the whole subtree.
    pub fn mark_subtree_dirty(&mut self) {
        self.composer.mark_inner_slots_dirty();
    }

    /// A per-SITE key for a `CompositionLocal` provider — what [`CompositionLocal::provide`]
    /// remembers its last value under.
    ///
    /// Why not [`Self::position_key`]: that key is the enclosing GROUP, so every provider inside one
    /// container collides. Two `ProvideTextStyle` calls nested in the same statement (`text.rs`'s own
    /// test does exactly that) would then overwrite each other's memory, each seeing the other's style
    /// as a change and dirtying its subtree on every frame. `alert_dialog.rs` has the same shape with
    /// `with_content_color` inside `if let` branches.
    ///
    /// This is `next_remember_key`'s scheme — statement id mixed with a per-base ordinal — with its own
    /// counter. Sharing `remember`'s counters would make a provider that sits in a conditional branch
    /// shift the ordinal of every `remember` after it, so those states would change key and lose their
    /// value the first time the branch flipped.
    pub(crate) fn next_provider_key(&mut self) -> u64 {
        self.composer.next_provider_key()
    }

    /// The current composition node's slot_key (used as the DropdownMenu anchor)
    pub fn composer_slot_key(&self) -> u64 {
        self.composer.slot_table.active_slot_key()
    }

    /// The slot_key of the last composed sibling in the current scope (used as the Popup anchor) —
    /// placed immediately after the last composed sibling; equivalent to where Compose's Popup zero-size placeholder node sits in the parent layout.
    /// Returns None when there is no sibling (the Popup falls back to window alignment).
    pub fn prev_sibling_slot_key(&self) -> Option<u64> {
        self.composer.slot_table.prev_sibling_slot_key()
    }

    /// Remember a plain handle (no `State` wrapper): the slot stores `T` itself.
    ///
    /// `remember` always allocates a `State<T>` — a `StateInner` plus a `StateSignal` — even when
    /// the caller only wants somewhere to keep a handle, which for an effect is every instance.
    /// This is the same storage the typed helpers below use. A remembered value is owned by the slot
    /// and dropped when the slot is forgotten — it is NOT a reactive source (there is no setter that
    /// could wake a reader). Use [`Self::remember`] when the value has to be observable.
    ///
    /// The slot key comes from [`Self::next_remember_key`] (the calling statement plus an ordinal), so
    /// two calls in one statement stay distinct and a handle keeps its identity across recompositions.
    /// See `docs/state-handles.md` §7.5 for why this is the right shape for `ScrollState`,
    /// `MutableInteractionSource`, and coroutine scopes.
    pub fn remember_value<T: Clone + 'static>(&mut self, init: impl FnOnce() -> T) -> T {
        let slot_key = self.next_remember_key();
        self.composer.slot_table.remember_handle(slot_key, init)
    }

    /// [`Self::remember_value`] under an explicit key instead of the statement ordinal.
    ///
    /// Use it when the value has to survive a structural change at the call site (a branch inserted
    /// above it) or when several placements must share one instance.
    pub fn remember_value_at_key<T: Clone + 'static>(
        &mut self,
        key: u64,
        init: impl FnOnce() -> T,
    ) -> T {
        self.composer.slot_table.remember_handle(key, init)
    }

    /// Queue `effect` to run once the composition being built has committed.
    ///
    /// This is Compose's `SideEffect`: it runs at the end of this `compose()`, after the slot tree
    /// is materialized and after the dependency frame closed. Two consequences: it sees the tree
    /// this frame actually built (not a half-built one), and a `State` it writes survives the pass
    /// that is ending rather than being swallowed by it.
    ///
    /// The write lands on the NEXT PASS, not the next frame: `recompose_until_stable` runs that pass
    /// before layout, so the value is on screen in the same frame.
    ///
    /// No cleanup and no rollback — a composition that panics before the drain drops the callback
    /// without running it. Use it to publish to something outside the composition (a platform
    /// window, a store, an analytics sink), not to mutate composition state.
    pub fn side_effect(&mut self, effect: impl FnOnce() + Send + 'static) {
        self.composer.post_compose.push(Box::new(effect));
    }

    /// Queue a forgotten-observer callback in Compose's first post-commit phase.
    pub(crate) fn post_cleanup(&mut self, effect: impl FnOnce() + Send + 'static) {
        self.composer.post_cleanup.push(Box::new(effect));
    }

    /// Queue a remembered-observer callback in Compose's second post-commit phase.
    pub(crate) fn post_setup(&mut self, effect: impl FnOnce() + Send + 'static) {
        self.composer.post_setup.push(Box::new(effect));
    }

    /// Remember a state under a fixed key (unaffected by remember_counter; suitable for values that must persist across branches)
    pub fn remember_at_key<T: Clone + 'static>(
        &mut self,
        key: u64,
        init: impl FnOnce() -> T,
    ) -> State<T> {
        self.composer
            .slot_table
            .remember(key, || State::new(init()))
    }

    /// Build a plain label whose owned state reader may run independently of the root.
    /// Capture state handles and immutable inputs. Resolve composition locals outside
    /// the reader and keep it free of effects. Use a stable key for reorderable rows.
    pub fn independent_label(&mut self, read: impl Fn() -> String + Send + Sync + 'static) {
        let scope = self.start_scope();
        crate::components::Text::new(read()).build(self);
        let staged = Self::independent_label_target(self.composer.slot_table.current_slot());
        if let Some((key, value)) = staged {
            self.composer.stage_label(scope, key, value, std::sync::Arc::new(read));
        }
        self.end_scope();
    }

    /// Resolve the single leaf this label scope produced. Descends only through one-child scopes,
    /// so a conditional branch that produced more than one node stages nothing and keeps the
    /// ordinary composition path.
    fn independent_label_target(
        slot: &mut crate::runtime::composer::slot_table::Slot,
    ) -> Option<(u64, String)> {
        if let Some(desc) = slot.desc.as_ref() {
            if desc.registrar.is_some() || !desc.clear_registrar {
                return None;
            }
            let content = desc.modifier.plain_label_content()?.clone();
            return Some((desc.key, content));
        }
        if slot.is_scope && slot.children.len() == 1 {
            return Self::independent_label_target(&mut slot.children[0]);
        }
        None
    }

    /// Generate the next composition key (public API, used by start_node)
    pub fn next_key(&mut self) -> u64 {
        self.composer.next_group_key()
    }

    /// Begins a composition scope: a `State::get()` inside it (a component body, outside any container
    /// group) registers its dependency on this scope, and a change re-enters the scope's body together
    /// with its DIRECT children — deeper descendants skip unless their own dependencies fired. That one
    /// level exists because winia cannot compare a value captured by a closure the way Compose compares
    /// a lambda parameter (see `mark_dirty_path_scope`); a component that needs its whole subtree
    /// re-entered says so with `mark_subtree_dirty()`. Pair with `end_scope`.
    pub fn start_scope(&mut self) -> u64 {
        self.composer.start_scope()
    }

    /// Injected by the `#[composable]` macro: start a scope keyed by the source hash (the function-level key is stable —
    /// it does not drift on structural changes). Inner nodes' next_key uses the scope source hash as the key base.
    /// ⚠ Do not call start_scope (it also pushes None — after the double push the stack top is None,
    /// next_key reads scope=0 → keys collide across functions for the same stmt id → node reuse misaligns)
    pub fn start_scope_keyed(&mut self, source_hash: u64) -> u64 {
        self.composer.scope_source_stack.push(Some(source_hash));
        // scope key = the source hash itself (stable and unique — does not depend on next_group_key: the scope is
        // the composition's first call (STMT_STACK empty); path hashing outside the macro (app_root!/root) would
        // trigger the stable key panic; and path hashing drifts on structural changes — the hash is the more stable option)
        let key = self.composer.namespace_key_base(source_hash);
        self.composer.slot_table.start_scope(key);
        self.composer.entered_compose_keys.insert(key);
        GROUP_STACK.with(|s| s.borrow_mut().push(key));
        key
    }

    /// RAII form of starting a scope (end_scope runs automatically on Drop) — supports functions with return values and early
    /// return (an explicit end_scope leaks the scope stack on early exits — the new key system's
    /// `#[composable]` macro expansion uses this form; the guard is declared at the top of the function and lives until the
    /// function returns — end_scope runs after all statement guards have popped, so the pairing is correct).
    /// ⚠ The guard holds a raw composer pointer — the caller must guarantee that within the guard's lifetime the
    /// composer stays alive and is never accessed concurrently (composition is single-threaded — holds).
    pub fn start_scope_guarded(&mut self, source_hash: u64) -> ScopeGuard {
        self.composer.scope_source_stack.push(Some(source_hash));
        let key = self.composer.namespace_key_base(source_hash);
        self.composer.slot_table.start_scope(key);
        self.composer.entered_compose_keys.insert(key);
        GROUP_STACK.with(|s| s.borrow_mut().push(key));
        ScopeGuard {
            composer: self.composer as *mut Composer,
        }
    }

    /// Call-chain form of RAII scope start: scope key = the current call-chain hash (try_stable_base)
    /// or the fallback hash (empty call chain — tests/composition top level). Used for component-method macroization —
    /// multiple instantiations of the same method (16 fields) are isolated by their call-site chains; multiple instances of
    /// an independent composable function (lists) are isolated the same way. ⚠ The scope is created at the top of the function — at that moment the STMT_STACK top
    /// is the call site (the parent statement), and the statements injected inside the function come after it — the chain does not include itself.
    pub fn start_scope_callchain(&mut self, fallback_hash: u64) -> ScopeGuard {
        let raw_placement = self.composer.slot_table.movable_composing.is_some()
            && self.composer.key_override_stack.is_empty()
            && STMT_STACK.with(|s| s.borrow().is_empty());
        let key = if raw_placement {
            // A raw placement is a stable source for node ordinals, not for function identity.
            // Different composable functions must retain their own compiler fallback hashes.
            let base = self.composer.namespace_key_base(fallback_hash);
            let ordinal = self.composer.path_counters.entry(base).or_insert(0);
            let key = mix_key(base, *ordinal as u64);
            *ordinal += 1;
            key
        } else {
            self.composer
                .try_stable_base()
                .unwrap_or_else(|| self.composer.namespace_key_base(fallback_hash))
        };
        #[cfg(debug_assertions)]
        if std::env::var("WINIA_SCOPE_TRACE").is_ok() {
            let stack = STMT_STACK.with(|s| s.borrow().clone());
            let src = self.composer.scope_source_stack.last().and_then(|s| *s);
            eprintln!(
                "[scope] fallback={:#x} key={:#x} src={:?} stmt_stack={:?}",
                fallback_hash, key, src, stack
            );
        }
        self.composer.scope_source_stack.push(Some(key));
        self.composer.slot_table.start_scope(key);
        self.composer.entered_compose_keys.insert(key);
        GROUP_STACK.with(|s| s.borrow_mut().push(key));
        ScopeGuard {
            composer: self.composer as *mut Composer,
        }
    }

    /// Injected by the `#[composable]` macro: enter a statement (id is a compile-time-fixed source position ordinal).
    /// Returns an RAII guard — when the statement block ends, drop automatically runs pop_stmt: an early
    /// `return`/`break`/`continue`/`panic!` inside a closure body or loop body will not leak the stmt stack either
    /// (an explicit push/pop would leave the stack permanently misaligned after an early exit — later statement keys would silently drift).
    ///
    /// seq (iteration position) resolution: **max(own execution count, the outer statement's seq on the stack top)** —
    /// ① statements in a for body run on every iteration: own count = iteration position (1..30) ✓; ② statements inside a
    /// content closure only run when the container Enters (on a Skipped row the content does not run) — their own count
    /// would drift (first frame seq=30, first execution after scrolling seq=1) → key collision (text29 hits text0)
    /// → the slot tree truncates and rebuilds → content is lost — so it inherits the outer row statement's iteration position (max as the fallback).
    /// Known limitation: in nested loops (for i { for j { … } }) the inner statement takes max(inner count, outer
    /// position) — inner iterations can be confused with the outer position; an explicit key is required (documented).
    pub fn enter_stmt(&mut self, id: u32) -> StmtGuard {
        // seq = a hash of the full child_counters chain (position, not execution count) — start_slot runs unconditionally
        // every frame (Skip frames included) → the chain is stable across frames. Replaces the old STMT_SEQ execution count
        // (cleared on every compose + not run on Skip frames → counts drifted while scrolling → seq ≠ iteration position
        // → key drift → dup-key panic — the root cause of animation_demo freezing on scroll).
        // The chain includes the parent-level index: statements inside a content closure get a different chain per row instance → seq distinguishes
        // them (the old last() was always 0, and max(outer) inherited the row container's seq wholesale → conflicts between rows).
        let seq = self.composer.slot_table.sibling_position();
        #[cfg(debug_assertions)]
        if std::env::var("WINIA_STMT_TRACE").is_ok() {
            eprintln!(
                "[stmt] compose={} id={} seq={}",
                self.composer.compose_count, id, seq
            );
        }
        STMT_STACK.with(|s| s.borrow_mut().push((id, seq)));
        StmtGuard
    }

    /// Injected by the `#[composable]` macro: exit a statement (paired with push_stmt) — kept for compatibility with the old usage
    pub fn push_stmt(&mut self, id: u32) {
        let seq = self.composer.slot_table.sibling_position();
        STMT_STACK.with(|s| s.borrow_mut().push((id, seq)));
    }

    /// Injected by the `#[composable]` macro: exit a statement (paired with push_stmt)
    pub fn pop_stmt(&mut self) {
        STMT_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }

    /// Explicit key (the counterpart of Compose's `key(id)`): the wrapped subtree uses the id hash as its key base —
    /// remember/reuse stays stable across structural changes (list reordering / subtree moves).
    /// Usage: `ctx.key("scroll_list", |ctx| { ... });`
    ///
    /// Reordering only truly works once `start_slot` gains lookup by key: before that, a child whose key moved position
    /// was treated as a new node and truncated/rebuilt from that index (`a_keyed_sibling_that_moves_keeps_its_slots` is that measurement,
    /// without the lookup it would count 4 slots instead of 2).
    /// Explicit key scope (the counterpart of Compose's `key(key1, content)`): `id` joins the key base of every
    /// statement/component inside — `id` changes → inner slot keys change → the old subtree rebuilds (structural switch);
    /// `id` stable → keys stay stable across recompositions (remembered State is preserved).
    /// Any `Hash` value is supported: `key("section", ...)`, `key(i, ...)` (loop iteration variables —
    /// the explicit fix for inner iteration positions in nested loops, since statement-level seq only carries the outer position),
    /// `key((row, col), ...)`.
    pub fn key<R>(&mut self, id: impl std::hash::Hash, f: impl FnOnce(&mut Self) -> R) -> R {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        id.hash(&mut hasher);
        let h = hasher.finish();
        let depth = self.composer.key_override_stack.len();
        let entry_depth = self.composer.slot_table.child_counters.len();
        self.composer.key_override_stack.push((h, entry_depth));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        self.composer.key_override_stack.truncate(depth);
        match result {
            Ok(value) => value,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    /// Compose `count` children under stable `(prefix, index)` keys.
    ///
    /// This is the loop form of [`Self::key`], for the common case where a list is generated
    /// from an index range. The prefix identifies the list and the index identifies the item, so
    /// inserting or reordering items keeps each child's remembered slots instead of assigning them
    /// by position.
    pub fn keyed_range(
        &mut self,
        prefix: impl std::hash::Hash + Clone,
        count: usize,
        content: impl FnMut(&mut Self, usize),
    ) {
        self.keyed_for_each(0..count, move |index| (prefix.clone(), *index), content);
    }

    /// Compose an iterator under keys supplied by `key`.
    ///
    /// This is the general form of [`Self::keyed_range`] for lists that are not an index range.
    /// `key` is evaluated once per item and should identify the ITEM, not its current position;
    /// that is what makes reordering preserve the child's remembered slots. The iterator is
    /// consumed in order, so a `Vec` can be reversed between frames without changing the keys.
    pub fn keyed_for_each<T, K>(
        &mut self,
        items: impl IntoIterator<Item = T>,
        mut key: impl FnMut(&T) -> K,
        mut content: impl FnMut(&mut Self, T),
    ) where
        K: std::hash::Hash,
    {
        for item in items {
            let item_key = key(&item);
            self.key(item_key, |ctx| content(ctx, item));
        }
    }

    /// Parameter comparison (the counterpart of Compose's `$composer.changed(param)`).
    ///
    /// Called **before** starting the component (at parameter evaluation): compares, in order, against the parameters
    /// the "slot about to start" recorded last frame — equal returns `false` (parameters unchanged), different or first time returns `true`.
    /// Stages this frame's parameters (written into slot.params at start_node, for next frame's comparison).
    ///
    /// Usage (inside a `#[composable]` component — parameters unchanged + slot clean → the container Skips, content does not rerun):
    /// ```ignore
    /// `#[composable]`
    /// fn card(ctx: &mut ComposeCtx, title: &str) {
    ///     let _title_changed = ctx.changed(&title.to_string());  // 参数声明（start 容器前）
    ///     Column::new()
    ///         .modifier(Modifier::new().padding(8.0))
    ///         .build(ctx, |ctx| {
    ///             Text::new(title).build(ctx);
    ///             // title 未变 + slot clean → Column Skip（content 不执行）
    ///         });
    /// }
    /// ```
    pub fn changed<T: PartialEq + Clone + 'static>(&mut self, param: &T) -> bool {
        // compare in order against the previous frame's params of the "child slot about to start"
        let param_idx = self.composer.pending_next;
        let unchanged = {
            let idx = *self.composer.slot_table.child_counters.last().unwrap_or(&0);
            let prev = self
                .composer
                .slot_table
                .current_slot()
                .children
                .get(idx)
                .and_then(|c| c.params.get(param_idx))
                .map(|p| p.eq_any(param));
            prev == Some(true)
        };
        // Write into the buffer at this position, REUSING the box already there when it can hold this
        // type. The buffer is the previous frame's parameter vector (the slot hands it back at
        // `commit_pending_params`), so in a list — where every row declares the same parameter types —
        // the same handful of allocations circulates down the rows instead of one box per row per
        // frame. A slot holding a different type is dropped and re-allocated, which is also the path
        // a first frame takes.
        let reused = match self.composer.pending_params.get_mut(param_idx) {
            Some(existing) => existing.set_from_any(param),
            None => false,
        };
        if !reused {
            self.composer.pending_params.truncate(param_idx);
            self.composer.pending_params.push(Box::new(param.clone()));
            #[cfg(test)]
            param_alloc::note();
        }
        self.composer.pending_next = param_idx + 1;
        !unchanged
    }

    /// End the composition scope (paired with start_scope)
    pub fn end_scope(&mut self) {
        self.composer.end_scope();
    }

    /// Get the ID of the node currently being built (used to register selection, focus, and other external state)
    pub fn current_node_id(&self) -> Option<u64> {
        self.composer.current_node_id()
    }

    pub fn layout_root(&self) -> Option<&crate::layout::node::LayoutNode> {
        self.composer.layout_root()
    }

    /// Set the current selection registrar (called by SelectionContainer::build)
    pub fn set_selection_registrar(&mut self, reg: crate::text::selection::SelectionRegistrar) {
        self.composer.selection_registrar = Some(reg);
    }

    pub fn clear_selection_registrar(&mut self) {
        self.composer.selection_registrar = None;
    }

    /// Attach a registrar reference to the current node (for later rendering/events to read from).
    /// During composition (before materialization), written into the current slot's desc — applied to the arena node at materialization
    /// (after the composition/layout split, node_stack is empty during composition, so writing the node directly would be lost).
    pub fn set_current_node_registrar(&mut self, reg: crate::text::selection::SelectionRegistrar) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.registrar = Some(reg);
            desc.clear_registrar = false;
        }
    }

    /// Clear a registrar retained by a reused node, such as when a subtree becomes unselectable.
    pub fn clear_current_node_registrar(&mut self) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.registrar = None;
            desc.clear_registrar = true;
        }
    }

    /// Set the current node's cursor position and visibility, and also set the cursor callback.
    /// ⚠ Composition/layout split: there is no arena node during composition (node_stack is deprecated) —
    /// write into the current slot's desc, applied to the node at materialization (same channel as focus_color).
    pub fn set_current_node_cursor_and_callback(
        &mut self,
        cursor_index: usize,
        visible: bool,
        callback: Box<dyn Fn(usize) + Send>,
    ) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.cursor_index = Some(cursor_index);
            desc.cursor_visible = Some(visible);
            desc.cursor_callback = Some(callback);
        }
    }

    /// Set the current node's focus ring color (called during composition — theme colors are captured here;
    /// at render time CompositionLocal is gone, so the theme cannot be read)
    /// Capture the selection highlight colour for the node being built (see
    /// `LayoutNode::selection_color` for why it cannot be read at render time).
    pub fn set_current_node_selection_color(&mut self, color: crate::graphics::Color) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.selection_color = Some(color);
        }
    }

    pub fn set_current_node_focus_color(&mut self, color: crate::graphics::Color) {
        // Composition/layout split: there is no arena node during composition — write into the current slot's desc,
        // applied to the node at materialization (same channel as set_current_node_registrar)
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.focus_color = Some(color);
        }
    }

    /// Set the current node's IME composing underline color (called during composition — theme primary is captured here;
    /// at render time CompositionLocal is gone, so the theme cannot be read, Phase 4.2)
    pub fn set_current_node_composing_color(&mut self, color: crate::graphics::Color) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.composing_color = Some(color);
        }
    }

    /// Set the current node's display-focused marker (text-field-v2 containerization: focus lives on the container,
    /// and the input child renders the cursor/selection using this marker)
    pub fn set_current_node_display_focused(&mut self, focused: bool) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.display_focused = Some(focused);
        }
    }

    /// Give the current node's caret a DRAW-LAYER handle.
    ///
    /// The caret's visibility is paint state: a blink that writes the handle repaints the frame
    /// without recomposing anything. `set_current_node_cursor_and_callback` still carries the
    /// one-shot boolean (the value to show until the next flip).
    pub fn set_current_node_cursor_visual(
        &mut self,
        visual: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.cursor_visible_visual = Some(visual);
        }
    }

    /// animateFloatAsState — animate a float value toward a target
    pub fn animate_float_as_state(
        &mut self,
        target: f32,
        spec: crate::animation::AnimationSpec,
    ) -> State<f32> {
        self.animate_value_as_state(target, spec).into_state()
    }

    /// `animateFloatAsState(targetValue, animationSpec, label, finishedListener)` — the completion
    /// callback Compose's overload carries, fired once when a motion this call registered finishes.
    ///
    /// Prefer this over remembering a state and driving it with the free `push_animatable_with_done`:
    /// the state here is created and owned by the slot, so no second mechanism can land on it and make
    /// the dedup swallow the callback. An interrupted motion does not report (the retarget replaces its
    /// callback, as Compose's `animateTo` replaces its block).
    pub fn animate_float_as_state_with_done(
        &mut self,
        target: f32,
        spec: crate::animation::AnimationSpec,
        done: impl FnOnce() + Send + 'static,
    ) -> State<f32> {
        self.animate_value_as_state_with_done(target, spec, done)
            .into_state()
    }

    /// `animateValueAsState` + the completion callback (Compose's `finishedListener`); any
    /// `AnimatableValue` works. See `animate_float_as_state_with_done` for the semantics.
    pub fn animate_value_as_state_with_done<
        T: Clone + PartialEq + crate::animation::AnimatableValue + Send + Sync + 'static,
    >(
        &mut self,
        target: T,
        spec: crate::animation::AnimationSpec,
        done: impl FnOnce() + Send + 'static,
    ) -> crate::runtime::state::Animating<T> {
        let slot_key = self.next_remember_key();
        let handle = self.composer.slot_table.remember_handle(slot_key, || {
            crate::runtime::state::Animating::new(target.clone())
        });
        self.own_motion(handle.state_id());
        crate::animation::push_animatable_with_done(
            State::from_raw(handle.as_raw().clone()),
            target,
            spec,
            done,
        );
        handle
    }

    /// animateColorAsState — animate a color value toward a target (RGBA interpolation, Tween-driven)
    pub fn animate_color_as_state(
        &mut self,
        target: crate::graphics::Color,
        spec: crate::animation::AnimationSpec,
    ) -> State<crate::graphics::Color> {
        let slot_key = self.next_remember_key();
        let handle = self
            .composer
            .slot_table
            .remember_handle(slot_key, || crate::runtime::state::Animating::new(target));
        self.own_motion(handle.state_id());
        crate::animation::push_animatable_color(
            crate::runtime::state::State::from_raw(handle.as_raw().clone()),
            target,
            spec,
        );
        handle.into_state()
    }

    /// animateDpAsState — animate a Dp value (mirrors Compose animateDpAsState)
    pub fn animate_dp_as_state(
        &mut self,
        target: crate::unit::Dp,
        spec: crate::animation::AnimationSpec,
    ) -> State<crate::unit::Dp> {
        self.animate_value_as_state(target, spec).into_state()
    }

    /// animateOffsetAsState — animate an Offset value (mirrors Compose animateOffsetAsState)
    pub fn animate_offset_as_state(
        &mut self,
        target: crate::unit::Offset,
        spec: crate::animation::AnimationSpec,
    ) -> State<crate::unit::Offset> {
        self.animate_value_as_state(target, spec).into_state()
    }

    /// animateSizeAsState — animate a Size value (mirrors Compose animateSizeAsState)
    pub fn animate_size_as_state(
        &mut self,
        target: crate::unit::Size,
        spec: crate::animation::AnimationSpec,
    ) -> State<crate::unit::Size> {
        self.animate_value_as_state(target, spec).into_state()
    }

    /// animateIntAsState — animate an integer value (mirrors Compose animateIntAsState)
    pub fn animate_int_as_state(
        &mut self,
        target: i32,
        spec: crate::animation::AnimationSpec,
    ) -> State<i32> {
        self.animate_value_as_state(target, spec).into_state()
    }

    /// animateValueAsState — generic value animation (mirrors Compose animateValueAsState —
    /// any type implementing AnimatableValue: lerp/to_f32/from_f32)
    pub fn animate_value_as_state<T: crate::animation::AnimatableValue + Send + Sync + 'static>(
        &mut self,
        target: T,
        spec: crate::animation::AnimationSpec,
    ) -> crate::runtime::state::Animating<T> {
        let slot_key = self.next_remember_key();
        let handle = self.composer.slot_table.remember_handle(slot_key, || {
            crate::runtime::state::Animating::new(target.clone())
        });
        self.own_motion(handle.state_id());
        crate::animation::push_animatable_handle(handle.clone(), target, spec);
        handle
    }

    /// Set the current node's IME preedit callback
    /// Set the current node's IME preedit callback (called directly by Ime::Preedit in app.rs).
    /// desc channel (no arena node during composition)
    pub fn set_current_node_ime_callback(
        &mut self,
        callback: Box<dyn Fn(&str, Option<(usize, usize)>) + Send>,
    ) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.ime_callback = Some(callback);
        }
    }

    /// Set the callback for IME edits that change committed text (Commit and DeleteSurrounding)
    /// on the current node.
    pub fn set_current_node_ime_edit_callback(
        &mut self,
        callback: Box<dyn Fn(crate::layout::node::ImeEdit) + Send>,
    ) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.ime_edit_callback = Some(callback);
        }
    }

    /// Sync composing_range to the current node (used by rendering to draw the underline). desc channel —
    /// the outer Option distinguishes "not set" (non-TextField) from "cleared" (composition ended)
    pub fn sync_composing_range(&mut self, range: Option<std::ops::Range<usize>>) {
        if let Some(desc) = &mut self.composer.slot_table.current_slot().desc {
            desc.composing_range = Some(range);
        }
    }

    /// Get the selection registrar
    pub fn selection_registrar(&self) -> Option<crate::text::selection::SelectionRegistrar> {
        self.composer.selection_registrar.clone()
    }

    /// Generate a positional key for a remember call.
    ///
    /// Positional key encoding: based on the slot tree path (structurally stable — does not drift with the
    /// next_key sequence of Enter/Skip, so the same composition position reuses the same State across recompositions).
    fn next_remember_key(&mut self) -> u64 {
        // The key base matches next_group_key: explicit key() > statement id (source location).
        // remember's cross-frame State stability depends on key stability — statement ids survive structural changes → State is retained.
        // No stable source → panic (fail-fast).
        let base = match self.composer.try_stable_base() {
            Some(b) => b,
            None if cfg!(test) => {
                // Test path: path-hash fallback (same as next_group_key — tests control their own structure)
                let path = self.composer.slot_table.current_path().to_vec();
                let mut h: u64 = 0xcbf29ce484222325;
                for &idx in &path {
                    h ^= idx as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                h
            }
            None => self.composer.panic_no_stable_key("remember"),
        };
        let counter = self
            .composer
            .remember_path_counters
            .entry(base)
            .or_insert(0);
        let c = *counter;
        *counter += 1;
        #[cfg(debug_assertions)]
        if std::env::var("WINIA_REMEMBER_TRACE").is_ok() {
            eprintln!(
                "[remember] compose={} base={:#x} n={} key={:#x} stmt={:?}",
                self.composer.compose_count,
                base,
                c,
                crate::runtime::composer::mix_key(base, c as u64),
                STMT_STACK.with(|s| s.borrow().last().copied())
            );
        }
        // key = fnv(base, counter) — full 64-bit mix, no identity entropy lost. ⚠ Do not use
        // (base << 32) | c (shifting left drops the high 32 bits of base) or the high 32 bits of base | c
        // (drops the low 32 bits of base → identity left with only a 2^32 space — checkbox loop children collide).
        crate::runtime::composer::mix_key(base, c as u64)
    }

    /// Start a layout node (used by leaf components such as Text)
    pub fn start_leaf(&mut self, key: u64, modifier: Modifier) {
        self.composer.start_node(key, modifier, None, None);
    }

    /// Start a container node (used by layout components such as Button/Column)
    pub fn start_container(
        &mut self,
        key: u64,
        modifier: Modifier,
        policy: impl MeasurePolicy + 'static,
    ) {
        self.composer
            .start_node(key, modifier, Some(Box::new(policy)), None);
    }

    /// Start a leaf node that carries an `on_remove` callback — one that needs a NODE. For a cleanup
    /// with no layout meaning, use [`crate::effect::on_forget`] instead.
    ///
    /// The distinction is not cosmetic. A node created here is a real child of the enclosing
    /// container, so it takes part in layout and consumes a spacing slot: an effect hung on a leaf
    /// between two rows of a `Column(spacing = 10)` pushed the second row from y=29 to y=39. That is
    /// exactly why `effect::on_forget` exists — it keeps the callback in the slot and materializes
    /// nothing (`docs/effects.md` §2).
    ///
    /// Reach for this only when the callback belongs to a node's actual lifetime — `Window` and
    /// `remember_infinite_transition` both used it for a while and both were migrated away, which is
    /// a fair signal that "I have a cleanup callback" is not a reason to use it.
    pub fn start_leaf_with_remove(
        &mut self,
        key: u64,
        modifier: Modifier,
        on_remove: Box<dyn FnOnce() + Send>,
    ) {
        self.composer
            .start_node(key, modifier, None, Some(on_remove));
    }

    /// End the current node
    pub fn end_node(&mut self) {
        self.composer.end_node();
    }

    /// Start a restartable composition group (container node).
    /// Returns Enter (execute the closure normally) or Skip (skip the content and replay the subtree from cache).
    pub fn start_restartable_group(
        &mut self,
        key: u64,
        modifier: Modifier,
        policy: impl MeasurePolicy + 'static,
    ) -> GroupStatus {
        self.composer
            .start_restartable_group(key, modifier, Some(Box::new(policy)), None)
    }

    /// End a restartable group.
    /// In Enter mode this is equivalent to end_node();
    /// in Skip mode it replays the child slot structure and creates a stub LayoutNode.
    pub fn end_restartable_group(&mut self) {
        self.composer.end_restartable_group();
    }
}
