//! `LaunchedEffect`: run a coroutine for a key, cancel it when the key changes or the point goes away.

use crate::composable;
use crate::effect::scope::CoroutineScope;
use crate::runtime::composer::ComposeCtx;
use futures_util::FutureExt;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tokio::task::AbortHandle;

const GENERATION_PENDING: u8 = 0;
const GENERATION_STARTED: u8 = 1;
const GENERATION_CANCELLED: u8 = 2;

struct Generation {
    /// The supervisor is never aborted by a restart. It owns the previous supervisor handle, so
    /// aborting it would detach the older body and sever the no-overlap join chain.
    supervisor: tokio::task::JoinHandle<()>,
    body: Arc<Mutex<Option<AbortHandle>>>,
    scope: CoroutineScope,
    /// CAS reserves factory execution. Cancellation and start therefore have one linearization
    /// point instead of a check-then-call race.
    phase: Arc<AtomicU8>,
    failed: Arc<AtomicBool>,
}

fn cancel_generation(generation: &Generation) {
    // The body slot is also the supervisor's start gate. Holding it while publishing cancellation
    // prevents a supervisor from registering a body after cleanup has already found the slot empty.
    let mut body_slot = generation.body.lock().unwrap();
    generation
        .phase
        .store(GENERATION_CANCELLED, Ordering::SeqCst);
    // Close before aborting the body: an old body's cancellation Drop may call scope.spawn, and
    // that late spawn must be rejected rather than surviving alongside the replacement.
    generation.scope.close();
    if let Some(body) = body_slot.take() {
        body.abort();
    }
}

fn spawn_generation<F>(
    previous: Vec<Generation>,
    parent_scope: CoroutineScope,
    block: impl FnOnce(CoroutineScope) -> F + Send + 'static,
) -> Generation
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let previous_supervisors: Vec<_> = previous.into_iter().map(|g| g.supervisor).collect();
    let scope = parent_scope.child();
    let rt = scope.rt.clone();
    let phase = Arc::new(AtomicU8::new(GENERATION_PENDING));
    let failed = Arc::new(AtomicBool::new(false));
    let body = Arc::new(Mutex::new(None));

    let task_phase = Arc::clone(&phase);
    let task_failed = Arc::clone(&failed);
    let task_body = Arc::clone(&body);
    let task_scope = scope.clone();
    let supervisor = rt.clone().spawn(async move {
        for previous in previous_supervisors {
            let _ = previous.await;
        }
        if task_phase
            .compare_exchange(
                GENERATION_PENDING,
                GENERATION_STARTED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_err()
        {
            return;
        }

        // Compose invokes the effect block inside its coroutine, not on the composer thread.
        let future = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            block(task_scope.clone())
        })) {
            Ok(future) => future,
            Err(panic) => {
                // The supervisor owns the only JoinHandle, so mark the generation before the panic
                // is captured there. The next composition can then retry the same key.
                task_failed.store(true, Ordering::SeqCst);
                task_scope.close();
                std::panic::resume_unwind(panic);
            }
        };
        let body_handle = {
            let mut slot = task_body.lock().unwrap();
            if task_phase.load(Ordering::SeqCst) == GENERATION_CANCELLED {
                return;
            }
            let body_failed = Arc::clone(&task_failed);
            let body_scope = task_scope.clone();
            let handle = rt.spawn(async move {
                if let Err(panic) = std::panic::AssertUnwindSafe(future).catch_unwind().await {
                    // Publish failure in the body task itself. Waiting for the supervisor to observe
                    // the JoinHandle left a window where a same-key compose could miss the failure.
                    body_failed.store(true, Ordering::SeqCst);
                    body_scope.close();
                    std::panic::resume_unwind(panic);
                }
            });
            *slot = Some(handle.abort_handle());
            handle
        };
        if let Err(error) = body_handle.await {
            if error.is_panic() {
                // Fallback for a panic outside the wrapped body future. The body task normally
                // publishes failure before completing; Cancelled is the restart/removal path.
                task_failed.store(true, Ordering::SeqCst);
                task_scope.close();
            }
        }
    });

    Generation {
        supervisor,
        body,
        scope,
        phase,
        failed,
    }
}

/// Internal state.
struct LaunchedEffectState<T: PartialEq> {
    prev_key: Option<T>,
    current: Option<Generation>,
    /// Retired supervisors stay here until setup consumes them. If another cleanup panics before
    /// this setup phase, the next pass must still join the retired generation before starting.
    retired: Vec<Generation>,
}

/// Run `block` in a coroutine for one key; cancel it when the key changes or the point leaves.
pub struct LaunchedEffect<T: PartialEq + Clone + Send + 'static> {
    key: T,
}

impl<T: PartialEq + Clone + Send + 'static> LaunchedEffect<T> {
    /// Create an effect for `key`. The block receives a generation scope that is cancelled on the
    /// next key change, a body panic, and composition-point disposal.
    pub fn new(key: T) -> Self {
        Self { key }
    }

    /// `#[composable]`: its internal remember/attach_cleanup takes a stable base from the
    /// `build` call site.
    #[composable]
    pub fn build<F: std::future::Future<Output = ()> + Send + 'static>(
        self,
        ctx: &mut ComposeCtx,
        block: impl FnOnce(CoroutineScope) -> F + Send + 'static,
    ) {
        let parent_scope: CoroutineScope = ctx.remember_value(CoroutineScope::from_runtime);
        crate::effect::scope::hook_scope_teardown(ctx, &parent_scope);

        let state: Arc<Mutex<LaunchedEffectState<T>>> = ctx.remember_value(|| {
            Arc::new(Mutex::new(LaunchedEffectState {
                prev_key: None,
                current: None,
                retired: Vec::new(),
            }))
        });

        let state_clone = Arc::clone(&state);
        let key_changed = {
            let s = state_clone.lock().unwrap();
            s.prev_key.as_ref() != Some(&self.key)
                || s.current.is_none()
                || !s.retired.is_empty()
                || s.current
                    .as_ref()
                    .is_some_and(|generation| generation.failed.load(Ordering::SeqCst))
        };

        if key_changed {
            let state_for_cleanup = Arc::clone(&state_clone);
            ctx.post_cleanup(move || {
                let previous = {
                    let mut s = state_for_cleanup.lock().unwrap();
                    s.current.take()
                };
                if let Some(generation) = previous {
                    cancel_generation(&generation);
                    state_for_cleanup.lock().unwrap().retired.push(generation);
                }
            });

            let state_for_setup = Arc::clone(&state_clone);
            let scope_for_setup = parent_scope.clone();
            let key = self.key.clone();
            ctx.post_setup(move || {
                let previous = {
                    let mut s = state_for_setup.lock().unwrap();
                    std::mem::take(&mut s.retired)
                };
                let generation = spawn_generation(previous, scope_for_setup, block);
                let mut s = state_for_setup.lock().unwrap();
                s.current = Some(generation);
                s.prev_key = Some(key);
            });

        }

        // Re-register every pass so per-pass sweeping keeps teardown alive while composed.
        let state_for_remove = Arc::clone(&state_clone);
        ctx.remember_on_forget(move || {
            let (current, retired) = {
                let mut s = state_for_remove.lock().unwrap();
                (s.current.take(), std::mem::take(&mut s.retired))
            };
            for generation in retired.iter().chain(current.iter()) {
                cancel_generation(generation);
            }
            // No replacement needs the join chain after removal. Aborting the newest
            // supervisors is safe because every older generation is already cancelled.
            for generation in retired.into_iter().chain(current) {
                generation.supervisor.abort();
            }
        });
    }
}
