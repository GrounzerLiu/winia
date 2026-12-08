use super::*;

pub trait NavKey:
    Clone + PartialEq + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync + 'static
{
}

impl<T: Clone + PartialEq + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync + 'static> NavKey
    for T
{
}

// ═══════════════════════════════════════════════════════════
// NavMetadata — navigation metadata (mirrors Nav3 `Map<String, Any>` + NavMetadataKey)
// ═══════════════════════════════════════════════════════════

/// Navigation metadata — arbitrary typed extra information carried by entries/scenes.
///
/// Mirrors Nav3 `metadata { put(Key, value) }` (`Map<String, Any>` + typed
/// `NavMetadataKey<T>` keys): Kotlin's type erasure forces string keys + a runtime cast;
/// winia keys by **TypeId** (`HashMap<TypeId, Box<dyn Any>>`) — type-safe,
/// collision-free, no user-declared key type needed. Semantically equivalent: same type + same value = the same metadata item.
///
/// Intended uses (aligned with the Nav3 `NavMetadataKey` consumers):
/// - Transition overrides (Nav3 `TransitionKey`/`PopTransitionKey` — winia already has typed fields;
///   generic metadata stays open for custom keys)
/// - Scene-level metadata (`Scene.metadata` defaults to the top-of-stack entry's metadata)
/// - Custom extensions (e.g. `DialogProperties`, deep link parameters, etc.)
///
/// ```rust
/// // define the metadata type
/// struct MyMeta { value: u32 }
///
/// // the entry carries it
/// NavEntry::new(key, content)
///     .metadata(NavMetadata::new().with(MyMeta { value: 42 }));
///
/// // read it back (type-safe)
/// let meta = entry.metadata_ref();
/// assert_eq!(meta.get::<MyMeta>().map(|m| m.value), Some(42));
/// ```
#[derive(Clone, Default, Debug)]
pub struct NavMetadata {
    /// ⚠ Values are forced to Send+Sync: metadata is held across frames together with `Arc<dyn Scene>` (the Scene may be
    /// touched by thread pools / animation ticks), aligning with the `SceneStrategy: Send + Sync` bound.
    /// Slightly conservative for single-threaded use, but avoids a refactor when going multi-threaded later.
    map: std::collections::HashMap<
        std::any::TypeId,
        std::sync::Arc<dyn std::any::Any + Send + Sync>,
    >,
}

impl NavMetadata {
    /// Empty metadata
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts an item (returns self — chainable builder; inserting the same type overwrites)
    pub fn with<T: 'static + Send + Sync>(mut self, value: T) -> Self {
        self.map
            .insert(std::any::TypeId::of::<T>(), std::sync::Arc::new(value));
        self
    }

    /// Reads (type-safe — exact `TypeId` match, no cast failure)
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.map.get(&std::any::TypeId::of::<T>()).map(|v| {
            v.downcast_ref::<T>()
                .expect("TypeId 相同但 downcast 失败——内部错误")
        })
    }

    /// Whether a given type is present
    pub fn contains<T: 'static>(&self) -> bool {
        self.map.contains_key(&std::any::TypeId::of::<T>())
    }

    /// Number of items
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

// ═══════════════════════════════════════════════════════════
// NavDialogProperties — dialog properties (mirrors Nav3 `dialog(dialogProperties)`)
// ═══════════════════════════════════════════════════════════

/// Dialog properties (mirrors the `DialogProperties` carried by Nav3
/// `DialogSceneStrategy.DialogKey` metadata — winia takes the desktop-relevant subset).
///
/// Most full Nav3 `DialogProperties` fields (dismissOnBackPress / dismissOnClickOutside /
/// usePlatformDefaultWidth / decorFitsSystemWindows / predictiveBack, etc.) are
/// Android platform concepts (system back gesture, window decor, predictive back); in the
/// winia desktop setting only `dismiss_on_click_outside` is semantically equivalent (winia overlay dismisses on an outside click).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavDialogProperties {
    /// Whether clicking outside the dialog dismisses it (mirrors the Compose Dialog default
    /// `dismissOnClickOutside=true`; winia's overlay Dialog has the same semantics)
    pub dismiss_on_click_outside: bool,
}

impl Default for NavDialogProperties {
    fn default() -> Self {
        Self {
            dismiss_on_click_outside: true,
        }
    }
}

// ═══════════════════════════════════════════════════════════
// ResultEventBus — page return results (a downgraded mirror of the Nav3 result API)
// ═══════════════════════════════════════════════════════════

/// Page return-result bus (winia's downgraded mirror of Nav3 `ResultEventBus`/`ResultEffect`).
///
/// Nav3 uses coroutine Channel + Flow (`sendResult`/`ResultEffect` subscribe continuously); winia
/// has no coroutines — downgraded to **latest-result storage + one-shot consumption (`take`)**:
/// - `send(key, result)`: stores the latest result (overwrites the old value under the same key — mirrors the
///   Channel's conflate semantics)
/// - `take(key)`: reads and **consumes** (takes away — A reads it once when recomposing after B pops)
/// - `peek(key)`: reads without consuming
///
/// Typical usage (A pushes B; B returns with a result):
/// ```rust
/// // inside B (before returning):
/// result_bus.send("edit-result", EditResult::Saved(id));
/// bs.pop();
///
/// // inside A (recomposing after B pops — read on every build):
/// if let Some(r) = result_bus.take::<EditResult>("edit-result") {
///     // handle the result
/// }
/// ```
///
/// Under winia's composition model, entry content re-runs on every recomposition — take's "read once" semantics
/// naturally matches "handle the result once after returning"; no continuous subscription needed (mirrors ResultEffect's coroutine collection).
///
/// Results are **not persisted across process/configuration changes** (aligned with Nav3 semantics).
#[derive(Clone, Default)]
pub struct ResultEventBus {
    inner: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, Box<dyn std::any::Any + Send + Sync>>>,
    >,
}

impl ResultEventBus {
    /// Creates an empty bus
    pub fn new() -> Self {
        Self::default()
    }

    /// Sends a result (overwrites the old value under the same key — mirrors Nav3 `sendResult`)
    pub fn send<T: Send + Sync + 'static>(&self, key: impl Into<String>, result: T) {
        let key = key.into();
        self.inner.lock().unwrap().insert(key, Box::new(result));
    }

    /// Reads and consumes (takes away — a second take returns None; mirrors Nav3 `conflateAsState`'s
    /// "latest result" semantics + one-shot handling).
    ///
    /// ⚠ **T must match the type passed to `send`**: keys are strings; `take::<T>` returns None on downcast
    /// failure — but **the result has already been taken and destroyed** (remove happens before downcast).
    /// A wrong type = the result is permanently lost with no hint. Prefer [`result_event_bus_consume`]
    /// (the type-safe high-level primitive).
    pub fn take<T: 'static>(&self, key: &str) -> Option<T> {
        let mut m = self.inner.lock().unwrap();
        m.remove(key)
            .and_then(|b| b.downcast::<T>().ok().map(|b| *b))
    }

    /// Reads without consuming (can be read repeatedly) — returns a clone (T: Clone).
    /// Returns None on type mismatch (same as [`Self::take`] — no panic)
    pub fn peek<T: Clone + 'static>(&self, key: &str) -> Option<T> {
        let m = self.inner.lock().unwrap();
        m.get(key).and_then(|b| b.downcast_ref::<T>()).cloned()
    }

    /// Removes the result stored under a key
    pub fn remove(&self, key: &str) {
        self.inner.lock().unwrap().remove(key);
    }

    /// Clears all results
    pub fn clear(&self) {
        self.inner.lock().unwrap().clear();
    }

    /// Current number of results
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().unwrap().is_empty()
    }
}

/// CompositionLocal for the result bus — provided by NavDisplay when rendering an entry (mirrors Nav3
/// `LocalResultEventBus` + `ResultEventBusNavEntryDecorator`); entry content reads it via [`result_event_bus`].
/// try_current distinguishes inside vs. outside the scope.
pub(super) static RESULT_EVENT_BUS_SCOPE: std::sync::LazyLock<
    crate::runtime::composition_local::CompositionLocal<ResultEventBus>,
> = std::sync::LazyLock::new(|| {
    // `new_static`: one bus per NavDisplay, handed down to every entry it renders; the entry's own
    // statement group re-enters whenever a different entry is rendered.
    crate::runtime::composition_local::CompositionLocal::new_static(|| {
        panic!("RESULT_EVENT_BUS_SCOPE has no default - it must be provided by NavDisplay")
    })
});

/// Reads the current entry's result bus (call inside entry content — NavDisplay already provides it).
///
/// Mirrors Nav3 `LocalResultEventBus.current`. One bus per NavDisplay instance (remember keeps it stable
/// across frames); entry content consumes return results with [`ResultEventBus::take`].
pub fn result_event_bus() -> ResultEventBus {
    RESULT_EVENT_BUS_SCOPE.current().clone()
}

/// Whether the current render is a **draining render** (the exiting layer — slide-out content whose
/// same contentKey is already rendered elsewhere). Call inside entry content (NavDisplay already provides it).
///
/// Purpose: **side effects that consume once should skip draining frames** — e.g. [`ResultEventBus::take`]
/// (the exiting layer re-runs every frame and would consume the result first, leaving nothing on re-entry);
/// `remember_entry_state` writes likewise (the draining pool is read-only). Equivalent of Nav3 exiting content and
/// main content sharing a movable instance (side effects run once), judged on winia's slot-table model.
/// The content keys currently on the back stack — provided by `NavDisplay` around every entry.
///
/// This is what lets a decorator answer Nav3's `entries.any { it.contentKey == entry.contentKey }`
/// without the decorator having to be wired to a particular display.
pub(super) static NAV_BACK_STACK_SCOPE: std::sync::LazyLock<
    crate::runtime::composition_local::CompositionLocal<std::sync::Arc<Vec<u64>>>,
> = std::sync::LazyLock::new(|| {
    crate::runtime::composition_local::CompositionLocal::new_static(|| {
        std::sync::Arc::new(Vec::new())
    })
});

/// The content keys on the back stack right now; empty when nothing provides one.
pub(super) fn nav_back_stack() -> std::sync::Arc<Vec<u64>> {
    NAV_BACK_STACK_SCOPE
        .try_current()
        .unwrap_or_else(|| std::sync::Arc::new(Vec::new()))
}

pub fn nav_is_draining() -> bool {
    DRAINING_SCOPE.try_current().unwrap_or(false)
}

/// Consumes one result from the result bus and **persists it into entry state** (call during composition — inside entry content).
///
/// winia's high-level primitive mirroring Nav3 `ResultEffect`/`conflateAsState` — internally handles the
/// three non-obvious requirements of a bare [`ResultEventBus::take`]:
/// 1. **Skip draining frames** (the exiting layer re-runs every frame and would consume the result first) — guarded
///    internally by [`nav_is_draining`]; exiting frames do not consume;
/// 2. **Persist into `remember_entry_state`** (after the transition-entering layer consumes it, take is already
///    None on stable frames — the result is stored in state and stays displayed across the transition);
/// 3. Type-safe consumption (the T of `take` must match the T of `send`).
///
/// Returns `State<Option<T>>`: no result = None; a consumed result = Some (**sticky** —
/// held until the next `send` overwrites it or the entry state is cleared; re-entering the entry with no new
/// result still shows the old one. Unlike Nav3's one-shot emission, winia uses "latest-result state" semantics;
/// for one-shot behavior, manually `received.set(None)` after consuming).
///
/// ⚠ **Multiple consumers on the same key = first-wins**: when several entries (or the same entry
/// several times) consume the same key, the first consumer calling on a non-draining frame takes the result;
/// the rest get None (the result is consumed only once).
///
/// ```rust
/// // page A receives page B's result (send("key", result) before B pops)
/// let result = nav::result_event_bus_consume::<MyResult>("key");
/// if let Some(r) = result.get() { /* show the result */ }
/// ```
pub fn result_event_bus_consume<T: Clone + PartialEq + 'static>(
    key: &str,
) -> crate::runtime::state::State<Option<T>> {
    let stored: crate::runtime::state::State<Option<T>> = remember_entry_state(|| None);
    if nav_is_draining() {
        return stored;
    }
    if let Some(v) = result_event_bus().take::<T>(key) {
        stored.set(Some(v));
    }
    stored
}

/// Scope marking the draining-render flag (NavDisplay's render_entry provides it from its draining parameter)
pub(super) static DRAINING_SCOPE: std::sync::LazyLock<
    crate::runtime::composition_local::CompositionLocal<bool>,
> = std::sync::LazyLock::new(|| crate::runtime::composition_local::CompositionLocal::new(|| false));

/// Identity for one `NavDisplay` instance, used to namespace the scenes it publishes.
static NEXT_NAV_HOST_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(super) fn next_nav_host_id() -> u64 {
    NEXT_NAV_HOST_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The id a scene host publishes for ONE LAYER it composes: the host, the scene and the layer's role.
///
/// All three are needed. The registry the shared-transition system reads is process-global and keyed by id
/// alone, so hashing the scene key would let two hosts rendering the same route — or one host pushing the
/// same route twice, which puts the same scene key in both layers — publish the same id and overwrite each
/// other; the surviving entry then classifies the other end with the wrong role, which is the "paired the
/// leaving end with itself" failure this branch fixed.
pub(crate) fn layer_scene_id(host_id: u64, scene_key: u64, is_prev: bool) -> u64 {
    fnv_hash(&(host_id, scene_key, is_prev))
}
