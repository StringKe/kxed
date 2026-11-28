use super::{app, dispatch, EventFanout};
use crate::event::metrics::EventMetrics;
use crate::event::registry::OnFuture;
use crate::event::{Bytes, EventOn, EventOnOutcome, OnDelivery};
use kxed_core::testing::UNTESTED_DEADLINE;
use kxed_core::AppCtx;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::watch;

static QUEUED_CALLS: AtomicUsize = AtomicUsize::new(0);
static HANG_STARTED: AtomicBool = AtomicBool::new(false);
static SLOW_STARTED: AtomicBool = AtomicBool::new(false);

fn slow<'a>(
    _payload: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a crate::event::DeliveryTask>,
) -> OnFuture<'a> {
    SLOW_STARTED.store(true, SeqCst);
    Box::pin(async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        EventOnOutcome::Handled
    })
}

static SLOW: EventOn = EventOn {
    event: "event::timed::slow",
    handler: "crate::event::tests::handler",
    delivery: OnDelivery::EveryProcess,
    call: slow,
};

#[tokio::test]
async fn handler_duration_and_in_flight_are_reported_per_name() {
    let metrics = Arc::new(EventMetrics::with_names([SLOW.event].into_iter()));
    let (fanout, mut runners) = EventFanout::from_handlers([&SLOW], metrics.clone(), app());
    dispatch(&fanout, SLOW.event, Bytes::from_static(b"x"));
    drop(fanout);
    let (_abandon, deadline) = watch::channel(None);
    let runner = tokio::spawn(runners.pop().unwrap().run(deadline, UNTESTED_DEADLINE));
    while !SLOW_STARTED.load(SeqCst) {
        tokio::task::yield_now().await;
    }
    assert_eq!(metrics.snapshot(0).handler_in_flight, 1);
    let rendered = metrics.render(0);
    assert!(rendered.contains(r#"kxed_event_handler_in_flight{name="event::timed::slow"} 1"#));

    assert!(runner.await.unwrap().is_ok());
    let snapshot = metrics.snapshot(0);
    assert_eq!(snapshot.handler_in_flight, 0);
    assert_eq!(snapshot.handler_total, 1);
    assert!(snapshot.handler_nanos_total >= 200_000_000, "{snapshot:?}");
    let rendered = metrics.render(0);
    assert!(rendered.contains(r#"kxed_event_handler_total{name="event::timed::slow"} 1"#));
    assert!(rendered.contains(r#"kxed_event_handler_in_flight{name="event::timed::slow"} 0"#));
}

fn count_queued<'a>(
    _payload: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a crate::event::DeliveryTask>,
) -> OnFuture<'a> {
    QUEUED_CALLS.fetch_add(1, SeqCst);
    Box::pin(async { EventOnOutcome::Handled })
}

fn hang<'a>(
    _payload: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a crate::event::DeliveryTask>,
) -> OnFuture<'a> {
    HANG_STARTED.store(true, SeqCst);
    Box::pin(std::future::pending())
}

static QUEUED: EventOn = EventOn {
    event: "event::abandon::queued",
    handler: "crate::event::tests::handler",
    delivery: OnDelivery::EveryProcess,
    call: count_queued,
};

static HANG: EventOn = EventOn {
    event: "event::abandon::hang",
    handler: "crate::event::tests::handler",
    delivery: OnDelivery::EveryProcess,
    call: hang,
};

#[tokio::test]
async fn elapsed_abandon_starts_no_queued_handler_and_counts_the_queue() {
    let metrics = Arc::new(EventMetrics::default());
    let (fanout, mut runners) = EventFanout::from_handlers([&QUEUED], metrics.clone(), app());
    for _ in 0..3 {
        dispatch(&fanout, QUEUED.event, Bytes::from_static(b"x"));
    }
    drop(fanout);
    let (_abandon, deadline) = watch::channel(Some(Instant::now()));

    let result = runners
        .pop()
        .unwrap()
        .run(deadline, UNTESTED_DEADLINE)
        .await;

    assert!(result.is_err());
    assert_eq!(QUEUED_CALLS.load(SeqCst), 0);
    assert_eq!(metrics.snapshot(0).drop_total, 3);
}

#[tokio::test]
async fn in_flight_abandon_counts_the_queued_events_it_drops() {
    let metrics = Arc::new(EventMetrics::default());
    let (fanout, mut runners) = EventFanout::from_handlers([&HANG], metrics.clone(), app());
    for _ in 0..3 {
        dispatch(&fanout, HANG.event, Bytes::from_static(b"x"));
    }
    let (abandon, deadline) = watch::channel(None);
    let runner = tokio::spawn(runners.pop().unwrap().run(deadline, UNTESTED_DEADLINE));
    while !HANG_STARTED.load(SeqCst) {
        tokio::task::yield_now().await;
    }

    abandon.send_replace(Some(Instant::now()));

    assert!(runner.await.unwrap().is_err());
    assert_eq!(metrics.snapshot(0).drop_total, 2);
    assert_eq!(fanout.in_flight_bytes(), 0);
}
