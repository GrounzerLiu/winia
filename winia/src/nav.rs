//! Navigation layer (modeled on the Jetpack Navigation 3 design) — state-driven back stack + declarative projection.
//!
//! Adopts the core architecture of Navigation3 (source: androidx/navigation3):
//! - **You own the back stack**: navigation state is just an ordinary winia State (`State<Vec<K>>`),
//!   navigation = mutating the list (push/pop/remove_last); the observer (NavDisplay) recomposes automatically.
//!   Counterpart to Nav3's `NavBackStack = SnapshotStateList<T>` wrapper.
//! - **Type-safe routing**: the `NavKey` trait replaces string routes (counterpart to Nav3's `NavKey` interface).
//! - **NavDisplay is a projection of state**: observes the back stack → entry_provider builds NavEntry →
//!   renders the current Scene. Counterpart to Nav3's `NavDisplay = observed List + entryProvider`.
//! - **Scene concept**: a Scene can render one or more entries (multi-pane/adaptive layouts).
//!   The current implementation is SinglePane (renders the stack top), leaving room for multi-pane extension.
//!
//! Differences from Compose (winia simplifications):
//! - Compose uses `SnapshotStateList` (fine-grained add/remove notifications); winia uses
//!   whole-list replacement via `State<Vec<K>>` (deduped by PartialEq) — navigation operations are infrequent,
//!   so whole-list notification is an acceptable cost and fits winia's State system perfectly.
//! - Transition animations: NavTransition two-page transitions (counterpart to Nav3's transitionSpec / popTransitionSpec
//!   ContentTransform — `NavEnter`/`NavExit` primitives composed in pairs, fading by default;
//!   graphics_layer peeks at render time with zero recomposition).

use crate::animation::push_animatable;
use crate::composable;
use crate::modifier::Modifier;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;
// The slide distance is shared with `AnimatedVisibility`; nav used to declare its own copy.
use crate::animation::SlideOffset;
use crate::graphics::GraphicsLayerParams;
use std::any::Any;
use std::collections::HashMap;

// ═══════════════════════════════════════════════════════════
// Entry state pool (counterpart to Nav3's SaveableStateHolder — external pool, independent of composition slots)
// ═══════════════════════════════════════════════════════════

/// Entry state scope — provided via CompositionLocal when NavDisplay renders an entry.
///
/// Counterpart to Nav3's `SaveableStateHolder.SaveableStateProvider(contentKey)`:
/// - Nav3: state lives in an external holder (HashMap<contentKey, SaveableStateRegistry>),
///   removeState cleans up on pop and state is restored on re-entry — independent of composition position
/// - winia: the state pool stores `Arc<Mutex<HashMap<(u64, u32, TypeId), Box<dyn Any>>>>`
///   (remembered by NavDisplay, stable across frames) — entry content reads/writes it via `remember_entry_state`,
///   persisting across pop/push
///
/// The composition-slot mechanism cannot preserve remember values automatically (slots are destroyed when
/// the subtree is removed), so an explicit state pool is used instead (same semantics as Nav3's explicit SaveableStateProvider).
///
/// The scope is provided via CompositionLocal (not a bare thread_local) — PopGuard pops the stack automatically,
/// safe under panics and nesting (aligned with winia's Theme/Density/SelectionRegistrar scope pattern).
#[derive(Clone)]
pub(crate) struct EntryStateScope {
    pool: std::sync::Arc<std::sync::Mutex<HashMap<(u64, u32, std::any::TypeId), Box<dyn Any>>>>,
    key: u64,
    counter: crate::runtime::state::Backchannel<u32>,
    /// The transition slide-out layer (previous) uses a read-only scope: a hit returns the existing slot, a miss **never inserts**.
    /// The old page's content reruns every frame while sliding out; inserting on a miss as usual would put back a slot just
    /// cleaned by removeState (to be cleared only on the next pop) — breaking Nav3's removeState semantics.
    draining: bool,
}

/// Entry state scope CompositionLocal — provided by NavDisplay when it renders an entry;
/// `remember_entry_state` reads current (try_current distinguishes inside vs outside the scope)
static ENTRY_STATE_SCOPE: std::sync::LazyLock<
    crate::runtime::composition_local::CompositionLocal<EntryStateScope>,
> = std::sync::LazyLock::new(|| {
    // `new_static`: one scope per entry, and an entry's content is rendered by a fresh statement
    // group each time (its key changes), so the reader always re-reads it without needing a mark.
    // Unreachable default — `try_current` never calls it.
    crate::runtime::composition_local::CompositionLocal::new_static(|| {
        panic!("ENTRY_STATE_SCOPE has no default - it must be provided by NavDisplay")
    })
});

/// Remembers state inside entry content — persists across navigation (pop/push).
///
/// Counterpart to Nav3's `rememberSaveable` (saved via SaveableStateHolder):
/// - Entries with the same **contentKey** return the same State on every entry (values preserved) — by default
///   contentKey = the deterministic hash of key; `NavEntry::with_content_key` lets different routes
///   share one state instance (Nav3 semantics: same content = same state)
/// - The state pool is owned by NavDisplay (stable across frames, interior mutability via Arc<Mutex>), independent of composition slots
/// - Multiple calls within one entry get independent slots in call order
///
/// Usage (inside entry content):
/// ```rust
/// let count = nav::remember_entry_state(|| 0i32);
/// ```
///
/// ⚠ Constraints (slot key = (contentKey, call sequence, type)):
/// - Call site/order must be stable frame by frame — do not place calls on variable-length paths inside conditionals or loops
///   (a flipped condition shifts all sequence numbers and remaps slots — same positional semantics as Compose's remember);
/// - **contentKey should be unique within one back stack** — instances with a duplicated contentKey share the same
///   pool slot (usable deliberately: `Detail(1)`/`Detail(2)` with one contentKey share state);
///   same key with different contentKeys stay independent.
///
/// Note: only this function (the external state pool) guarantees persistence across pop/push; an ordinary
/// `ctx.remember` in entry content depends on composition-slot position; two-layer transition slots are allocated in call order,
/// and survival across pop/push boundaries is not guaranteed (see the [`RememberStateDecorator`] docs).
pub fn remember_entry_state<T: Clone + PartialEq + 'static>(init: impl FnOnce() -> T) -> State<T> {
    let Some(scope) = ENTRY_STATE_SCOPE.try_current() else {
        panic!(
            "remember_entry_state 必须在 NavDisplay 的 entry 内容内调用（CompositionLocal 作用域外）"
        );
    };
    // Slot key = (entry key, call sequence, type) — the type participates in the key: different T never collide on a slot,
    // so a hit always has the correct type (no downcast-failure fallback needed)
    let seq = scope.counter.peek();
    scope.counter.set(seq + 1);
    let slot_key = (scope.key, seq, std::any::TypeId::of::<T>());
    let mut pool = scope.pool.lock().unwrap();
    if let Some(b) = pool.get(&slot_key) {
        // TypeId participates in the key — a hit must be State<T> (fail-fast defense)
        return b
            .downcast_ref::<State<T>>()
            .expect("状态池槽类型不匹配（TypeId 相同但 downcast 失败——内部错误）")
            .clone();
    }
    if scope.draining {
        // Slide-out-layer read-only scope: misses are not inserted (prevents re-pollution) — returns a one-shot State,
        // whose value does not persist across frames (that page is fading out, visually just temporary exit-animation content)
        return State::new(init());
    }
    let s = State::new(init());
    pool.insert(slot_key, Box::new(s.clone()));
    s
}

/// Clears entry state (called by the decorator on pop — counterpart to Nav3's removeState)
pub(crate) fn clear_entry_state(
    key: u64,
    pool: &std::sync::Arc<std::sync::Mutex<HashMap<(u64, u32, std::any::TypeId), Box<dyn Any>>>>,
) {
    let mut p = pool.lock().unwrap();
    p.retain(|(k, _, _), _| *k != key);
}

/// Stable hash for route keys (used for state-pool slot keys).
/// ⚠ Cannot use DefaultHasher — its seed is random, so the same value hashes differently each time → slot keys drift
/// → the state pool never hits. Uses FNV-1a (deterministic, same family as winia's mix_key).
fn key_hash<K: NavKey>(key: &K) -> u64 {
    fnv_hash(key)
}

/// Deterministic FNV-1a (for framework-internal identity — scene-independent hashes such as scene keys)
fn fnv_hash(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    struct FnvHasher(u64);
    impl std::hash::Hasher for FnvHasher {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 ^= b as u64;
                self.0 = self.0.wrapping_mul(0x100000001b3);
            }
        }
    }
    let mut h = FnvHasher(0xcbf29ce484222325);
    value.hash(&mut h);
    h.finish()
}

// ═══════════════════════════════════════════════════════════
// NavKey — route identity (counterpart to Nav3's NavKey interface)
// ═══════════════════════════════════════════════════════════

/// Navigation route identity — type-safe replacement for string routes.
///
/// Users define their own route type (enum or data struct) and implement this trait:
/// ```rust
/// #[derive(Clone, PartialEq, Eq, Debug, Hash)]
/// enum Route {
///     Home,
///     Detail(u64),
/// }
/// // Route satisfies NavKey automatically (the trait has no methods, only bounds)
/// ```
///
/// Counterpart to Nav3: `NavKey` is a marker interface (`@Serializable` for persistence). winia has no
/// serialization requirement; the trait is only a type bound (`Clone + PartialEq + Eq + Hash + Debug +
/// Send + Sync + 'static` — Hash fixes the combined key for the state-retention decorator; Send+Sync
/// supports cross-thread callbacks such as dismiss).
mod back_stack;
mod decorator;
mod display;
mod key;

mod deep_link;

pub use back_stack::*;
pub use decorator::*;
pub use deep_link::*;
pub use display::*;
pub use key::*;

#[cfg(test)]
mod tests;
