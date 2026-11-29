//! Tests for the effect subsystem.

use super::*;
use crate::runtime::composer::ComposeCtx;
use crate::runtime::state::State;

// Effects are not layout citizens.

/// An effect occupies no layout node, so it does not shift its neighbours.
///
/// This is the regression test for the reason `remember_on_forget` exists. The cleanup used to
/// ride on an implicit LEAF NODE, which was a real child of the enclosing container: an effect
/// sitting between two rows of a `Column(spacing = 10)` pushed the second row from y=29 to y=39,
/// i.e. opened a one-spacing gap that nothing in the layout asked for.
#[test]
fn an_effect_adds_no_layout_node_and_no_spacing_slot() {
    let sample = |with_effect: bool| -> (Vec<f32>, usize) {
        let mut composer = crate::runtime::composer::Composer::new();
        composer.compose(|ctx: &mut ComposeCtx| {
            crate::layout::Column::new()
                .spacing(10.0)
                .build(ctx, |ctx| {
                    crate::components::Text::new("first").build(ctx);
                    if with_effect {
                        DisposableEffect::new(()).build(ctx, |_| Box::new(|| {}));
                    }
                    crate::components::Text::new("second").build(ctx);
                });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 300.0, 0.0, 300.0));
        let nodes = composer.arena_nodes();
        let root = composer.layout_root_idx().expect("root");
        let ys = nodes[root]
            .children
            .iter()
            .map(|&c| nodes[c].position.y)
            .collect();
        (ys, nodes.len())
    };
    let (plain, plain_nodes) = sample(false);
    let (with, with_nodes) = sample(true);
    assert_eq!(
        with, plain,
        "an effect must not move its neighbours: without it {plain:?}, with it {with:?}"
    );
    assert_eq!(
        with_nodes, plain_nodes,
        "and it must not allocate a layout node: {plain_nodes} vs {with_nodes}"
    );
}

/// Dropping the whole `Composer` runs the callbacks too.
///
/// This is the path with no explicit collector, and it used to work by accident: the callback
/// rode on a `LayoutNode`, which has a `Drop` that fires `on_remove`. Moving the callback into
/// the slot dropped that guarantee — measured on `remember_infinite_transition`: its animation id
/// stayed in the global table after the composer went away (1 before the drop, still 1 after).
/// `Slot` has its own `Drop` now, and this pins it.
#[test]
fn dropping_the_composer_runs_the_forget_callbacks() {
    use std::sync::Arc as StdArc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let ran = StdArc::new(AtomicUsize::new(0));
    {
        let mut composer = crate::runtime::composer::Composer::new();
        let r = ran.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let r2 = r.clone();
            DisposableEffect::new(()).build(ctx, move |_| {
                let r3 = r2.clone();
                Box::new(move || {
                    r3.fetch_add(1, Ordering::SeqCst);
                })
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
        assert_eq!(
            ran.load(Ordering::SeqCst),
            0,
            "nothing has been removed yet"
        );
    }
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "dropping the composer must run the cleanup, not leak it"
    );
}
// DisposableEffect: the lifecycle it promises.

/// Setup runs once for one key, and a key change runs the OLD cleanup before the new setup.
/// The order matters: a setup that installs a listener and a cleanup that removes it must not
/// overlap, or the new listener is removed by the old cleanup.
#[test]
fn a_key_change_runs_the_old_cleanup_before_the_new_setup() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
        let l = log.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let l2 = l.clone();
            DisposableEffect::new(key).build(ctx, move |k| {
                l.lock().unwrap().push(format!("setup {k}"));
                // The effect closure is `Fn`, so it may be called again: clone per call.
                let l3 = l2.clone();
                Box::new(move || l3.lock().unwrap().push(format!("cleanup {k}")))
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    };
    frame(&mut composer, 1);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup 1".to_string()],
        "first frame: setup only"
    );
    frame(&mut composer, 1);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup 1".to_string()],
        "the same key must not re-run the effect"
    );
    frame(&mut composer, 2);
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            "setup 1".to_string(),
            "cleanup 1".to_string(),
            "setup 2".to_string()
        ],
        "key change: old cleanup, then new setup"
    );
}

/// Setup is deferred until the composition body has finished.
#[test]
fn disposable_effect_setup_waits_until_after_composition() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<&'static str>::new()));
    let mut composer = crate::runtime::composer::Composer::new();

    composer.compose(|ctx: &mut ComposeCtx| {
        let l = log.clone();
        DisposableEffect::new(()).build(ctx, move |_| {
            l.lock().unwrap().push("setup");
            Box::new(|| {})
        });
        log.lock().unwrap().push("compose");
    });

    assert_eq!(
        *log.lock().unwrap(),
        vec!["compose", "setup"],
        "setup must run after the composition body"
    );
}

/// A key change that panics before commit leaves the old effect installed.
#[test]
fn a_failed_composition_does_not_restart_a_disposable_effect() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
    let mut composer = crate::runtime::composer::Composer::new();

    let l = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let l2 = l.clone();
        DisposableEffect::new(1u32).build(ctx, move |k| {
            l2.lock().unwrap().push(format!("setup {k}"));
            let l3 = l2.clone();
            Box::new(move || l3.lock().unwrap().push(format!("cleanup {k}")))
        });
    });

    let l = log.clone();
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        composer.compose(move |ctx: &mut ComposeCtx| {
            let l2 = l.clone();
            DisposableEffect::new(2u32).build(ctx, move |k| {
                l2.lock().unwrap().push(format!("setup {k}"));
                let l3 = l2.clone();
                Box::new(move || l3.lock().unwrap().push(format!("cleanup {k}")))
            });
            panic!("composition failed before commit");
        });
    }));
    assert!(failed.is_err(), "the test composition must panic");
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup 1".to_string()],
        "a failed composition must not clean up or restart the effect"
    );

    drop(composer);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup 1".to_string(), "cleanup 1".to_string()],
        "the old effect must remain installed until the composer is dropped"
    );
}

/// Leaving the composition runs the last cleanup.
#[test]
fn leaving_the_composition_runs_the_cleanup() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    let show = crate::runtime::state::State::new(true);
    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let l = log.clone();
        let s = show.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            if s.get() {
                let l2 = l.clone();
                DisposableEffect::new(()).build(ctx, move |_| {
                    l.lock().unwrap().push("setup".to_string());
                    let l3 = l2.clone();
                    Box::new(move || l3.lock().unwrap().push("cleanup".to_string()))
                });
            }
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    };
    frame(&mut composer);
    assert_eq!(*log.lock().unwrap(), vec!["setup".to_string()]);
    show.set(false);
    frame(&mut composer);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup".to_string(), "cleanup".to_string()],
        "the branch is gone, so the cleanup must have run"
    );
}

/// A PANICKING cleanup must not poison the effect's lock. The cleanup used to run with the
/// mutex guard alive, so a panic left it poisoned and every later `lock().unwrap()` in that
/// effect panicked — the instance was dead for the rest of the run. The cleanup is called
/// outside the guard now, so the next key change still works.
#[test]
fn a_panicking_cleanup_does_not_kill_the_effect() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let setups = StdArc::new(StdMutex::new(0usize));
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
        let n = setups.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let n2 = n.clone();
            DisposableEffect::new(key).build(ctx, move |k| {
                *n.lock().unwrap() += 1;
                let cleanup: Box<dyn FnOnce() + Send> = if k == 1 {
                    // The FIRST effect's cleanup panics; the second's is well behaved.
                    Box::new(|| panic!("cleanup blew up"))
                } else {
                    let _ = n2.clone();
                    Box::new(|| {})
                };
                cleanup
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    };
    frame(&mut composer, 1);
    // The key change runs the panicking cleanup. Swallow it: this test is about what the lock
    // looks like afterwards, not about propagating a caller's panic.
    let panicked =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frame(&mut composer, 2)));
    assert!(panicked.is_err(), "the caller's cleanup really did panic");
    assert_eq!(
        *setups.lock().unwrap(),
        1,
        "setup 2 had not run yet when the panic escaped"
    );

    // Retry the SAME key. The failed cleanup left no installed cleanup, so the next pass must
    // retry setup 2 instead of mistaking the stale key for an already-installed effect.
    frame(&mut composer, 2);
    assert_eq!(
        *setups.lock().unwrap(),
        2,
        "the same key retries setup after a panicking cleanup"
    );

    // The effect still works after that retry as well.
    frame(&mut composer, 3);
    assert_eq!(
        *setups.lock().unwrap(),
        3,
        "a panicking cleanup must not poison the effect's lock: setup 3 has to run"
    );
}

// observe_watch: which channel is it actually listening to.

/// A REPLACED receiver is re-subscribed. The first version spawned once behind a `started`
/// flag, so a different channel at the same call site was silently ignored and the state kept
/// following the old one forever.
#[test]
fn observe_watch_follows_a_replaced_receiver() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _e = rt.enter();
    let (tx1, rx1) = tokio::sync::watch::channel(1u32);
    let (tx2, rx2) = tokio::sync::watch::channel(2u32);
    let mut composer = crate::runtime::composer::Composer::new();
    let mut compose_with = |composer: &mut crate::runtime::composer::Composer,
                            rx: tokio::sync::watch::Receiver<u32>| {
        composer.compose(move |ctx: &mut ComposeCtx| {
            let v = observe_watch(ctx, rx.clone(), 0);
            let _ = v.get();
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    };
    compose_with(&mut composer, rx1.clone());
    // Same call site, a DIFFERENT channel: this is the replacement.
    compose_with(&mut composer, rx2.clone());
    // Drive the runtime so the spawned subscription tasks reach their first await.
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });
    // Send on both channels; only the CURRENT one may reach the state.
    tx1.send(11).unwrap();
    tx2.send(22).unwrap();
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });
    // Read the slot's value by composing once more with the same receiver. The value has to come
    // back through an AtomicU32: `compose` takes a `move` closure, so a plain `let mut seen`
    // would be captured BY VALUE and the assignment inside would never leave the closure.
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen_out = seen.clone();
    let r2 = rx2.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let v = observe_watch(ctx, r2.clone(), 0);
        seen_out.store(v.get(), std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(
        seen.load(std::sync::atomic::Ordering::SeqCst),
        22,
        "the state must follow the REPLACED receiver (22), not the one it started on (11)"
    );
}

// LaunchedEffect: post-apply start and replacement order.

/// The block factory is deferred until the composition body has finished and runs inside its task.
#[test]
fn launched_effect_start_waits_until_after_composition() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<&'static str>::new()));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();

    composer.compose(|ctx: &mut ComposeCtx| {
        let l = log.clone();
        LaunchedEffect::new(()).build(ctx, move |_scope| {
            l.lock().unwrap().push("launched");
            async {}
        });
        log.lock().unwrap().push("compose");
    });

    assert_eq!(
        *log.lock().unwrap(),
        vec!["compose"],
        "the block factory must not run synchronously during composition"
    );
    rt.block_on(async {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        *log.lock().unwrap(),
        vec!["compose", "launched"],
        "the block factory runs after composition inside the spawned task"
    );
}

/// The block factory runs on a Tokio worker rather than the composer thread.
#[test]
fn launched_effect_factory_runs_on_a_runtime_worker() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex, mpsc};
    use std::time::Duration;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let composer_thread = std::thread::current().id();
    let (tx, rx) = mpsc::channel();
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(()).build(ctx, move |_| {
            tx.send(std::thread::current().id()).unwrap();
            async {}
        });
    });

    let factory_thread = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the factory ran");
    assert_ne!(
        factory_thread, composer_thread,
        "the factory runs inside its task"
    );
}

/// A key change that panics before commit leaves the old task running.
#[test]
fn a_failed_composition_does_not_restart_a_launched_effect() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    struct Marker(StdArc<StdMutex<Vec<&'static str>>>, &'static str);
    impl Drop for Marker {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(self.1);
        }
    }

    let log = StdArc::new(StdMutex::new(Vec::<&'static str>::new()));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();

    let l = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let l2 = l.clone();
        LaunchedEffect::new(1u32).build(ctx, move |_scope| {
            let l3 = l2.clone();
            async move {
                let _guard = Marker(l3.clone(), "old dropped");
                l3.lock().unwrap().push("old start");
                std::future::pending::<()>().await;
            }
        });
    });
    rt.block_on(async {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    });

    let l = log.clone();
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        composer.compose(move |ctx: &mut ComposeCtx| {
            let l2 = l.clone();
            LaunchedEffect::new(2u32).build(ctx, move |_scope| {
                let l3 = l2.clone();
                async move {
                    l3.lock().unwrap().push("new start");
                }
            });
            panic!("composition failed before commit");
        });
    }));
    assert!(failed.is_err(), "the test composition must panic");
    rt.block_on(async {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        *log.lock().unwrap(),
        vec!["old start"],
        "a failed composition must not abort or replace the old task"
    );

    drop(composer);
    rt.block_on(async {
        for _ in 0..40 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        *log.lock().unwrap(),
        vec!["old start", "old dropped"],
        "the old task must remain installed until the composer is dropped"
    );
}

/// A key change ABORTS the old body (a parked future is dropped, it does not linger) and runs the
/// replacement exactly once.
///
/// This arm pins the ABORT, not the join: on a `current_thread` runtime the abort lands before the
/// replacement is polled either way, so deleting the join still passes here. The join is pinned
/// separately by `a_replacement_waits_for_the_aborted_body_to_stop`, which runs on a two-worker
/// runtime and gives the old body's Drop enough time to be observably still running.
#[test]
fn a_launched_effect_key_change_aborts_the_old_body() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    struct Marker(StdArc<StdMutex<Vec<&'static str>>>, &'static str);
    impl Drop for Marker {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(self.1);
        }
    }
    let log = StdArc::new(StdMutex::new(Vec::<&'static str>::new()));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _e = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
        let l = log.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let l2 = l.clone();
            LaunchedEffect::new(key).build(ctx, move |_scope| {
                let l3 = l2.clone();
                async move {
                    // Held across an await, so it is dropped only when this future is dropped
                    // (aborted) or completes.
                    let _guard = Marker(l3.clone(), "old dropped");
                    l3.lock().unwrap().push("old start");
                    // Park forever: only the abort ends this body.
                    std::future::pending::<()>().await;
                }
            });
        });
        composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    };
    frame(&mut composer, 1);
    rt.block_on(async {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        *log.lock().unwrap(),
        vec!["old start"],
        "the first body started and parked"
    );

    // Replace it with a body that logs when it starts.
    let l = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let l2 = l.clone();
        LaunchedEffect::new(2u32).build(ctx, move |_scope| {
            let l3 = l2.clone();
            async move {
                l3.lock().unwrap().push("new start");
            }
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..40 {
            tokio::task::yield_now().await;
        }
    });

    let seen = log.lock().unwrap().clone();
    let dropped_at = seen.iter().position(|e| *e == "old dropped");
    let started_at = seen.iter().position(|e| *e == "new start");
    assert!(
        dropped_at.is_some(),
        "the aborted body was dropped, not left parked: {seen:?}"
    );
    assert!(started_at.is_some(), "the replacement body ran: {seen:?}");
    assert_eq!(
        seen.iter().filter(|e| **e == "new start").count(),
        1,
        "and it ran exactly once: {seen:?}"
    );
}
/// After a frame_tick broadcast, with_frame_nanos returns a fresh timestamp (not the initial 0).
#[test]
fn frame_clock_ticks_and_waits() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        let fut = with_frame_nanos();
        frame_tick();
        let v = fut.await;
        assert!(v > 0, "the frame timestamp must be > 0 (got {v})");
        // The second tick returns a newer timestamp.
        let fut2 = with_frame_nanos();
        std::thread::sleep(std::time::Duration::from_millis(2));
        frame_tick();
        let v2 = fut2.await;
        assert!(
            v2 > v,
            "the second tick's timestamp must increase ({v} -> {v2})"
        );
    });
}

// observe_watch: leaving the composition stops the subscription.

/// Removing the composition point stops the watch task.
///
/// The task is spawned on the runtime directly (`rt.spawn`, not `CoroutineScope::spawn`), so
/// `ScopeState::drop` does not know about it, and dropping an `AbortHandle` cancels nothing.
/// Before the `on_forget` hook was added the task outlived the slot and kept writing the
/// `State` after the composition point (and every reader of it) was gone.
#[test]
fn observe_watch_stops_when_the_composition_point_is_removed() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _e = rt.enter();
    let (tx, rx) = tokio::sync::watch::channel(1u32);
    let mut composer = crate::runtime::composer::Composer::new();
    let kept: StdArc<StdMutex<Option<State<u32>>>> = StdArc::new(StdMutex::new(None));

    let k = kept.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let v = observe_watch(ctx, rx.clone(), 0);
        *k.lock().unwrap() = Some(v);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });

    let state = kept
        .lock()
        .unwrap()
        .clone()
        .expect("the effect returned a state");
    assert_eq!(
        state.peek(),
        1,
        "the subscription seeds the channel's current value"
    );

    // A frame that does not mention the effect: the slot is dropped, so its forget callback
    // runs and has to abort the task.
    composer.compose(|_ctx: &mut ComposeCtx| {});
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });

    let _ = tx.send(2);
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        state.peek(),
        1,
        "a removed composition point must stop listening: the task outlived its slot"
    );
}

// remember_updated_state.

/// The handle follows the latest value, and the write is silent.
///
/// A `LaunchedEffect::new(())` body closes over what it captured when it started; this is the
/// handle it reads instead. The write must not schedule a recompose: the value changed because
/// this composition ran, so a second frame would be pure waste.
#[test]
fn remember_updated_state_follows_the_latest_value_without_scheduling_a_recompose() {
    let mut composer = crate::runtime::composer::Composer::new();
    let kept: std::sync::Arc<std::sync::Mutex<Option<State<u32>>>> =
        std::sync::Arc::new(std::sync::Mutex::new(None));

    let k = kept.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let latest = remember_updated_state(ctx, 1u32);
        *k.lock().unwrap() = Some(latest.clone());
        let _ = latest.get();
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    assert_eq!(
        kept.lock().unwrap().as_ref().unwrap().peek(),
        1,
        "the first composition seeds the handle"
    );

    // Same call site, a new value.
    composer.compose(|ctx: &mut ComposeCtx| {
        let _ = remember_updated_state(ctx, 2u32);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    assert_eq!(
        kept.lock().unwrap().as_ref().unwrap().peek(),
        2,
        "the handle must follow the latest value across recompositions"
    );
    assert!(
        !composer.has_pending_states(),
        "the silent write must not schedule another recompose"
    );
}

// CoroutineScope: cancelled by the composition point.

/// The scope cancels with its composition point, even while a clone is still alive.
///
/// Teardown used to hang off `ScopeState::drop`, i.e. off the refcount: any caller that kept a
/// clone (a struct field, a task spawned directly on the runtime) kept every task running past the
/// point that owned it. The cancellation is registered as an `on_forget` callback now.
#[test]
fn a_scope_is_cancelled_by_its_composition_point_not_by_refcount() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};

    struct Marker(StdArc<StdMutex<Vec<&'static str>>>, &'static str);
    impl Drop for Marker {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(self.1);
        }
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _e = rt.enter();
    let log: StdArc<StdMutex<Vec<&'static str>>> = StdArc::new(StdMutex::new(Vec::new()));
    let kept: StdArc<StdMutex<Option<CoroutineScope>>> = StdArc::new(StdMutex::new(None));
    let mut composer = crate::runtime::composer::Composer::new();

    let k = kept.clone();
    let l = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let scope = remember_coroutine_scope(ctx);
        let l2 = l.clone();
        scope.spawn(async move {
            let _guard = Marker(l2, "task dropped");
            // Park forever: only the scope's teardown ends this.
            std::future::pending::<()>().await;
        });
        // Keep a clone OUTSIDE the composition: refcount teardown would never run.
        *k.lock().unwrap() = Some(scope);
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    });
    assert!(
        log.lock().unwrap().is_empty(),
        "the task is parked, nothing dropped yet"
    );

    // The composition point goes away; the clone in `kept` does not.
    composer.compose(|_ctx: &mut ComposeCtx| {});
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    });

    assert_eq!(
        *log.lock().unwrap(),
        vec!["task dropped"],
        "the scope must cancel with its composition point, even while a clone is still alive"
    );
}

// side_effect: after the composition commits.

/// Post-commit phases run cleanup, then setup, then SideEffect after the composition body.
#[test]
fn post_apply_callbacks_run_after_the_whole_composition_is_built() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log: StdArc<StdMutex<Vec<&'static str>>> = StdArc::new(StdMutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();

    let l1 = log.clone();
    let l2 = log.clone();
    let log_in = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        let l = l1.clone();
        side_effect(ctx, move || l.lock().unwrap().push("side effect"));
        DisposableEffect::new(1u32).build(ctx, move |_| {
            l2.lock().unwrap().push("setup");
            Box::new(|| {})
        });
        log_in.lock().unwrap().push("compose");
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));

    assert_eq!(
        *log.lock().unwrap(),
        vec!["compose", "setup", "side effect"],
        "Compose lifecycle setup precedes SideEffect, and both follow the composition body"
    );
}

/// It runs once per composition, and not at all on a pass that does not happen.
#[test]
fn a_side_effect_does_not_run_when_the_composition_does_not() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let runs: StdArc<StdMutex<usize>> = StdArc::new(StdMutex::new(0));
    let mut composer = crate::runtime::composer::Composer::new();

    let r = runs.clone();
    assert!(
        composer.recompose(move |ctx: &mut ComposeCtx| {
            side_effect(ctx, move || *r.lock().unwrap() += 1);
        }),
        "a fresh composer has work to do"
    );
    assert_eq!(*runs.lock().unwrap(), 1, "one composition, one run");

    // Nothing is pending: `recompose` short-circuits and the content never runs.
    assert!(!composer.recompose(|_ctx: &mut ComposeCtx| {}));
    assert_eq!(
        *runs.lock().unwrap(),
        1,
        "an idle frame must not re-run the side effect"
    );
}

/// The replacement waits for the aborted body to STOP, not just to be told to stop.
///
/// The single-threaded arm above cannot show this: on a current-thread runtime the abort lands
/// before the replacement is polled either way, so deleting the join still passes. Here the old
/// body's Drop blocks for a moment, which turns "did the replacement start before the old one
/// was gone" into a fact instead of a race — without the join the new body runs immediately on
/// the other worker and sees the flag still unset.
#[test]
fn a_replacement_waits_for_the_aborted_body_to_stop() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc as StdArc, Mutex as StdMutex, mpsc};
    use std::time::Duration;

    /// The old body's Drop blocks until the test releases it, so "the replacement has not
    /// started yet" is a fact the test controls rather than a race it hopes to win.
    struct GatedStop {
        gate: StdMutex<Option<mpsc::Receiver<()>>>,
        entered: StdArc<AtomicBool>,
        stopped: StdArc<AtomicBool>,
    }
    impl Drop for GatedStop {
        fn drop(&mut self) {
            self.entered.store(true, Ordering::SeqCst);
            if let Some(rx) = self.gate.lock().unwrap().take() {
                let _ = rx.recv_timeout(Duration::from_secs(5));
            }
            self.stopped.store(true, Ordering::SeqCst);
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();

    let (release, wait) = mpsc::channel::<()>();
    let old_started = StdArc::new(AtomicBool::new(false));
    let drop_entered = StdArc::new(AtomicBool::new(false));
    let old_stopped = StdArc::new(AtomicBool::new(false));
    let replacement_ran = StdArc::new(AtomicBool::new(false));
    let mut composer = crate::runtime::composer::Composer::new();

    let started = old_started.clone();
    let gate = StdMutex::new(Some(wait));
    let entered = drop_entered.clone();
    let stopped = old_stopped.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(1u32).build(ctx, move |_| {
            let started = started.clone();
            let gate = gate.lock().unwrap().take();
            let entered = entered.clone();
            let stopped = stopped.clone();
            async move {
                started.store(true, Ordering::SeqCst);
                let _guard = GatedStop {
                    gate: StdMutex::new(gate),
                    entered,
                    stopped,
                };
                std::future::pending::<()>().await;
            }
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));

    // Wait until the old body is really running; a spawn that has not been polled holds no guard.
    rt.block_on(async {
        for _ in 0..500 {
            if old_started.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    assert!(old_started.load(Ordering::SeqCst), "the old body started");

    let ran = replacement_ran.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(2u32).build(ctx, move |_| {
            let ran = ran.clone();
            async move {
                ran.store(true, Ordering::SeqCst);
            }
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));

    // The aborted body is now inside its Drop, blocked on the gate. With the join the
    // replacement CANNOT have started: it is parked on the old task finishing.
    rt.block_on(async {
        for _ in 0..500 {
            if drop_entered.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    assert!(
        drop_entered.load(Ordering::SeqCst),
        "the aborted body reached its Drop"
    );
    assert!(
        !replacement_ran.load(Ordering::SeqCst),
        "the replacement started while the aborted body was still being dropped: the join is missing"
    );

    release.send(()).expect("the gate is still open");
    rt.block_on(async {
        for _ in 0..2000 {
            if replacement_ran.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    // `old_stopped` is set by the Drop that released the gate, so asserting it here would be
    // vacuous; the gate having been released and the replacement running is the real evidence.
    assert!(
        replacement_ran.load(Ordering::SeqCst),
        "and then the replacement ran"
    );
}
/// A task spawned through the effect body's scope dies with the composition point.
///
/// scope.spawn puts the task in ScopeState.handles, and that list is only aborted by the
/// scope's on_forget (or by ScopeState::drop). A task that captured a scope clone keeps the Arc
/// alive, so drop never runs: without the registration the task outlives its slot forever.
#[test]
fn a_scope_spawned_task_dies_with_the_effect() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};

    struct Marker(StdArc<StdMutex<Vec<&'static str>>>, &'static str);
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
    let log: StdArc<StdMutex<Vec<&'static str>>> = StdArc::new(StdMutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();

    let l = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(1u32).build(ctx, move |scope| {
            // The task holds a scope clone, which is what keeps the Arc alive after the body
            // finishes: refcount teardown alone can never abort it.
            let keep = scope.clone();
            scope.spawn(async move {
                let _guard = Marker(l, "spawned task dropped");
                let _keep = keep;
                std::future::pending::<()>().await;
            });
            async {}
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..30 {
            tokio::task::yield_now().await;
        }
    });
    assert!(
        log.lock().unwrap().is_empty(),
        "the spawned task is parked, nothing dropped yet"
    );

    // The composition point goes away; the spawned task must go with it.
    composer.compose(|_ctx: &mut ComposeCtx| {});
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..30 {
            tokio::task::yield_now().await;
        }
    });

    assert_eq!(
        *log.lock().unwrap(),
        vec!["spawned task dropped"],
        "a task spawned through the effect's scope must die with the composition point"
    );
}
/// A key change cancels the tasks the OLD body spawned, not just the body itself.
///
/// The body is handed the composition scope, so `scope.spawn` children are part of that body: a
/// restart has to take them down with it, the way a Compose coroutine cancels its children.
#[test]
fn a_key_change_cancels_the_tasks_the_old_body_spawned() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};

    struct Marker(StdArc<StdMutex<Vec<&'static str>>>, &'static str);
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
    let log: StdArc<StdMutex<Vec<&'static str>>> = StdArc::new(StdMutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();

    let l = log.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(1u32).build(ctx, move |scope| {
            scope.spawn(async move {
                let _guard = Marker(l, "child of key 1");
                std::future::pending::<()>().await;
            });
            async {}
        });
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..30 {
            tokio::task::yield_now().await;
        }
    });
    assert!(log.lock().unwrap().is_empty(), "the child task is parked");

    // Same slot, new key: the body restarts, and its children go with it.
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(2u32).build(ctx, |_| async {});
    });
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..30 {
            tokio::task::yield_now().await;
        }
    });

    assert_eq!(
        *log.lock().unwrap(),
        vec!["child of key 1"],
        "the old body's child must be cancelled by the restart"
    );
}

/// Rapid 1→2→3 restarts must keep every retired supervisor in the join chain.
#[test]
fn rapid_key_changes_preserve_the_oldest_join() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc as StdArc, mpsc};
    use std::time::Duration;

    struct GatedStop {
        gate: mpsc::Receiver<()>,
        drop_entered: StdArc<AtomicBool>,
        stopped: StdArc<AtomicBool>,
    }
    impl Drop for GatedStop {
        fn drop(&mut self) {
            self.drop_entered.store(true, Ordering::SeqCst);
            let _ = self.gate.recv_timeout(Duration::from_secs(5));
            self.stopped.store(true, Ordering::SeqCst);
        }
    }

    fn wait_for(flag: &AtomicBool) {
        for _ in 0..2000 {
            if flag.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("timed out waiting for the effect state");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();
    let started = StdArc::new(AtomicBool::new(false));
    let drop_entered = StdArc::new(AtomicBool::new(false));
    let stopped = StdArc::new(AtomicBool::new(false));
    let key2_factory = StdArc::new(AtomicBool::new(false));
    let (release, gate) = mpsc::channel();
    let (third_tx, third_rx) = mpsc::channel();

    let mut frame = |composer: &mut crate::runtime::composer::Composer,
                     key: u32,
                     gate: Option<mpsc::Receiver<()>>,
                     third: Option<mpsc::Sender<()>>| {
        let started = started.clone();
        let drop_entered = drop_entered.clone();
        let stopped = stopped.clone();
        let key2_factory = key2_factory.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            LaunchedEffect::new(key).build(ctx, move |_| {
                if key == 2 {
                    key2_factory.store(true, Ordering::SeqCst);
                }
                async move {
                    if key == 1 {
                        started.store(true, Ordering::SeqCst);
                        let _guard = GatedStop {
                            gate: gate.expect("key 1 owns the stop gate"),
                            drop_entered,
                            stopped,
                        };
                    }
                    if key == 3 {
                        third
                            .expect("key 3 owns the start signal")
                            .send(())
                            .unwrap();
                    }
                    std::future::pending::<()>().await;
                }
            });
        });
    };

    frame(&mut composer, 1, Some(gate), None);
    wait_for(&started);
    frame(&mut composer, 2, None, None);
    wait_for(&drop_entered);
    let key2_factory_ran_early = key2_factory.load(Ordering::SeqCst);
    frame(&mut composer, 3, None, Some(third_tx));

    let key3_overlapped = third_rx.recv_timeout(Duration::from_millis(200)).is_ok();
    release.send(()).unwrap();
    wait_for(&stopped);
    if !key3_overlapped {
        third_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("key 3 starts after key 1 stops");
    }

    assert!(
        !key2_factory_ran_early,
        "key 2 factory ran before key 1 stopped"
    );
    assert!(!key3_overlapped, "key 3 started before key 1 stopped");
    assert!(
        !key2_factory.load(Ordering::SeqCst),
        "superseded key 2 never starts"
    );
}

/// A child spawned by the old body's cancellation Drop must not escape its closed generation scope.
#[test]
fn a_cancellation_drop_cannot_spawn_into_the_replacement_generation() {
    use std::sync::Arc as StdArc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct LateSpawn {
        scope: CoroutineScope,
        spawned: StdArc<AtomicBool>,
        dropped: StdArc<AtomicBool>,
    }
    impl Drop for LateSpawn {
        fn drop(&mut self) {
            let spawned = self.spawned.clone();
            self.scope.spawn(async move {
                spawned.store(true, Ordering::SeqCst);
            });
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let started = StdArc::new(AtomicBool::new(false));
    let spawned = StdArc::new(AtomicBool::new(false));
    let dropped = StdArc::new(AtomicBool::new(false));
    let replacement_started = StdArc::new(AtomicBool::new(false));
    let mut composer = crate::runtime::composer::Composer::new();

    let st = started.clone();
    let sp = spawned.clone();
    let dr = dropped.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(1u32).build(ctx, move |scope| {
            let guard = LateSpawn {
                scope,
                spawned: sp,
                dropped: dr,
            };
            async move {
                st.store(true, Ordering::SeqCst);
                let _guard = guard;
                std::future::pending::<()>().await;
            }
        });
    });
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });
    assert!(started.load(Ordering::SeqCst), "the old body started");

    let replacement = replacement_started.clone();
    composer.compose(move |ctx: &mut ComposeCtx| {
        LaunchedEffect::new(2u32).build(ctx, move |_| {
            let replacement = replacement.clone();
            async move {
                replacement.store(true, Ordering::SeqCst);
                std::future::pending::<()>().await;
            }
        });
    });
    rt.block_on(async {
        for _ in 0..1000 {
            if replacement_started.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        // Give any escaped child a bounded chance to run before the assertion.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    });

    assert!(
        replacement_started.load(Ordering::SeqCst),
        "the replacement body started"
    );
    assert!(dropped.load(Ordering::SeqCst), "the old body was dropped");
    assert!(
        !spawned.load(Ordering::SeqCst),
        "a late child escaped the closed scope"
    );
}

/// Compose apply order is all old cleanups, then all new setups, then SideEffects.
#[test]
fn all_old_cleanups_precede_any_new_setup() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
        let a = log.clone();
        let b = log.clone();
        let side = log.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            DisposableEffect::new(("a", key)).build(ctx, move |(name, key)| {
                let cleanup_log = a.clone();
                a.lock().unwrap().push(format!("setup {name}{key}"));
                Box::new(move || {
                    cleanup_log
                        .lock()
                        .unwrap()
                        .push(format!("cleanup {name}{key}"))
                })
            });
            DisposableEffect::new(("b", key)).build(ctx, move |(name, key)| {
                let cleanup_log = b.clone();
                b.lock().unwrap().push(format!("setup {name}{key}"));
                Box::new(move || {
                    cleanup_log
                        .lock()
                        .unwrap()
                        .push(format!("cleanup {name}{key}"))
                })
            });
            side_effect(ctx, move || {
                side.lock().unwrap().push("side effect".to_string())
            });
        });
    };

    frame(&mut composer, 1);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup a1", "setup b1", "side effect"]
    );
    log.lock().unwrap().clear();
    frame(&mut composer, 2);
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            "cleanup a1",
            "cleanup b1",
            "setup a2",
            "setup b2",
            "side effect"
        ],
        "one effect's setup must not run before its sibling's old cleanup"
    );
}

/// A factory panic marks the generation inactive, so the same key retries on the next pass.
#[test]
fn a_panicking_launched_factory_retries_the_same_key() {
    use std::sync::Arc as StdArc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let attempts = StdArc::new(AtomicUsize::new(0));
    let replacement_started = StdArc::new(AtomicBool::new(false));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let attempts = attempts.clone();
        let replacement_started = replacement_started.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            LaunchedEffect::new(()).build(ctx, move |_| {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("factory blew up");
                }
                let replacement_started = replacement_started.clone();
                async move {
                    replacement_started.store(true, Ordering::SeqCst);
                    std::future::pending::<()>().await;
                }
            });
        });
    };

    frame(&mut composer);
    rt.block_on(async {
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(attempts.load(Ordering::SeqCst), 1, "the first factory ran");
    assert!(!replacement_started.load(Ordering::SeqCst));

    frame(&mut composer);
    rt.block_on(async {
        for _ in 0..100 {
            if replacement_started.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        2,
        "the same key retries the factory"
    );
    assert!(
        replacement_started.load(Ordering::SeqCst),
        "the replacement body starts"
    );
}

/// A body panic marks the generation inactive, closes its scope, and retries the same key.
#[test]
fn a_panicking_launched_body_retries_the_same_key_and_closes_its_scope() {
    use std::sync::Arc as StdArc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct Marker(StdArc<AtomicBool>);
    impl Drop for Marker {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let attempts = StdArc::new(AtomicUsize::new(0));
    let child_started = StdArc::new(AtomicBool::new(false));
    let child_dropped = StdArc::new(AtomicBool::new(false));
    let replacement_started = StdArc::new(AtomicBool::new(false));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let attempts = attempts.clone();
        let child_started = child_started.clone();
        let child_dropped = child_dropped.clone();
        let replacement_started = replacement_started.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            LaunchedEffect::new(()).build(ctx, move |scope| {
                let attempts = attempts.clone();
                let child_started = child_started.clone();
                let child_dropped = child_dropped.clone();
                let replacement_started = replacement_started.clone();
                async move {
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        let child_started_for_child = child_started.clone();
                        scope.spawn(async move {
                            child_started_for_child.store(true, Ordering::SeqCst);
                            let _guard = Marker(child_dropped);
                            std::future::pending::<()>().await;
                        });
                        for _ in 0..100 {
                            if child_started.load(Ordering::SeqCst) {
                                break;
                            }
                            tokio::task::yield_now().await;
                        }
                        assert!(child_started.load(Ordering::SeqCst), "the child started");
                        panic!("body blew up");
                    }
                    replacement_started.store(true, Ordering::SeqCst);
                    std::future::pending::<()>().await;
                }
            });
        });
    };

    frame(&mut composer);
    rt.block_on(async {
        for _ in 0..200 {
            if child_dropped.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(attempts.load(Ordering::SeqCst), 1, "the first body ran");
    assert!(
        child_dropped.load(Ordering::SeqCst),
        "body panic closes the generation scope"
    );
    assert!(!replacement_started.load(Ordering::SeqCst));

    frame(&mut composer);
    rt.block_on(async {
        for _ in 0..100 {
            if replacement_started.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        2,
        "the same key retries the body"
    );
    assert!(
        replacement_started.load(Ordering::SeqCst),
        "the replacement body starts"
    );
}
/// A panicking setup leaves no installed cleanup, so the same key retries on the next pass.
#[test]
fn a_panicking_setup_retries_the_same_key() {
    use std::sync::Arc as StdArc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let attempts = StdArc::new(AtomicUsize::new(0));
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let attempts = attempts.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            DisposableEffect::new(()).build(ctx, move |_| {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("setup blew up");
                }
                Box::new(|| {})
            });
        });
    };

    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frame(&mut composer)));
    assert!(panicked.is_err(), "the first setup really panicked");
    frame(&mut composer);
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        2,
        "the same key retries setup"
    );
}

/// A setup State write happens after dependency commit and survives as next-pass input.
#[test]
fn an_effect_setup_write_survives_the_committing_pass() {
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let value = State::new(0i32);
    let seen = StdArc::new(StdMutex::new(Vec::<i32>::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    let mut scene = || {
        let value = value.clone();
        let seen = seen.clone();
        move |ctx: &mut ComposeCtx| {
            seen.lock().unwrap().push(value.get());
            DisposableEffect::new(()).build(ctx, move |_| {
                value.set(1);
                Box::new(|| {})
            });
        }
    };

    composer.compose(scene());
    assert_eq!(*seen.lock().unwrap(), vec![0]);
    assert_eq!(value.peek(), 1, "setup ran after the composition body");
    assert!(
        composer.has_pending_states(),
        "the setup write belongs to the next pass"
    );
    composer.recompose_to_stable(&mut scene);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![0, 1],
        "the next pass observes the setup write"
    );
}

/// A removal cleanup read must not subscribe the surviving composition to that State.
#[test]
fn a_removal_cleanup_read_does_not_create_a_dependency() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let show = State::new(true);
    let read = State::new(0i32);
    let cleaned = Arc::new(AtomicBool::new(false));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx: &mut ComposeCtx| {
        if show.get() {
            let read = read.clone();
            let cleaned = cleaned.clone();
            DisposableEffect::new(()).build(ctx, move |_| {
                let read = read.clone();
                let cleaned = cleaned.clone();
                Box::new(move || {
                    let _ = read.get();
                    cleaned.store(true, Ordering::SeqCst);
                })
            });
        }
    });

    show.set(false);
    assert!(
        composer.recompose(|_ctx: &mut ComposeCtx| {}),
        "the branch is removed"
    );
    assert!(
        cleaned.load(Ordering::SeqCst),
        "the removal cleanup actually ran"
    );
    read.set(1);
    assert!(
        !composer.recompose(|_ctx: &mut ComposeCtx| {}),
        "a cleanup read must not schedule a recomposition"
    );
}

/// Effects inside an unchanged restartable group neither restart nor re-register callbacks on Skip.
#[test]
fn effects_do_not_restart_when_their_restart_group_skips() {
    use crate::runtime::composer::GroupStatus;
    use std::sync::Arc as StdArc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let skipped = StdArc::new(AtomicBool::new(false));
    let setups = StdArc::new(AtomicUsize::new(0));
    let cleanups = StdArc::new(AtomicUsize::new(0));
    let factories = StdArc::new(AtomicUsize::new(0));
    let producers = StdArc::new(AtomicUsize::new(0));
    let mut composer = crate::runtime::composer::Composer::new();

    let mut frame = |composer: &mut crate::runtime::composer::Composer| {
        let skipped = skipped.clone();
        let setups = setups.clone();
        let cleanups = cleanups.clone();
        let factories = factories.clone();
        let producers = producers.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let key = ctx.next_key();
            match ctx.start_restartable_group(
                key,
                crate::modifier::Modifier::new(),
                crate::layout::BoxLayout::new(),
            ) {
                GroupStatus::Skip => skipped.store(true, Ordering::SeqCst),
                GroupStatus::Enter => {
                    LaunchedEffect::new(()).build(ctx, move |_| {
                        factories.fetch_add(1, Ordering::SeqCst);
                        async { std::future::pending::<()>().await }
                    });
                    DisposableEffect::new(()).build(ctx, move |_| {
                        setups.fetch_add(1, Ordering::SeqCst);
                        let cleanups = cleanups.clone();
                        Box::new(move || {
                            cleanups.fetch_add(1, Ordering::SeqCst);
                        })
                    });
                    let _ = produce_state(ctx, 0u32, (), move |_| {
                        producers.fetch_add(1, Ordering::SeqCst);
                        async { std::future::pending::<()>().await }
                    });
                }
            }
            ctx.end_restartable_group();
        });
    };

    frame(&mut composer);
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..60 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(setups.load(Ordering::SeqCst), 1);
    assert_eq!(factories.load(Ordering::SeqCst), 1);
    assert_eq!(producers.load(Ordering::SeqCst), 1);

    skipped.store(false, Ordering::SeqCst);
    frame(&mut composer);
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    rt.block_on(async {
        for _ in 0..60 {
            tokio::task::yield_now().await;
        }
    });
    assert!(
        skipped.load(Ordering::SeqCst),
        "the unchanged group really skipped"
    );
    assert_eq!(setups.load(Ordering::SeqCst), 1);
    assert_eq!(factories.load(Ordering::SeqCst), 1);
    assert_eq!(producers.load(Ordering::SeqCst), 1);

    composer.compose(|_ctx: &mut ComposeCtx| {});
    composer.layout(crate::layout::Constraints::new(0.0, 100.0, 0.0, 100.0));
    assert_eq!(
        cleanups.load(Ordering::SeqCst),
        1,
        "removal still tears the effect down"
    );
}

/// A queued key-change callback from a failed composition is discarded before the next pass.
#[test]
fn a_failed_key_change_discards_queued_callbacks_on_the_next_pass() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
    let should_panic = StdArc::new(AtomicBool::new(false));
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
        let log = log.clone();
        let should_panic = should_panic.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            let setup_log = log.clone();
            DisposableEffect::new(key).build(ctx, move |key| {
                setup_log.lock().unwrap().push(format!("setup {key}"));
                let cleanup_log = log.clone();
                Box::new(move || cleanup_log.lock().unwrap().push(format!("cleanup {key}")))
            });
            if should_panic.load(Ordering::SeqCst) {
                panic!("composition failed before commit");
            }
        });
    };

    frame(&mut composer, 1);
    should_panic.store(true, Ordering::SeqCst);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frame(&mut composer, 2)));
    assert!(failed.is_err());
    assert_eq!(*log.lock().unwrap(), vec!["setup 1"]);

    should_panic.store(false, Ordering::SeqCst);
    frame(&mut composer, 2);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["setup 1", "cleanup 1", "setup 2"],
        "the failed pass's queued restart must not run twice"
    );
}

/// The same discard guarantee holds for LaunchedEffect's queued restart.
#[test]
fn a_failed_launched_key_change_is_not_replayed_on_the_next_pass() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc as StdArc, Mutex as StdMutex};
    let log = StdArc::new(StdMutex::new(Vec::<String>::new()));
    let should_panic = StdArc::new(AtomicBool::new(false));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut composer = crate::runtime::composer::Composer::new();
    let mut frame = |composer: &mut crate::runtime::composer::Composer, key: u32| {
        let log = log.clone();
        let should_panic = should_panic.clone();
        composer.compose(move |ctx: &mut ComposeCtx| {
            LaunchedEffect::new(key).build(ctx, move |_| {
                let log = log.clone();
                async move {
                    log.lock().unwrap().push(format!("start {key}"));
                    std::future::pending::<()>().await;
                }
            });
            if should_panic.load(Ordering::SeqCst) {
                panic!("composition failed before commit");
            }
        });
    };

    frame(&mut composer, 1);
    rt.block_on(async {
        for _ in 0..30 {
            tokio::task::yield_now().await;
        }
    });
    should_panic.store(true, Ordering::SeqCst);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| frame(&mut composer, 2)));
    assert!(failed.is_err());
    rt.block_on(async {
        for _ in 0..30 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(*log.lock().unwrap(), vec!["start 1"]);

    should_panic.store(false, Ordering::SeqCst);
    frame(&mut composer, 2);
    rt.block_on(async {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(
        *log.lock().unwrap(),
        vec!["start 1", "start 2"],
        "the failed pass's queued restart must not run twice"
    );
}
