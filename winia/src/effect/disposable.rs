//! `DisposableEffect`: a synchronous setup/cleanup pair keyed like `LaunchedEffect`.

use crate::composable;
use crate::runtime::composer::ComposeCtx;
use std::sync::Arc;
use std::sync::Mutex;

struct DisposableState<T: PartialEq> {
    prev_key: Option<T>,
    cleanup: Option<Box<dyn FnOnce() + Send>>,
}

/// Run a synchronous setup/cleanup pair whenever the key changes.
pub struct DisposableEffect<T: PartialEq + Clone + Send + 'static> {
    key: T,
}

impl<T: PartialEq + Clone + Send + 'static> DisposableEffect<T> {
    pub fn new(key: T) -> Self {
        Self { key }
    }

    /// `#[composable]`: its internal remember/attach_cleanup takes a stable base from the
    /// `build` call site.
    #[composable]
    pub fn build<F: FnOnce() + Send + 'static>(
        self,
        ctx: &mut ComposeCtx,
        effect: impl Fn(T) -> F + Send + 'static,
    ) {
        // `remember_handle` for the same reason as `LaunchedEffect`: bookkeeping, never written.
        let state: Arc<Mutex<DisposableState<T>>> = ctx.remember_handle(|| {
            Arc::new(Mutex::new(DisposableState {
                prev_key: None,
                cleanup: None,
            }))
        });

        let state_clone = Arc::clone(&state);
        let key_changed = {
            let s = state_clone.lock().unwrap();
            s.prev_key.as_ref() != Some(&self.key) || s.cleanup.is_none()
        };

        if key_changed {
            // Nothing in the composition body may observe or mutate the installed effect: a later
            // panic in this pass must leave the old cleanup in place. Cleanup and setup use separate
            // post-commit queues so every forgotten observer runs before any remembered observer.
            let state_for_cleanup = Arc::clone(&state_clone);
            ctx.post_cleanup(move || {
                // User code runs outside the guard. A panicking cleanup must not poison the mutex,
                // and a re-entrant cleanup must not deadlock.
                let previous = {
                    let mut s = state_for_cleanup.lock().unwrap();
                    s.cleanup.take()
                };
                if let Some(cleanup) = previous {
                    cleanup();
                }
            });

            let state_for_setup = Arc::clone(&state_clone);
            let key = self.key.clone();
            ctx.post_setup(move || {
                let next = Box::new(effect(key.clone())) as Box<dyn FnOnce() + Send>;
                let mut s = state_for_setup.lock().unwrap();
                s.cleanup = Some(next);
                s.prev_key = Some(key);
            });

            // Registered once per (re)start: the callback lives in this slot's map until the slot
            // is dropped, and it only reads the stable `Arc` captured above.
            let state_for_remove = Arc::clone(&state_clone);
            ctx.remember_on_forget(move || {
                let taken = {
                    let mut s = state_for_remove.lock().unwrap();
                    s.cleanup.take()
                };
                // Outside the lock, same reason as above: this runs during composition teardown and
                // a panic here must not take the whole effect mechanism down with it.
                if let Some(cleanup) = taken {
                    cleanup();
                }
            });
        }
    }
}
