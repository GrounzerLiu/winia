use super::*;
use std::sync::{Arc, Mutex};

fn recorder() -> (Arc<Mutex<Vec<LifecycleEvent>>>, impl LifecycleObserver) {
    struct Recorder(Arc<Mutex<Vec<LifecycleEvent>>>);
    impl LifecycleObserver for Recorder {
        fn on_event(&self, event: LifecycleEvent) {
            self.0.lock().unwrap().push(event);
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    (log.clone(), Recorder(log))
}

#[test]
fn states_are_ordered_from_destroyed_to_resumed() {
    assert!(LifecycleState::Resumed.is_at_least(LifecycleState::Started));
    assert!(LifecycleState::Started.is_at_least(LifecycleState::Created));
    assert!(LifecycleState::Created.is_at_least(LifecycleState::Initialized));
    assert!(!LifecycleState::Created.is_at_least(LifecycleState::Started));
    assert!(LifecycleState::Destroyed < LifecycleState::Initialized);
}

#[test]
fn moving_up_emits_every_intermediate_event_in_order() {
    let owner = LifecycleOwner::new();
    let (log, observer) = recorder();
    owner.add_observer(observer);

    assert!(owner.move_to(LifecycleState::Resumed));
    assert_eq!(owner.current_state(), LifecycleState::Resumed);
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            LifecycleEvent::Create,
            LifecycleEvent::Start,
            LifecycleEvent::Resume
        ]
    );
}

#[test]
fn moving_down_emits_pause_then_stop() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let (log, observer) = recorder();
    owner.add_observer(observer);

    assert!(owner.move_to(LifecycleState::Created));
    assert_eq!(
        *log.lock().unwrap(),
        vec![LifecycleEvent::Pause, LifecycleEvent::Stop]
    );
}

#[test]
fn destroying_from_resumed_walks_down_through_every_state() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let (log, observer) = recorder();
    owner.add_observer(observer);

    assert!(owner.move_to(LifecycleState::Destroyed));
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            LifecycleEvent::Pause,
            LifecycleEvent::Stop,
            LifecycleEvent::Destroy
        ]
    );
    assert_eq!(owner.current_state(), LifecycleState::Destroyed);
}

#[test]
fn destroyed_is_terminal() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    owner.move_to(LifecycleState::Destroyed);
    let (log, observer) = recorder();
    owner.add_observer(observer);

    assert!(
        !owner.move_to(LifecycleState::Resumed),
        "no state may leave Destroyed"
    );
    assert!(!owner.send(LifecycleEvent::Create));
    assert_eq!(owner.current_state(), LifecycleState::Destroyed);
    assert!(
        log.lock().unwrap().is_empty(),
        "and no event is emitted either"
    );
}

#[test]
fn moving_to_the_current_state_is_a_no_op() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Started);
    let (log, observer) = recorder();
    owner.add_observer(observer);

    assert!(!owner.move_to(LifecycleState::Started));
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn a_removed_observer_stops_receiving_events() {
    let owner = LifecycleOwner::new();
    let (log, observer) = recorder();
    let id = owner.add_observer(observer);
    assert_eq!(owner.observer_count(), 1);

    owner.move_to(LifecycleState::Created);
    owner.remove_observer(id);
    assert_eq!(owner.observer_count(), 0);
    owner.move_to(LifecycleState::Started);

    assert_eq!(*log.lock().unwrap(), vec![LifecycleEvent::Create]);
}

#[test]
fn send_emits_exactly_one_event_and_ignores_a_wrong_direction() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Started);
    let (log, observer) = recorder();
    owner.add_observer(observer);

    assert!(
        !owner.send(LifecycleEvent::Pause),
        "Pause from Started moves nothing"
    );
    assert_eq!(
        owner.current_state(),
        LifecycleState::Started,
        "Pause from Started is a no-op"
    );
    assert!(log.lock().unwrap().is_empty());

    assert!(owner.send(LifecycleEvent::Stop));
    assert_eq!(owner.current_state(), LifecycleState::Created);
    assert_eq!(*log.lock().unwrap(), vec![LifecycleEvent::Stop]);
}

#[test]
fn the_state_is_readable_reactively() {
    let owner = LifecycleOwner::new();
    assert_eq!(owner.state().peek(), LifecycleState::Initialized);
    owner.move_to(LifecycleState::Resumed);
    assert_eq!(owner.state().peek(), LifecycleState::Resumed);
}

#[test]
fn the_desktop_mapping_covers_every_combination() {
    use LifecycleState as S;
    assert_eq!(desktop_state(false, false, false), S::Initialized);
    assert_eq!(
        desktop_state(false, true, true),
        S::Initialized,
        "no window yet"
    );
    assert_eq!(desktop_state(true, false, false), S::Created, "hidden");
    assert_eq!(
        desktop_state(true, false, true),
        S::Created,
        "hidden beats focus"
    );
    assert_eq!(
        desktop_state(true, true, false),
        S::Started,
        "visible, unfocused"
    );
    assert_eq!(desktop_state(true, true, true), S::Resumed);
}

#[test]
fn losing_focus_and_regaining_it_walks_the_owner_down_and_back() {
    let owner = LifecycleOwner::new();
    owner.move_to(desktop_state(true, true, true));
    assert_eq!(owner.current_state(), LifecycleState::Resumed);

    owner.move_to(desktop_state(true, true, false));
    assert_eq!(owner.current_state(), LifecycleState::Started);

    owner.move_to(desktop_state(true, false, false));
    assert_eq!(owner.current_state(), LifecycleState::Created);

    owner.move_to(desktop_state(true, true, true));
    assert_eq!(owner.current_state(), LifecycleState::Resumed);
}

/// A window created with `visible=false` is not "started": nothing may begin work for a surface the
/// user cannot see yet.
#[test]
fn a_hidden_window_never_reaches_started() {
    let owner = LifecycleOwner::new();
    let (log, observer) = recorder();
    owner.add_observer(observer);

    owner.move_to(desktop_state(true, false, false));
    assert_eq!(owner.current_state(), LifecycleState::Created);
    assert_eq!(*log.lock().unwrap(), vec![LifecycleEvent::Create]);

    owner.move_to(desktop_state(true, true, false));
    assert_eq!(owner.current_state(), LifecycleState::Started);
}

fn effect_host(
    ctx: &mut crate::runtime::composer::ComposeCtx<'_>,
    log: &Arc<Mutex<Vec<&'static str>>>,
) {
    let enter = log.clone();
    let exit = log.clone();
    super::lifecycle_effect(
        ctx,
        LifecycleState::Started,
        move || enter.lock().unwrap().push("enter"),
        move || exit.lock().unwrap().push("exit"),
    );
}

#[test]
fn the_effect_enters_at_the_threshold_and_exits_below_it() {
    let owner = LifecycleOwner::new();
    let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(owner.clone()));
    let mut frame = |composer: &mut crate::runtime::composer::Composer,
                     log: &Arc<Mutex<Vec<&'static str>>>| {
        composer.compose(|ctx| effect_host(ctx, log));
    };

    // Initialized is below the threshold: nothing runs.
    frame(&mut composer, &log);
    assert!(
        log.lock().unwrap().is_empty(),
        "a hidden window has no active work"
    );

    owner.move_to(LifecycleState::Started);
    frame(&mut composer, &log);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter"],
        "becoming visible starts the work"
    );

    // A transition that stays above the threshold must not restart it.
    owner.move_to(LifecycleState::Resumed);
    frame(&mut composer, &log);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter"],
        "focus alone does not re-enter"
    );

    owner.move_to(LifecycleState::Created);
    frame(&mut composer, &log);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter", "exit"],
        "hiding stops it"
    );

    owner.move_to(LifecycleState::Resumed);
    frame(&mut composer, &log);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter", "exit", "enter"],
        "and restoring restarts it"
    );
}

#[test]
fn leaving_the_composition_while_active_runs_the_exit() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(owner.clone()));
    composer.compose(|ctx| effect_host(ctx, &log));
    assert_eq!(*log.lock().unwrap(), vec!["enter"]);

    drop(composer);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter", "exit"],
        "the slot's cleanup releases what the effect opened"
    );
}

#[test]
fn a_composer_without_an_owner_runs_nothing() {
    let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.compose(|ctx| effect_host(ctx, &log));
    assert!(
        log.lock().unwrap().is_empty(),
        "a bare composer has no window lifecycle to honor"
    );
}

#[test]
fn a_view_model_survives_recomposition_and_hiding() {
    #[derive(Clone)]
    struct Counter(u32);

    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let store = owner.view_model_store();
    let first = store.get_or_insert(|| Counter(1));
    assert_eq!(first.0, 1);

    let run_count = Arc::new(Mutex::new(0u32));
    let counted = run_count.clone();
    let again = store.get_or_insert(|| {
        *counted.lock().unwrap() += 1;
        Counter(99)
    });
    assert_eq!(again.0, 1, "the stored value wins over a new init");
    assert_eq!(*run_count.lock().unwrap(), 0, "and init is not even called");

    owner.move_to(LifecycleState::Created);
    assert_eq!(
        store.get::<Counter>().map(|c| c.0),
        Some(1),
        "hiding does not clear it"
    );
    owner.move_to(LifecycleState::Resumed);
    assert_eq!(store.get::<Counter>().map(|c| c.0), Some(1));
}

#[test]
fn destroying_the_owner_clears_the_store() {
    #[derive(Clone)]
    struct Marker(u32);

    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let store = owner.view_model_store();
    store.get_or_insert(|| Marker(7));
    assert_eq!(store.len(), 1);

    owner.move_to(LifecycleState::Destroyed);
    assert!(
        store.is_empty(),
        "a destroyed window takes its view models with it"
    );
}

#[test]
fn observers_see_the_store_still_populated_when_destroy_fires() {
    #[derive(Clone)]
    struct Marker(u32);

    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let store = owner.view_model_store();
    store.get_or_insert(|| Marker(7));

    let seen = Arc::new(Mutex::new(None));
    let record = seen.clone();
    let store_reader = store.clone();
    owner.add_observer(move |event: LifecycleEvent| {
        if event == LifecycleEvent::Destroy {
            *record.lock().unwrap() = store_reader.get::<Marker>().map(|m| m.0);
        }
    });

    owner.move_to(LifecycleState::Destroyed);
    assert_eq!(
        *seen.lock().unwrap(),
        Some(7),
        "cleanup during ON_DESTROY can still read the value it is releasing"
    );
    assert!(store.is_empty(), "and it is dropped afterwards");
}

#[test]
fn remember_view_model_falls_back_to_remember_without_a_window() {
    #[crate::composable]
    fn host(ctx: &mut crate::runtime::composer::ComposeCtx, runs: &Arc<Mutex<u32>>) {
        let counted = runs.clone();
        let value: u32 = super::remember_view_model(ctx, || {
            *counted.lock().unwrap() += 1;
            5
        });
        assert_eq!(value, 5);
    }

    let runs = Arc::new(Mutex::new(0u32));
    let mut composer = crate::runtime::composer::Composer::new();
    for _ in 0..2 {
        composer.compose(|ctx| host(ctx, &runs));
    }
    assert_eq!(
        *runs.lock().unwrap(),
        1,
        "without an owner it behaves like remember_value: once per slot"
    );
}

#[test]
fn each_step_emits_only_the_events_it_actually_crosses() {
    let cases = [
        (
            LifecycleState::Initialized,
            LifecycleState::Created,
            vec![LifecycleEvent::Create],
        ),
        (
            LifecycleState::Created,
            LifecycleState::Started,
            vec![LifecycleEvent::Start],
        ),
        (
            LifecycleState::Started,
            LifecycleState::Resumed,
            vec![LifecycleEvent::Resume],
        ),
        (
            LifecycleState::Created,
            LifecycleState::Resumed,
            vec![LifecycleEvent::Start, LifecycleEvent::Resume],
        ),
        (
            LifecycleState::Resumed,
            LifecycleState::Started,
            vec![LifecycleEvent::Pause],
        ),
        (
            LifecycleState::Started,
            LifecycleState::Created,
            vec![LifecycleEvent::Stop],
        ),
        (
            LifecycleState::Resumed,
            LifecycleState::Created,
            vec![LifecycleEvent::Pause, LifecycleEvent::Stop],
        ),
    ];
    for (from, to, expected) in cases {
        let owner = LifecycleOwner::new();
        owner.move_to(from);
        let (log, observer) = recorder();
        owner.add_observer(observer);
        assert!(owner.move_to(to), "{from:?} -> {to:?} must move");
        assert_eq!(*log.lock().unwrap(), expected, "{from:?} -> {to:?}");
    }
}

#[test]
fn nothing_returns_to_initialized() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Started);
    let (log, observer) = recorder();
    owner.add_observer(observer);
    assert!(!owner.move_to(LifecycleState::Initialized));
    assert_eq!(owner.current_state(), LifecycleState::Started);
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn send_rejects_an_event_that_is_not_the_next_rung() {
    let owner = LifecycleOwner::new();

    // From Initialized only Create is legal.
    assert!(!owner.send(LifecycleEvent::Start), "Start skips Created");
    assert!(!owner.send(LifecycleEvent::Resume));
    assert!(!owner.send(LifecycleEvent::Pause));
    assert_eq!(owner.current_state(), LifecycleState::Initialized);

    owner.move_to(LifecycleState::Created);
    assert!(!owner.send(LifecycleEvent::Create), "Create is behind us");
    assert!(!owner.send(LifecycleEvent::Resume), "Resume skips Started");
    assert_eq!(owner.current_state(), LifecycleState::Created);

    owner.move_to(LifecycleState::Resumed);
    assert!(
        !owner.send(LifecycleEvent::Stop),
        "Stop from Resumed skips Pause"
    );
    assert!(!owner.send(LifecycleEvent::Create));
    assert!(owner.send(LifecycleEvent::Pause));
    assert_eq!(owner.current_state(), LifecycleState::Started);

    // Destroy is legal from anything still alive, at any depth.
    assert!(owner.send(LifecycleEvent::Destroy));
    assert_eq!(owner.current_state(), LifecycleState::Destroyed);
}

#[test]
fn move_to_walks_only_the_rungs_it_needs() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Created);
    let (log, observer) = recorder();
    owner.add_observer(observer);
    owner.move_to(LifecycleState::Destroyed);
    assert_eq!(*log.lock().unwrap(), vec![LifecycleEvent::Destroy]);
}

#[test]
fn a_racing_first_insert_stores_exactly_one_value() {
    #[derive(Clone, Debug)]
    struct Marker(u32);

    let store = ViewModelStore::default();
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let mut handles = Vec::new();
    for n in 0..8u32 {
        let store = store.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            store.get_or_insert(|| Marker(n))
        }));
    }
    let returned: Vec<u32> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap().0)
        .collect();

    assert_eq!(store.len(), 1, "one slot, no matter how many racers");
    let stored = store.get::<Marker>().expect("a value is stored").0;
    assert!(
        returned.iter().all(|value| *value == stored),
        "every caller must receive the stored instance, not its own discarded one: {returned:?} vs {stored}"
    );
}

#[test]
fn an_unwound_pass_does_not_lose_the_enter() {
    let owner = LifecycleOwner::new();
    // Already active, so the FIRST pass is the one that detects the crossing — and that is the pass
    // that unwinds, which is exactly the case a flag flipped during composition would lose.
    owner.move_to(LifecycleState::Resumed);
    let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(owner.clone()));

    let panicked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = panicked.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        composer.compose(|ctx| {
            effect_host(ctx, &log);
            if !flag.swap(true, std::sync::atomic::Ordering::SeqCst) {
                panic!("composition unwinds before commit");
            }
        });
    }));
    assert!(outcome.is_err(), "the panic propagates out of compose");
    assert!(
        log.lock().unwrap().is_empty(),
        "an uncommitted pass must not run its side effects"
    );

    composer.compose(|ctx| effect_host(ctx, &log));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter"],
        "the transition is retried on the next committed pass"
    );
}

fn keyed_host(
    ctx: &mut crate::runtime::composer::ComposeCtx<'_>,
    key: &u64,
    log: &Arc<Mutex<Vec<String>>>,
) {
    let enter = log.clone();
    let exit = log.clone();
    let tag = *key;
    super::lifecycle_effect_keyed(
        ctx,
        LifecycleState::Started,
        key,
        move || enter.lock().unwrap().push(format!("enter {tag}")),
        move || exit.lock().unwrap().push(format!("exit {tag}")),
    );
}

#[test]
fn a_changed_key_restarts_the_effect_after_tearing_it_down() {
    let owner = LifecycleOwner::new();
    owner.move_to(LifecycleState::Resumed);
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(owner.clone()));

    composer.compose(|ctx| keyed_host(ctx, &1u64, &log));
    assert_eq!(*log.lock().unwrap(), vec!["enter 1"]);

    composer.compose(|ctx| keyed_host(ctx, &1u64, &log));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter 1"],
        "a stable key does not restart"
    );

    composer.compose(|ctx| keyed_host(ctx, &2u64, &log));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter 1", "exit 1", "enter 2"],
        "a changed key tears down first, then starts the new body"
    );
}

#[test]
fn a_key_change_while_inactive_waits_for_the_next_activation() {
    let owner = LifecycleOwner::new();
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mut composer = crate::runtime::composer::Composer::new();
    composer.set_lifecycle_owner(Some(owner.clone()));

    // Initialized: below the threshold, so nothing runs whatever the key is.
    composer.compose(|ctx| keyed_host(ctx, &1u64, &log));
    composer.compose(|ctx| keyed_host(ctx, &2u64, &log));
    assert!(log.lock().unwrap().is_empty());

    owner.move_to(LifecycleState::Started);
    composer.compose(|ctx| keyed_host(ctx, &2u64, &log));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["enter 2"],
        "activation uses the key that is current, not the one it started with"
    );
}

#[test]
fn activity_callbacks_map_to_the_documented_states() {
    use super::android::{apply, target_for};
    use LifecycleState as S;
    assert_eq!(target_for(LifecycleEvent::Create), S::Created);
    assert_eq!(target_for(LifecycleEvent::Start), S::Started);
    assert_eq!(target_for(LifecycleEvent::Resume), S::Resumed);
    assert_eq!(target_for(LifecycleEvent::Pause), S::Started);
    assert_eq!(target_for(LifecycleEvent::Stop), S::Created);
    assert_eq!(target_for(LifecycleEvent::Destroy), S::Destroyed);

    let owner = LifecycleOwner::new();
    for event in [
        LifecycleEvent::Create,
        LifecycleEvent::Start,
        LifecycleEvent::Resume,
    ] {
        apply(&owner, event);
    }
    assert_eq!(
        owner.current_state(),
        S::Resumed,
        "the usual foreground sequence"
    );

    apply(&owner, LifecycleEvent::Pause);
    assert_eq!(owner.current_state(), S::Started);
    apply(&owner, LifecycleEvent::Stop);
    assert_eq!(owner.current_state(), S::Created);
    apply(&owner, LifecycleEvent::Destroy);
    assert_eq!(owner.current_state(), S::Destroyed);
}

#[test]
fn queued_activity_callbacks_are_taken_once_in_order() {
    use super::android::{notify, take_pending};

    // Drain anything another test left behind: the queue is process-global.
    take_pending();
    notify(LifecycleEvent::Start);
    notify(LifecycleEvent::Resume);
    assert_eq!(
        take_pending(),
        vec![LifecycleEvent::Start, LifecycleEvent::Resume]
    );
    assert!(
        take_pending().is_empty(),
        "the queue is empty after a drain"
    );
}

#[test]
fn a_duplicate_activity_callback_does_not_move_the_owner_twice() {
    use super::android::apply;
    let owner = LifecycleOwner::new();
    let (log, observer) = recorder();
    owner.add_observer(observer);

    apply(&owner, LifecycleEvent::Start);
    apply(&owner, LifecycleEvent::Start);
    assert_eq!(
        *log.lock().unwrap(),
        vec![LifecycleEvent::Create, LifecycleEvent::Start],
        "a repeated onStart is the same target, so nothing extra is emitted"
    );
}

#[test]
fn activity_codes_decode_to_their_events() {
    use super::android::event_from_code;
    assert_eq!(event_from_code(1), Some(LifecycleEvent::Create));
    assert_eq!(event_from_code(2), Some(LifecycleEvent::Start));
    assert_eq!(event_from_code(3), Some(LifecycleEvent::Resume));
    assert_eq!(event_from_code(4), Some(LifecycleEvent::Pause));
    assert_eq!(event_from_code(5), Some(LifecycleEvent::Stop));
    assert_eq!(event_from_code(6), Some(LifecycleEvent::Destroy));
    assert_eq!(event_from_code(0), None, "0 is not a callback");
    assert_eq!(event_from_code(7), None);
}

/// The owner hangs off a window's composer, so the application root and a bare composer have none. This
/// pins that contract: an effect composed there must not run.
#[test]
fn a_composer_without_an_owner_runs_no_effect() {
    let mut composer = crate::runtime::composer::Composer::new();
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    for _ in 0..2 {
        let flag = ran.clone();
        let exit = ran.clone();
        composer.compose(move |ctx| {
            assert!(
                lifecycle_owner(ctx).is_none(),
                "a bare composer has no window, so no owner"
            );
            assert!(lifecycle_state(ctx).is_none());
            lifecycle_effect(
                ctx,
                LifecycleState::Started,
                move || flag.store(true, std::sync::atomic::Ordering::SeqCst),
                move || exit.store(true, std::sync::atomic::Ordering::SeqCst),
            );
        });
    }
    assert!(
        !ran.load(std::sync::atomic::Ordering::SeqCst),
        "neither enter nor exit may run without an owner"
    );
}
