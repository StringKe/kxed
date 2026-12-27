use super::*;
use std::alloc::GlobalAlloc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::SeqCst;

mod once;
mod runner;
mod timeout;

type TestSubscriber = (&'static str, EventSubscriber, mpsc::Receiver<EventDelivery>);
type TestFanout = (EventFanout, Vec<TestSubscriber>, Arc<EventMetrics>);

fn fanout(registrations: Vec<TestSubscriber>) -> TestFanout {
    let metrics = Arc::new(EventMetrics::with_names(
        registrations.iter().map(|(name, _, _)| *name),
    ));
    let mut subscribers: HashMap<&'static str, Vec<EventSubscriber>> = HashMap::new();
    for (name, subscriber, _) in &registrations {
        subscribers
            .entry(*name)
            .or_default()
            .push(subscriber.clone());
    }
    (
        EventFanout::from_subscribers(subscribers, metrics.clone()),
        registrations,
        metrics,
    )
}

fn dispatch(fanout: &EventFanout, name: &str, payload: Bytes) {
    let Some(route) = fanout.route(name) else {
        return;
    };
    fanout.dispatch_local(name, route.local(), payload);
}

fn app() -> AppCtx {
    AppCtx::new(kxed_core::plugin::AppState::default())
}

#[tokio::test]
async fn single_subscriber_keeps_allocation_and_budgets_until_completion() {
    let (subscriber, receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (fanout, mut registrations, _) = fanout(vec![("event::one", subscriber, receiver)]);
    let (_, subscriber, mut receiver) = registrations.pop().unwrap();
    let payload = Bytes::from(vec![7_u8; 64]);
    let pointer = payload.as_ptr();

    dispatch(&fanout, "event::one", payload);
    let delivery = receiver.recv().await.unwrap();

    assert_eq!(delivery.payload.as_ptr(), pointer);
    assert_eq!(fanout.in_flight_bytes(), 64);
    assert_eq!(
        subscriber.bytes.available_permits(),
        EVENT_SUBSCRIBER_BYTE_CAPACITY - 64
    );
    drop(delivery);
    assert_eq!(fanout.in_flight_bytes(), 0);
    assert_eq!(
        subscriber.bytes.available_permits(),
        EVENT_SUBSCRIBER_BYTE_CAPACITY
    );
}

#[tokio::test]
async fn multiple_subscribers_share_payload_and_one_process_lease() {
    let (first, first_receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (second, second_receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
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
    assert_eq!(fanout.in_flight_bytes(), 128);
    drop(first);
    assert_eq!(fanout.in_flight_bytes(), 128);
    drop(second);
    assert_eq!(fanout.in_flight_bytes(), 0);
}

#[test]
fn item_and_subscriber_byte_limits_drop_only_rejected_delivery() {
    let (item_subscriber, item_receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (byte_subscriber, byte_receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (fanout, _registrations, metrics) = fanout(vec![
        ("event::items", item_subscriber, item_receiver),
        ("event::bytes", byte_subscriber, byte_receiver),
    ]);
    for _ in 0..=EVENT_QUEUE_CAPACITY {
        dispatch(&fanout, "event::items", Bytes::from_static(b"x"));
    }
    let payload = Bytes::from(vec![0_u8; crate::fabric::MAX_PAYLOAD]);
    for _ in 0..=(EVENT_SUBSCRIBER_BYTE_CAPACITY / payload.len()) {
        dispatch(&fanout, "event::bytes", payload.clone());
    }

    let snapshot = metrics.snapshot(fanout.in_flight_bytes());
    assert_eq!(snapshot.subscriber_item_reject_total, 1);
    assert_eq!(snapshot.subscriber_byte_reject_total, 1);
    assert_eq!(snapshot.drop_total, 2);
}

#[test]
fn process_budget_is_shared_and_hard_bounded() {
    let mut registrations = Vec::new();
    for index in 0..64 {
        let name = Box::leak(format!("event::budget::{index}").into_boxed_str());
        let (subscriber, receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
        registrations.push((name as &'static str, subscriber, receiver));
    }
    let (second, second_receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let shared = registrations[0].0;
    registrations.push((shared, second, second_receiver));
    let (fanout, _registrations, metrics) = fanout(registrations);
    let payload = Bytes::from(vec![1_u8; crate::fabric::MAX_PAYLOAD]);
    for index in 0..64 {
        let name = format!("event::budget::{index}");
        for _ in 0..16 {
            dispatch(&fanout, &name, payload.clone());
        }
    }
    assert_eq!(fanout.in_flight_bytes(), EVENT_PROCESS_BYTE_CAPACITY);

    dispatch(&fanout, "event::budget::0", payload);

    let snapshot = metrics.snapshot(fanout.in_flight_bytes());
    assert_eq!(snapshot.process_byte_reject_total, 2);
    assert_eq!(snapshot.drop_total, 2);
    let rendered = metrics.render(fanout.in_flight_bytes());
    assert!(rendered.contains("kxed_event_admission_reject_total{scope=\"process_bytes\"} 2"));
    assert!(rendered.contains("kxed_event_drop_total{name=\"event::budget::0\"} 2"));
    assert!(rendered.contains("kxed_event_drop_total{name=\"event::budget::1\"} 0"));
}

#[test]
fn closed_subscriber_is_counted_and_pruned() {
    let (subscriber, receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (fanout, _registrations, metrics) = fanout(vec![("event::closed", subscriber, receiver)]);
    drop(_registrations);

    dispatch(&fanout, "event::closed", Bytes::from_static(b"x"));

    assert!(fanout.route("event::closed").is_none());
    assert_eq!(metrics.snapshot(0).drop_total, 1);
}

#[tokio::test]
async fn remote_payload_is_queued_in_its_own_allocation() {
    let (subscriber, receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (fanout, mut registrations, _) = fanout(vec![("event::remote", subscriber, receiver)]);
    let (_, _, mut receiver) = registrations.pop().unwrap();
    let read_buffer = Bytes::from(vec![5_u8; 64 * 1024]);
    let frame = read_buffer.slice(100..110);
    let buffer = read_buffer.as_ptr_range();

    let route = fanout.route("event::remote").unwrap();
    assert!(fanout.dispatch_remote("event::remote", route.remote(), &frame, None));
    let delivery = receiver.recv().await.unwrap();

    assert_eq!(delivery.payload, frame);
    assert!(!buffer.contains(&delivery.payload.as_ptr()));
    assert_eq!(fanout.in_flight_bytes(), 10);
}

const PROBE_ALLOC: usize = 1_234_567;
static PROBE_ALLOCS: AtomicUsize = AtomicUsize::new(0);

struct ProbeAllocator;

// SAFETY: 全部委托给 `System`，只额外对一个特定大小的分配计数。
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for ProbeAllocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        if layout.size() == PROBE_ALLOC {
            PROBE_ALLOCS.fetch_add(1, SeqCst);
        }
        unsafe { std::alloc::System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: ProbeAllocator = ProbeAllocator;

#[test]
fn a_remote_frame_over_the_process_budget_is_rejected_before_it_is_copied() {
    let (subscriber, receiver) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (fanout, _registrations, metrics) = fanout(vec![("event::full", subscriber, receiver)]);
    let held = fanout
        .inner
        .process_bytes
        .clone()
        .try_acquire_many_owned(EVENT_PROCESS_BYTE_CAPACITY as u32)
        .expect("the whole process budget is free");
    let frame = vec![9_u8; PROBE_ALLOC];
    let route = fanout.route("event::full").unwrap();
    let before = PROBE_ALLOCS.load(SeqCst);

    assert!(!fanout.dispatch_remote("event::full", route.remote(), &frame, None));

    assert_eq!(PROBE_ALLOCS.load(SeqCst), before, "被拒绝的帧不得先被复制");
    assert_eq!(metrics.snapshot(0).process_byte_reject_total, 1);
    drop(held);
}

#[test]
fn concurrent_publishers_route_and_prune_without_losing_live_subscribers() {
    let (live_a, mut live_a_rx) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (live_b, mut live_b_rx) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (closing, closing_rx) = EventSubscriber::channel(OnDelivery::EveryProcess);
    let (fanout, _, _) = fanout(vec![
        ("event::hot", live_a, mpsc::channel(1).1),
        ("event::hot", closing, mpsc::channel(1).1),
        ("event::peer", live_b, mpsc::channel(1).1),
    ]);
    drop(closing_rx);

    let threads = 4;
    let per_thread = 32;
    std::thread::scope(|scope| {
        for worker in 0..threads {
            let fanout = fanout.clone();
            scope.spawn(move || {
                for seq in 0..per_thread {
                    let payload = Bytes::from(vec![worker as u8, seq as u8]);
                    dispatch(&fanout, "event::hot", payload.clone());
                    dispatch(&fanout, "event::peer", payload);
                }
            });
        }
    });

    let expected = threads * per_thread;
    let mut received_a = 0;
    while live_a_rx.try_recv().is_ok() {
        received_a += 1;
    }
    let mut received_b = 0;
    while live_b_rx.try_recv().is_ok() {
        received_b += 1;
    }
    assert_eq!(received_a, expected);
    assert_eq!(received_b, expected);
    assert_eq!(fanout.route("event::hot").unwrap().local().len(), 1);
    assert_eq!(fanout.route("event::peer").unwrap().local().len(), 1);
    assert_eq!(fanout.in_flight_bytes(), 0);
}
