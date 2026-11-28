use super::{app, dispatch, EventFanout};
use crate::event::metrics::EventMetrics;
use crate::event::{Bytes, EventOn, EventOnOutcome, OnDelivery, OnFuture};
use kxed_core::AppCtx;
use std::future::{poll_fn, Future};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::sync::watch;

const HANDLER_LIMIT: Duration = Duration::from_millis(10);

fn pending<'a>(
    _payload: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a crate::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(std::future::pending::<EventOnOutcome>())
}

static PENDING: EventOn = EventOn {
    event: "event::timeout::drain_priority",
    handler: "crate::event::tests::pending",
    delivery: OnDelivery::EveryProcess,
    call: pending,
};

#[tokio::test]
async fn drain_wins_when_runtime_timeout_is_also_ready() {
    let metrics = Arc::new(EventMetrics::with_names([PENDING.event].into_iter()));
    let (fanout, mut runners) = EventFanout::from_handlers([&PENDING], metrics.clone(), app());
    for _ in 0..2 {
        dispatch(&fanout, PENDING.event, Bytes::from_static(b"x"));
    }
    let (abandon, deadline) = watch::channel(None);
    let mut runner = Box::pin(runners.pop().unwrap().run(deadline, HANDLER_LIMIT));
    poll_fn(|cx| {
        assert!(runner.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(metrics.snapshot(0).handler_in_flight, 1);
    abandon.send_replace(Some(Instant::now()));
    tokio::time::sleep(HANDLER_LIMIT).await;

    assert!(runner.await.is_err());
    let snapshot = metrics.snapshot(fanout.in_flight_bytes());
    assert_eq!(snapshot.handler_timeout_total, 0);
    assert_eq!(snapshot.handler_in_flight, 0);
    assert_eq!(snapshot.handler_total, 1);
    assert_eq!(snapshot.drop_total, 1);
    assert_eq!(snapshot.in_flight_bytes, 0);
}
