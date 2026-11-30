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
    assert_eq!(desktop_state(false, false, true), S::Initialized);
    assert_eq!(
        desktop_state(true, true, false),
        S::Created,
        "hidden beats focus"
    );
    assert_eq!(
        desktop_state(true, true, true),
        S::Created,
        "an occluded window is not interactive"
    );
    assert_eq!(desktop_state(true, false, false), S::Started);
    assert_eq!(desktop_state(true, false, true), S::Resumed);
}

#[test]
fn losing_focus_and_regaining_it_walks_the_owner_down_and_back() {
    let owner = LifecycleOwner::new();
    owner.move_to(desktop_state(true, false, true));
    assert_eq!(owner.current_state(), LifecycleState::Resumed);

    owner.move_to(desktop_state(true, false, false));
    assert_eq!(owner.current_state(), LifecycleState::Started);

    owner.move_to(desktop_state(true, true, false));
    assert_eq!(owner.current_state(), LifecycleState::Created);

    owner.move_to(desktop_state(true, false, true));
    assert_eq!(owner.current_state(), LifecycleState::Resumed);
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
