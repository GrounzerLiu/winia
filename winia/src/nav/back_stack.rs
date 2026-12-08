use super::*;

// ═══════════════════════════════════════════════════════════
// NavBackStack — Navigation state (models Nav3's NavBackStack)
// ═══════════════════════════════════════════════════════════

/// Navigation back stack — a `State<Vec<K>>` wrapper; navigation = mutating the list.
///
/// Models Nav3 `NavBackStack<T> : MutableList<T> by SnapshotStateList`:
/// - Compose wraps a `SnapshotStateList` (fine-grained notifications)
/// - winia wraps `State<Vec<K>>` (whole-list replacement, deduplicated via PartialEq)
///
/// After navigation operations (push/pop), observers (NavDisplay) recompose automatically due to the State change.
#[derive(Clone)]
pub struct NavBackStack<K: NavKey> {
    state: State<Vec<K>>,
}

impl<K: NavKey> NavBackStack<K> {
    /// Creates an empty back stack
    pub fn new() -> Self {
        Self {
            state: State::new(Vec::new()),
        }
    }

    /// Creates a back stack with an initial route
    pub fn with_initial(initial: K) -> Self {
        Self {
            state: State::new(vec![initial]),
        }
    }

    /// Current stack (read — registers a dependency; for observers)
    pub fn stack(&self) -> Vec<K> {
        self.state.get()
    }

    /// Stack top (current route) — returns None for an empty stack
    pub fn top(&self) -> Option<K> {
        self.state.get().last().cloned()
    }

    /// Stack length
    pub fn len(&self) -> usize {
        self.state.get().len()
    }

    pub fn is_empty(&self) -> bool {
        self.state.get().is_empty()
    }

    /// Navigates to a new route (push) — models Nav3 `backStack.add(key)`
    pub fn push(&self, key: K) {
        self.state.update(|v| v.push(key));
    }

    /// Goes back (pops the stack top) — models Nav3 `backStack.removeLastOrNull()`
    pub fn pop(&self) -> Option<K> {
        let mut popped = None;
        self.state.update(|v| {
            popped = v.pop();
        });
        popped
    }

    /// Removes the stack top (no-return variant — same semantics as pop)
    pub fn remove_last(&self) {
        self.state.update(|v| {
            v.pop();
        });
    }

    /// Clears the stack (back to empty)
    pub fn clear(&self) {
        self.state.set(Vec::new());
    }

    /// Replaces the entire stack (programmatic navigation, e.g. deep link restoration)
    pub fn set_stack(&self, stack: Vec<K>) {
        self.state.set(stack);
    }
}

impl<K: NavKey> Default for NavBackStack<K> {
    fn default() -> Self {
        Self::new()
    }
}

// ═══════════════════════════════════════════════════════════
// NavEntry — route → content (models Nav3's NavEntry)
// ═══════════════════════════════════════════════════════════

/// A navigation entry: key + contentKey + a content-building closure.
///
/// Models Nav3 `NavEntry(key, contentKey, metadata, content)` — winia simplification:
/// metadata is added later on demand (see `docs/navigation3.md` §5 P0-3).
/// content is `'static` (the closure captures owned data and does not borrow externally — mirroring Nav3's
/// @Composable content, which has no lifetime dependencies).
///
/// **contentKey** (models Nav3 `NavEntry.contentKey`): a stable content id — state-pool slots,
/// composition keys, and `on_pop` cleanup are all keyed by it. Default = a deterministic hash of the key (`key_hash`);
/// overriding with `NavEntry::with_content_key` can express "different routes, same content" (Nav3 semantics:
/// same content = same state, e.g. `Detail(id)` ids sharing one edit state) or "same key, different content"
/// (with independent states each).
pub struct NavEntry<K: NavKey> {
    pub(super) key: K,
    content_key: u64,
    /// Push-direction transition override (models Nav3 `NavDisplay.TransitionKey` metadata —
    /// takes precedence over the NavDisplay default when this entry is the push foreground)
    transition_spec: Option<NavTransitionSpec>,
    /// Pop-direction transition override (models Nav3 `NavDisplay.PopTransitionKey` metadata —
    /// takes precedence over the NavDisplay default when this entry is popped as the pop foreground)
    pop_transition_spec: Option<NavTransitionSpec>,
    /// Dialog properties (models the DialogProperties of Nav3 `dialog()` metadata) —
    /// Some = this entry is a dialog (rendered as a modal overlay when on top of the stack); None = a plain entry
    dialog: Option<NavDialogProperties>,
    /// Generic typed metadata (models Nav3 `metadata {}` — TypeId keys, type-safe)
    metadata: NavMetadata,
    content: std::sync::Arc<dyn Fn(&mut ComposeCtx, &K) + 'static>,
}

impl<K: NavKey> Clone for NavEntry<K> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            content_key: self.content_key,
            transition_spec: self.transition_spec.clone(),
            pop_transition_spec: self.pop_transition_spec.clone(),
            dialog: self.dialog,
            metadata: self.metadata.clone(),
            content: self.content.clone(),
        }
    }
}

/// Equality = **content identity** equality (key + contentKey; spec/content closure excluded) —
/// the same contentKey means the same content (consistent with the state-pool/composition-key association semantics)
impl<K: NavKey> PartialEq for NavEntry<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.content_key == other.content_key
    }
}

impl<K: NavKey> NavEntry<K> {
    pub fn new(key: K, content: impl Fn(&mut ComposeCtx, &K) + 'static) -> Self {
        let content_key = key_hash(&key);
        Self {
            key,
            content_key,
            transition_spec: None,
            pop_transition_spec: None,
            dialog: None,
            metadata: NavMetadata::new(),
            content: std::sync::Arc::new(content),
        }
    }

    /// Constructor with an explicit contentKey (models Nav3 `NavEntry(key, contentKey, content)`).
    ///
    /// ⚠ Must be a **deterministic pure function** of the key (same key → same contentKey) — state restoration depends on it.
    pub fn with_content_key(
        key: K,
        content_key: u64,
        content: impl Fn(&mut ComposeCtx, &K) + 'static,
    ) -> Self {
        Self {
            key,
            content_key,
            transition_spec: None,
            pop_transition_spec: None,
            dialog: None,
            metadata: NavMetadata::new(),
            content: std::sync::Arc::new(content),
        }
    }

    pub fn key(&self) -> &K {
        &self.key
    }

    /// Stable content id (models Nav3 contentKey)
    pub fn content_key(&self) -> u64 {
        self.content_key
    }

    /// Attaches generic typed metadata (models Nav3 `metadata { put(...) }` — TypeId keys,
    /// type-safe; a same-type value overwrites). Transition overrides already have dedicated typed fields
    /// ([`Self::transition_spec`]/[`Self::pop_transition_spec`]); generic metadata
    /// is for custom extensions (e.g. DialogProperties, deep link parameters).
    pub fn metadata(mut self, metadata: NavMetadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Reads the metadata (scene-level metadata defaults to the top entry's metadata — Nav3 semantics)
    pub fn metadata_ref(&self) -> &NavMetadata {
        &self.metadata
    }

    /// Marks this as a **dialog entry** (models Nav3 `dialog()` metadata / DialogSceneStrategy):
    /// when this entry is on top of the stack, it renders as a modal overlay (the main tree does not render its content); dismiss (clicking
    /// outside / user close) = pop the stack.
    ///
    /// ⚠ **Only consecutive dialogs at the stack top take effect** (v1 single-layer overlay limit): consecutive
    /// dialog markers are collected downward from the stack top — if a plain entry is pushed above a dialog (e.g. [Home, About(dialog),
    /// Detail]), About renders as a plain base page (not a modal overlay). Unlike Nav3
    /// DialogSceneStrategy (where all dialog-metadata entries become dialogs); this is a design tradeoff.
    pub fn as_dialog(mut self) -> Self {
        self.dialog = Some(NavDialogProperties::default());
        self
    }

    /// Marks as a dialog with properties (models Nav3 `dialog(dialogProperties)` metadata —
    /// configurable via `dismiss_on_click_outside` etc.)
    pub fn as_dialog_with(mut self, props: NavDialogProperties) -> Self {
        self.dialog = Some(props);
        self
    }

    /// Whether this is a dialog entry
    pub fn is_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    /// Dialog properties (None = not a dialog)
    pub fn dialog_properties(&self) -> Option<NavDialogProperties> {
        self.dialog
    }

    /// Overrides the transition when this entry becomes the push foreground (new stack top) — models Nav3
    /// `NavDisplay.transitionSpec(...)` entry metadata; takes precedence over
    /// the `NavDisplay::transition_spec` default.
    pub fn transition_spec(mut self, spec: NavTransitionSpec) -> Self {
        self.transition_spec = Some(spec);
        self
    }

    /// Overrides the transition when this entry is popped (pop foreground) — models Nav3
    /// `NavDisplay.popTransitionSpec(...)` entry metadata; takes precedence over
    /// the `NavDisplay::pop_transition_spec` default.
    pub fn pop_transition_spec(mut self, spec: NavTransitionSpec) -> Self {
        self.pop_transition_spec = Some(spec);
        self
    }

    pub(super) fn transition_spec_override(&self) -> Option<NavTransitionSpec> {
        self.transition_spec.clone()
    }

    pub(super) fn pop_transition_spec_override(&self) -> Option<NavTransitionSpec> {
        self.pop_transition_spec.clone()
    }

    /// Renders the content (passing in the key)
    pub fn build(&self, ctx: &mut ComposeCtx) {
        (self.content)(ctx, &self.key);
    }
}
