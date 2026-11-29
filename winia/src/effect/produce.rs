//! produce_state: an async producer that feeds a State.

use crate::composable;
use crate::effect::launched::LaunchedEffect;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;

/// Run an async producer that writes into a State (Compose's produceState).
///
/// The state starts at initial and is returned to the caller to read in composition. The producer
/// receives a clone of the same handle, so it publishes with state.set(..); a new key cancels the
/// running producer. Only the latest pending key starts after retired producers stop, so an
/// intermediate key may never start. Leaving the composition cancels it for good.
///
/// This is the bridge for a source that is not a watch channel: an API with a callback, a socket,
/// a query with intermediate results. For a watch::Receiver use observe_watch, which also
/// re-subscribes when the receiver is replaced; for a value that only has to follow a computation
/// use snapshot_flow.
///
/// Timing is LaunchedEffect's: the producer starts inside its Tokio task after the composition
/// commits and after retired producers stop. A producer panic marks the generation inactive so the
/// same key retries on the next composition. Use `side_effect` for work that must see the finished
/// tree.
#[composable]
pub fn produce_state<T, K, F>(
    ctx: &mut ComposeCtx,
    initial: T,
    key: K,
    producer: impl FnOnce(State<T>) -> F + Send + 'static,
) -> State<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
    K: PartialEq + Clone + Send + 'static,
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let state = ctx.remember(|| initial);
    let produced = state.clone();
    // LaunchedEffect owns the key/restart/teardown contract. Handing it a closure that captures the
    // State keeps the two halves one unit: the producer's lifetime is this call site's, not the
    // handle's, so a caller that drops the returned State still owns a cancelled producer.
    LaunchedEffect::new(key).build(ctx, move |_| async move {
        producer(produced).await;
    });
    state
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn drive(rt: &tokio::runtime::Runtime) {
        rt.block_on(async {
            for _ in 0..60 {
                tokio::task::yield_now().await;
            }
        });
    }

    /// The producer starts after composition and runs inside the spawned task.
    #[test]
    fn the_producer_starts_after_composition_inside_its_task() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let _entered = rt.enter();
        let composer_thread = std::thread::current().id();
        let (tx, rx) = std::sync::mpsc::channel();
        let log = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let mut composer = crate::runtime::composer::Composer::new();

        composer.compose(|ctx: &mut ComposeCtx| {
            let l = log.clone();
            let _ = produce_state(ctx, 0u32, (), move |_state| {
                l.lock().unwrap().push("producer");
                tx.send(std::thread::current().id()).unwrap();
                async {}
            });
            log.lock().unwrap().push("compose");
        });

        let producer_thread = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the producer ran");
        assert_eq!(
            *log.lock().unwrap(),
            vec!["compose", "producer"],
            "the producer must start after composition inside its task"
        );
        assert_ne!(
            producer_thread, composer_thread,
            "the producer must run on a runtime worker, not the composer thread"
        );
    }

    /// The producer publishes into the returned state, and a new key restarts it.
    #[test]
    fn the_producer_feeds_the_state_and_a_key_change_restarts_it() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = rt.enter();
        let starts: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
        let kept: Arc<Mutex<Option<State<u32>>>> = Arc::new(Mutex::new(None));
        let mut composer = crate::runtime::composer::Composer::new();

        let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
            let starts = starts.clone();
            let kept = kept.clone();
            composer.compose(move |ctx: &mut ComposeCtx| {
                let state = produce_state(ctx, 0u32, key, move |state| async move {
                    starts.lock().unwrap().push(key);
                    state.set(key);
                    // Parked: only a restart or a teardown ends this producer.
                    std::future::pending::<()>().await;
                });
                *kept.lock().unwrap() = Some(state);
            });
            composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
        };

        frame(&mut composer, 1);
        drive(&rt);
        assert_eq!(*starts.lock().unwrap(), vec![1], "the producer ran once");
        assert_eq!(kept.lock().unwrap().as_ref().unwrap().peek(), 1);

        frame(&mut composer, 2);
        drive(&rt);
        assert_eq!(
            *starts.lock().unwrap(),
            vec![1, 2],
            "a key change restarts the producer"
        );
        assert_eq!(kept.lock().unwrap().as_ref().unwrap().peek(), 2);
    }

    /// A composition that panics before commit leaves the old producer installed and discards
    /// the queued replacement.
    #[test]
    fn a_failed_composition_does_not_restart_the_producer() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = rt.enter();
        let starts = Arc::new(Mutex::new(Vec::<u32>::new()));
        let should_panic = Arc::new(AtomicBool::new(false));
        let mut composer = crate::runtime::composer::Composer::new();
        let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
            let starts = starts.clone();
            let should_panic = should_panic.clone();
            composer.compose(move |ctx: &mut ComposeCtx| {
                let _ = produce_state(ctx, 0u32, key, move |_| async move {
                    starts.lock().unwrap().push(key);
                    std::future::pending::<()>().await;
                });
                if should_panic.load(Ordering::SeqCst) {
                    panic!("composition failed before commit");
                }
            });
        };

        frame(&mut composer, 1);
        drive(&rt);
        should_panic.store(true, Ordering::SeqCst);
        let failed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frame(&mut composer, 2)));
        assert!(failed.is_err());
        drive(&rt);
        assert_eq!(*starts.lock().unwrap(), vec![1]);

        should_panic.store(false, Ordering::SeqCst);
        frame(&mut composer, 2);
        drive(&rt);
        assert_eq!(*starts.lock().unwrap(), vec![1, 2]);
    }

    /// A producer panic runs in the LaunchedEffect body, so it retries the same key.
    #[test]
    fn a_panicking_producer_retries_the_same_key() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = rt.enter();
        let attempts = Arc::new(AtomicUsize::new(0));
        let replacement_started = Arc::new(AtomicBool::new(false));
        let mut composer = crate::runtime::composer::Composer::new();
        let mut frame = |composer: &mut crate::runtime::composer::Composer| {
            let attempts = attempts.clone();
            let replacement_started = replacement_started.clone();
            composer.compose(move |ctx: &mut ComposeCtx| {
                let _ = produce_state(ctx, 0u32, (), move |_| async move {
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        panic!("producer blew up");
                    }
                    replacement_started.store(true, Ordering::SeqCst);
                    std::future::pending::<()>().await;
                });
            });
        };

        frame(&mut composer);
        drive(&rt);
        assert_eq!(attempts.load(Ordering::SeqCst), 1, "the first producer ran");
        assert!(!replacement_started.load(Ordering::SeqCst));

        frame(&mut composer);
        drive(&rt);
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            2,
            "the same key retries the producer"
        );
        assert!(
            replacement_started.load(Ordering::SeqCst),
            "the replacement producer starts"
        );
    }

    /// Leaving the composition drops the producer's future instead of leaving it parked.
    #[test]
    fn leaving_the_composition_cancels_the_producer() {
        struct Marker(Arc<Mutex<Vec<&'static str>>>, &'static str);
        impl Drop for Marker {
            fn drop(&mut self) {
                self.0.lock().unwrap().push(self.1);
            }
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = rt.enter();
        let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let mut composer = crate::runtime::composer::Composer::new();

        let l = log.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let _ = produce_state(ctx, 0u32, (), move |_state| async move {
                let _guard = Marker(l, "producer dropped");
                std::future::pending::<()>().await;
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
        drive(&rt);
        assert!(
            log.lock().unwrap().is_empty(),
            "the producer is parked, nothing dropped yet"
        );

        // A frame that does not mention it: the composition point is gone.
        composer.compose(|_ctx: &mut ComposeCtx| {});
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
        drive(&rt);
        assert_eq!(
            *log.lock().unwrap(),
            vec!["producer dropped"],
            "leaving the composition must cancel the producer"
        );
    }
}
