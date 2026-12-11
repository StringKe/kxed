use super::*;

#[test]
fn configured_queues_are_bounded_and_others_are_not() {
    let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
    let first = slots.try_acquire(Some("reports")).unwrap();
    let _second = slots.try_acquire(Some("reports")).unwrap();
    assert!(slots.try_acquire(Some("reports")).is_none());
    assert_eq!(slots.available("reports"), 0);
    drop(first);
    assert_eq!(slots.available("reports"), 1);
    assert!(slots.try_acquire(Some("reports")).is_some());
    assert!(slots.try_acquire(Some("default")).is_some());
    assert!(slots.try_acquire(None).is_some());
    assert_eq!(slots.available("default"), usize::MAX);
}

#[test]
fn a_declared_queue_gets_the_default_bound_and_keeps_a_configured_one() {
    let slots = QueueSlots::new(&[QueueSettings::new("mail", 2).with_consume(false)]);
    slots.declare("reports", 3);
    slots.declare("mail", 9);
    assert_eq!(slots.available("reports"), 3);
    assert_eq!(slots.available("mail"), 2);
    assert_eq!(slots.consumed(), vec![("reports".to_owned(), 3)]);
}

#[test]
fn a_paused_queue_admits_nothing_and_keeps_what_is_running() {
    let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
    let running = slots.try_acquire(Some("reports")).unwrap();
    let paused = BTreeSet::from(["reports".to_owned(), "default".to_owned()]);
    slots.apply(&paused, &BTreeMap::new());
    assert!(slots.try_acquire(Some("reports")).is_none());
    assert!(slots.try_acquire(Some("default")).is_none());
    assert_eq!(slots.available("reports"), 0);
    assert_eq!(slots.available("default"), 0);
    let reports = &slots.states()[1];
    assert_eq!((reports.paused, reports.running), (true, 1));
    // 只为承接控制而建的 default 计数器不成为新的领取 lane。
    assert_eq!(slots.consumed(), vec![("reports".to_owned(), 2)]);
    slots.apply(&BTreeSet::new(), &BTreeMap::new());
    assert_eq!(slots.available("reports"), 1);
    assert_eq!(slots.available("default"), usize::MAX);
    drop(running);
}

#[test]
fn a_queue_declared_after_it_was_paused_stays_paused_and_becomes_a_lane() {
    let slots = QueueSlots::new(&[]);
    slots.apply(&BTreeSet::from(["mail".to_owned()]), &BTreeMap::new());
    assert!(slots.consumed().is_empty());
    slots.declare("mail", 3);
    assert_eq!(slots.available("mail"), 0);
    assert_eq!(slots.consumed(), vec![("mail".to_owned(), 3)]);
    slots.apply(&BTreeSet::new(), &BTreeMap::new());
    assert_eq!(slots.available("mail"), 3);
}

#[test]
fn a_concurrency_override_applies_until_it_is_withdrawn() {
    let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
    let limits = BTreeMap::from([("reports".to_owned(), 1)]);
    slots.apply(&BTreeSet::new(), &limits);
    let _first = slots.try_acquire(Some("reports")).unwrap();
    assert!(slots.try_acquire(Some("reports")).is_none());
    assert_eq!(slots.limit("reports"), 1);
    let raised = BTreeMap::from([("reports".to_owned(), 5)]);
    slots.apply(&BTreeSet::new(), &raised);
    assert_eq!(slots.available("reports"), 4);
    slots.apply(&BTreeSet::new(), &BTreeMap::new());
    assert_eq!((slots.limit("reports"), slots.available("reports")), (2, 1));
}

#[test]
fn lowering_limit_while_full_blocks_until_in_flight_drains_below_new_limit() {
    let slots = QueueSlots::new(&[QueueSettings::new("reports", 2)]);
    let first = slots.try_acquire(Some("reports")).unwrap();
    let second = slots.try_acquire(Some("reports")).unwrap();

    let limits = BTreeMap::from([("reports".to_owned(), 1)]);
    assert!(!slots.apply(&BTreeSet::new(), &limits));
    assert_eq!(slots.available("reports"), 0);
    assert!(slots.try_acquire(Some("reports")).is_none());

    drop(first);
    assert_eq!(slots.available("reports"), 0);
    assert!(slots.try_acquire(Some("reports")).is_none());

    drop(second);
    assert_eq!(slots.available("reports"), 1);
    let third = slots.try_acquire(Some("reports"));
    assert!(third.is_some());
    assert_eq!(slots.available("reports"), 0);
}
