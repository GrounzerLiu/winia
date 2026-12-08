use super::*;

// ═══════════════════════════════════════════════════════════
// NavEntryDecorator — entry wrapping/lifecycle (counterpart of Nav3's NavEntryDecorator)
// ═══════════════════════════════════════════════════════════

/// Navigation entry decorator — wraps entry content + lifecycle callbacks.
///
/// Counterpart of Nav3 `NavEntryDecorator(onPop, decorate)`:
/// - `on_pop`: called when an entry is removed from the back stack (counterpart of Nav3 onPop — e.g. state cleanup).
///   Broadcast semantics: every decorator in the list receives the callback in turn. The argument is **contentKey** (counterpart of Nav3
///   onPop(contentKey) — cleanup by content identity).
/// - `wrap`: wraps entry content (counterpart of Nav3 decorate). **Chained semantics**: the list
///   wraps in order (first decorator outermost); the inner layer is the remaining decorators combined with the entry content —
///   every decorator's wrap takes effect, not just the last one.
pub trait NavEntryDecorator<K: NavKey>: Send + Sync + 'static {
    /// Called when an entry is removed from the back stack (counterpart of Nav3 onPop(contentKey))
    fn on_pop(&self, _content_key: u64) {}

    /// Wraps entry content (counterpart of Nav3 decorate) — calls `inner` within its own scope
    /// (inner renders the entry content wrapped by the remaining decorators). By default renders as-is.
    fn wrap(&self, ctx: &mut ComposeCtx, _entry: &NavEntry<K>, inner: &dyn Fn(&mut ComposeCtx)) {
        inner(ctx);
    }

    /// Whether this decorator also wraps an entry that is only draining out of a transition.
    ///
    /// A draining entry is rendered without a composition key and with a read-only state pool, so a
    /// decorator that relies on either must leave this `false`. One that only provides a scope — the
    /// lifecycle decorator — can and should wrap it: an entry that has left the back stack is being
    /// disposed, and its lifecycle has to say so while the exit animation runs.
    fn wraps_draining(&self) -> bool {
        false
    }
}

/// Applies the decorators' wraps in list order (first decorator outermost); the innermost layer renders the entry content.
pub(super) fn wrap_entry<K: NavKey>(
    ctx: &mut ComposeCtx,
    entry: &NavEntry<K>,
    decorators: &[Box<dyn NavEntryDecorator<K>>],
    draining: bool,
) {
    fn rec<K: NavKey>(
        ctx: &mut ComposeCtx,
        entry: &NavEntry<K>,
        decorators: &[Box<dyn NavEntryDecorator<K>>],
        draining: bool,
        i: usize,
    ) {
        // Skip decorators that cannot run for a draining entry; they keep the bare-render contract
        // (no composition key, read-only state pool) that the exit layer depends on.
        let rest = || {
            let mut next = i;
            while let Some(d) = decorators.get(next) {
                if !draining || d.wraps_draining() {
                    return next;
                }
                next += 1;
            }
            decorators.len()
        };
        let at = rest();
        match decorators.get(at) {
            None => entry.build(ctx),
            Some(d) => {
                let inner = |ctx: &mut ComposeCtx| rec(ctx, entry, decorators, draining, at + 1);
                d.wrap(ctx, entry, &inner);
            }
        }
    }
    rec(ctx, entry, decorators, draining, 0);
}

/// State-preserving decorator — wraps entry content with a **fixed composition key**.
///
/// Counterpart of Nav3 `SaveableStateHolderNavEntryDecorator` (SaveableStateProvider(contentKey)):
/// An entry with the same contentKey always renders at the same composition-key position — the composition key and
/// the `remember_entry_state` state pool slots are both keyed by contentKey and persist across pop/push.
/// Enabled by default with NavDisplay (counterpart of Nav3's default
/// rememberSaveableStateHolderNavEntryDecorator).
///
/// ⚠ The preserved scope covers only `remember_entry_state`: ordinary `ctx.remember` calls inside
/// entry content live in composition slots, and slot identity is assigned by **composition position** (winia's slot table has no
/// movableContent-level cross-position identity — counterpart of Nav3 SceneSetupNavEntryDecorator) — during a two-layer transition render,
/// both layers share the call-order base, and the pop/push boundary triggers slot truncation and rebuild, so ordinary remember
/// calls are not guaranteed to survive.
pub struct RememberStateDecorator;

impl<K: NavKey> NavEntryDecorator<K> for RememberStateDecorator {
    fn wrap(&self, ctx: &mut ComposeCtx, entry: &NavEntry<K>, inner: &dyn Fn(&mut ComposeCtx)) {
        ctx.key(entry.content_key(), |ctx| inner(ctx));
    }
}

/// Shared-element bridge for navigation — winia's counterpart of Nav3's
/// `sharedEntryInSceneNavEntryDecorator`.
///
/// Compose wraps every entry's content in
/// `Box(Modifier.sharedElement(rememberSharedContentState(entry.key), animatedVisibilityScope =
/// LocalNavAnimatedContentScope.current))`: the ENTRY ITSELF becomes a shared element keyed by the
/// entry, so a scene change can fly it, and its animation rides the nav's own transition clock.
/// This does the same with winia's `shared_bounds`, keyed by the entry's stable content key.
///
/// Usage: put the `NavDisplay` inside a `SharedTransitionLayout` and add this to the display's entry
/// decorators. Per-element markers inside a screen keep working — different key, same scope.
///
/// Differences from Compose, recorded rather than silent: Compose throws when the scope is missing
/// (its composition local has no default); this degrades to rendering the entry unwrapped, so a
/// display without a `SharedTransitionLayout` keeps working. Compose also hands the marker the
/// nav's `AnimatedContentScope`; winia's equivalent is the scene visibility the nav publishes per
/// transition layer (`with_nav_scene`), which is what the flight system pairs the two live ends by.
pub struct SharedEntryInSceneDecorator;

impl<K: NavKey> NavEntryDecorator<K> for SharedEntryInSceneDecorator {
    fn wrap(&self, ctx: &mut ComposeCtx, entry: &NavEntry<K>, inner: &dyn Fn(&mut ComposeCtx)) {
        let Some(scope) = crate::components::shared_transition::current_shared_scope() else {
            inner(ctx);
            return;
        };
        let key = format!("entry:{}", entry.content_key());
        crate::layout::components::Column::new()
            .modifier(
                Modifier::new()
                    .fill_max_size()
                    .shared_bounds_with_overlay_clip(
                        scope.shared_content_state(&key),
                        crate::components::animated_visibility::VisibilityTransition::fade_in(
                            crate::animation::TweenSpec::default(),
                        ),
                        crate::components::animated_visibility::VisibilityTransition::fade_out(
                            crate::animation::TweenSpec::default(),
                        ),
                        crate::transition::BoundsTransform::default(),
                        crate::transition::ResizeMode::scale_to_bounds(),
                        crate::transition::PlaceHolderSize::AnimatedSize,
                        crate::transition::PathMotion::Linear,
                        0.0,
                        true,
                        crate::transition::OverlayClip::Bounds,
                    ),
            )
            .build(ctx, |ctx| inner(ctx));
    }
}

/// Back-stack-aware lifecycle decorator: every rendered entry gets its own lifecycle owner.
///
/// Nav3's `BackStackAwareLifecycleNavEntryDecorator` gives each entry a `LocalLifecycleOwner` clamped
/// by the entry's place in the back stack — `RESUMED` while it is on the stack, `CREATED` once it has
/// left it. This does the same: an entry on the stack follows the window; a popped entry that is still
/// on screen for its exit animation drops to `CREATED`, which is what runs the exit half of the
/// effects inside it.
///
/// The owner lives in the entry's own composition slot, so it is stable across recomposition and is
/// dropped with the entry; the effects' dispose halves cover the cleanup.
///
/// NavDisplay installs it by default, like Nav3 does. Replacing the decorator list turns it off, and
/// then an entry simply inherits the window owner.
pub struct BackStackAwareDecorator;

impl<K: NavKey> NavEntryDecorator<K> for BackStackAwareDecorator {
    fn on_pop(&self, _content_key: u64) {
        // The owner itself needs no cleanup here: it lives in the entry's composition slot and is
        // dropped with it, which is what runs the effects' dispose halves.
        debug_log!("[nav] entry popped: content_key={}", _content_key);
    }

    fn wraps_draining(&self) -> bool {
        true
    }

    fn wrap(&self, ctx: &mut ComposeCtx, entry: &NavEntry<K>, inner: &dyn Fn(&mut ComposeCtx)) {
        use crate::runtime::lifecycle::{LIFECYCLE_OWNER_LOCAL, LifecycleOwner, LifecycleState};

        let Some(window) = ctx.lifecycle_owner() else {
            // No window to inherit from (a bare composer, a test): leave the entry ownerless.
            inner(ctx);
            return;
        };
        // Reading the window state here is the subscription that re-runs this entry when the window
        // goes to the background and back.
        let window_state = window.state().get();
        let cap = if super::key::nav_back_stack().contains(&entry.content_key()) {
            LifecycleState::Resumed
        } else {
            // Popped, but still on screen for the exit animation: cap it at CREATED the way Nav3 caps
            // an entry that has left the back stack.
            LifecycleState::Created
        };

        // One owner per entry, remembered in the entry's own composition slot: it survives
        // recomposition and is dropped when the entry leaves the composition.
        let owner: LifecycleOwner = ctx.remember_value(LifecycleOwner::new);
        owner.move_to(window_state.clamped_to(cap));

        LIFECYCLE_OWNER_LOCAL.provides(Some(owner), || inner(ctx));
    }
}
