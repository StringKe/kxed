use super::*;

type TestSubscriber = (&'static str, EventSubscriber, mpsc::Receiver<EventDelivery>);
type TestFanout = (EventFanout, Vec<TestSubscriber>, Arc<EventMetrics>);

const TEST_VERSION: u32 = 3;

fn fanout(registrations: Vec<TestSubscriber>) -> TestFanout {
    let metrics = Arc::new(EventMetrics::default());
    let mut subscribers = HashMap::new();
    for (identity, subscriber, _) in &registrations {
        subscribers
            .entry(*identity)
            .or_insert_with(|| (TEST_VERSION, Vec::new()))
            .1
            .push(subscriber.clone());
    }
    (
        EventFanout::from_subscribers(subscribers, metrics.clone()),
        registrations,
        metrics,
    )
}

fn dispatch(fanout: &EventFanout, identity: &str, payload: Bytes) {
    let Some(route) = fanout.route(identity) else {
        return;
    };
    fanout.dispatch_snapshot(identity, route.subscribers, payload);
}

#[tokio::test]
async fn single_subscriber_keeps_allocation_and_budgets_until_completion() {
    let (subscriber, receiver) = EventSubscriber::channel();
    let (fanout, mut registrations, _) = fanout(vec![("event::one", subscriber, receiver)]);
    let (_, subscriber, mut receiver) = registrations.pop().unwrap();
    let payload = Bytes::from(vec![7_u8; 64]);
    let pointer = payload.as_ptr();

    dispatch(&fanout, "event::one", payload);
    let delivery = receiver.recv().await.unwrap();

    assert_eq!(delivery.payload.as_ptr(), pointer);
    assert_eq!(fanout.inflight_bytes(), 64);
    assert_eq!(
        subscriber.bytes.available_permits(),
        EVENT_SUBSCRIBER_BYTE_CAPACITY - 64
    );
    drop(delivery);
    assert_eq!(fanout.inflight_bytes(), 0);
    assert_eq!(
        subscriber.bytes.available_permits(),
        EVENT_SUBSCRIBER_BYTE_CAPACITY
    );
}

#[tokio::test]
async fn multiple_subscribers_share_payload_and_one_process_lease() {
    let (first, first_receiver) = EventSubscriber::channel();
    let (second, second_receiver) = EventSubscriber::channel();
    let (fanout, mut registrations, _) = fanout(vec![
        ("event::many", first, first_receiver),
        ("event::many", second, second_receiver),
    ]);
    let (_, _, mut second_receiver) = registrations.pop().unwrap();
    let (_, _, mut first_receiver) = registrations.pop().unwrap();
    let payload = Bytes::from(vec![3_u8; 128]);
    let pointer = payload.as_ptr();

    dispatch(&fanout, "event::many", payload);
    let first = first_receiver.recv().await.unwrap();
    let second = second_receiver.recv().await.unwrap();

    assert_eq!(first.payload.as_ptr(), pointer);
    assert_eq!(second.payload.as_ptr(), pointer);
    assert_eq!(fanout.inflight_bytes(), 128);
    drop(first);
    assert_eq!(fanout.inflight_bytes(), 128);
    drop(second);
    assert_eq!(fanout.inflight_bytes(), 0);
}

#[test]
fn item_and_subscriber_byte_limits_drop_only_rejected_delivery() {
    let (item_subscriber, item_receiver) = EventSubscriber::channel();
    let (byte_subscriber, byte_receiver) = EventSubscriber::channel();
    let (fanout, _registrations, metrics) = fanout(vec![
        ("event::items", item_subscriber, item_receiver),
        ("event::bytes", byte_subscriber, byte_receiver),
    ]);
    for _ in 0..=EVENT_QUEUE_CAPACITY {
        dispatch(&fanout, "event::items", Bytes::from_static(b"x"));
    }
    let payload = Bytes::from(vec![0_u8; kxed_fabric::MAX_PAYLOAD]);
    for _ in 0..=(EVENT_SUBSCRIBER_BYTE_CAPACITY / payload.len()) {
        dispatch(&fanout, "event::bytes", payload.clone());
    }

    let snapshot = metrics.snapshot(fanout.inflight_bytes());
    assert_eq!(snapshot.subscriber_item_reject_total, 1);
    assert_eq!(snapshot.subscriber_byte_reject_total, 1);
    assert_eq!(snapshot.drop_total, 2);
}

#[test]
fn process_budget_is_shared_and_hard_bounded() {
    let mut registrations = Vec::new();
    for index in 0..64 {
        let identity = Box::leak(format!("event::budget::{index}").into_boxed_str());
        let (subscriber, receiver) = EventSubscriber::channel();
        registrations.push((identity as &'static str, subscriber, receiver));
    }
    let (fanout, _registrations, metrics) = fanout(registrations);
    let payload = Bytes::from(vec![1_u8; kxed_fabric::MAX_PAYLOAD]);
    for index in 0..64 {
        let identity = format!("event::budget::{index}");
        for _ in 0..16 {
            dispatch(&fanout, &identity, payload.clone());
        }
    }
    assert_eq!(fanout.inflight_bytes(), EVENT_PROCESS_BYTE_CAPACITY);

    dispatch(&fanout, "event::budget::0", payload);

    let snapshot = metrics.snapshot(fanout.inflight_bytes());
    assert_eq!(snapshot.process_byte_reject_total, 1);
    assert_eq!(snapshot.drop_total, 1);
}

#[test]
fn closed_subscriber_is_counted_and_pruned() {
    let (subscriber, receiver) = EventSubscriber::channel();
    let (fanout, _registrations, metrics) = fanout(vec![("event::closed", subscriber, receiver)]);
    drop(_registrations);

    dispatch(&fanout, "event::closed", Bytes::from_static(b"x"));

    assert!(fanout.route("event::closed").is_none());
    assert_eq!(metrics.snapshot(0).drop_total, 1);
}

#[tokio::test]
async fn remote_payload_is_queued_in_its_own_allocation() {
    let (subscriber, receiver) = EventSubscriber::channel();
    let (fanout, mut registrations, _) = fanout(vec![("event::remote", subscriber, receiver)]);
    let (_, _, mut receiver) = registrations.pop().unwrap();
    let read_buffer = Bytes::from(vec![5_u8; 64 * 1024]);
    let frame = read_buffer.slice(100..110);
    let buffer = read_buffer.as_ptr_range();

    let route = fanout.route("event::remote").unwrap();
    assert!(fanout.dispatch_remote("event::remote", route.subscribers, &frame));
    let delivery = receiver.recv().await.unwrap();

    assert_eq!(delivery.payload, frame);
    assert!(!buffer.contains(&delivery.payload.as_ptr()));
    assert_eq!(fanout.inflight_bytes(), 10);
}
