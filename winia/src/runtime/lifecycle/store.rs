//! Values that outlive a composition but not their window.
//!
//! Compose's `ViewModel` exists because Android destroys and recreates an Activity on a configuration
//! change: the composition is gone, the value is not. On desktop the same shape is useful for state
//! that must survive its window's tree being rebuilt, and clearing on `DESTROYED` is what stops it from
//! leaking past the window.
//!
//! The store is keyed by type, per owner: two components asking for `FooState` share one, which is the
//! contract a view model has. There is no factory graph — pass a constructor.
//!
//! Access is `Send + Sync` and the map is locked, so a value can be reached from a worker thread. One
//! value is stored even under a race — the insert re-checks under the lock — but `init` may run twice,
//! because it is user code and cannot run while the map is locked. Owners are driven from the window
//! event loop, so this is only reachable if a component composes on another thread, which the framework
//! does not do.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use super::LifecycleOwner;
use crate::runtime::composer::ComposeCtx;

/// One value per type, owned by a [`LifecycleOwner`] and dropped with it.
#[derive(Clone, Default)]
pub struct ViewModelStore {
    entries: Arc<Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>>,
}

impl ViewModelStore {
    /// The stored value, if this store has one of that type.
    pub fn get<T: Clone + Send + Sync + 'static>(&self) -> Option<T> {
        self.entries
            .lock()
            .get(&TypeId::of::<T>())
            .and_then(|value| value.downcast_ref::<T>().cloned())
    }

    /// The stored value, or the result of running `init` and keeping it.
    ///
    /// Exactly one value is ever stored: the insert re-checks under the lock, so a racing caller gets
    /// the winner instead of overwriting it. `init` can still run more than once across threads — it is
    /// user code, so it cannot run while the map is locked — but the loser's result is never observable.
    pub fn get_or_insert<T: Clone + Send + Sync + 'static>(&self, init: impl FnOnce() -> T) -> T {
        if let Some(value) = self.get::<T>() {
            return value;
        }
        let value = init();
        let mut entries = self.entries.lock();
        if let Some(existing) = entries.get(&TypeId::of::<T>()) {
            return existing
                .downcast_ref::<T>()
                .expect("the map is keyed by TypeId")
                .clone();
        }
        entries.insert(TypeId::of::<T>(), Arc::new(value.clone()));
        value
    }

    /// Drop every stored value. Called when the owner is destroyed.
    pub fn clear(&self) {
        self.entries.lock().clear();
    }

    /// How many values are stored (tests and diagnostics).
    pub fn len(&self) -> usize {
        self.entries.lock().len()
    }

    /// Whether the store holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl LifecycleOwner {
    /// This owner's view-model store.
    pub fn view_model_store(&self) -> ViewModelStore {
        self.inner.store.clone()
    }
}

impl LifecycleOwner {
    /// The stored value for the current window, or `init` run once and kept.
    ///
    /// With no window (a bare `Composer` in a test) this falls back to `remember_value`, so a component
    /// using it still works — it just does not outlive the composition.
    pub fn remember_view_model<T: Clone + Send + Sync + 'static>(
        ctx: &mut ComposeCtx<'_>,
        init: impl FnOnce() -> T,
    ) -> T {
        match ctx.lifecycle_owner() {
            Some(owner) => owner.view_model_store().get_or_insert(init),
            None => ctx.remember_value(init),
        }
    }
}

/// Shorthand for [`LifecycleOwner::remember_view_model`].
pub fn remember_view_model<T: Clone + Send + Sync + 'static>(
    ctx: &mut ComposeCtx<'_>,
    init: impl FnOnce() -> T,
) -> T {
    LifecycleOwner::remember_view_model(ctx, init)
}
