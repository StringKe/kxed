use super::EventService;
use crate::event::fanout::{EventFanout, SubscriberRunner};
use crate::event::metrics::EventMetrics;
use crate::event::{Bytes, EventOn, EventOnOutcome, OnDelivery, OnFuture, Reject};
use crate::fabric::{CountingHandler, FabricHandle};
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use std::sync::Arc;

fn handled<'a>(
    _payload: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a crate::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async { EventOnOutcome::Handled })
}

/// runner 不启动，队列只进不出，用来稳定地制造「本机订阅者全部拒收」。
async fn single_process(
    name: &'static str,
    delivery: OnDelivery,
) -> (EventService, Vec<SubscriberRunner>) {
    let handler: &'static EventOn = Box::leak(Box::new(EventOn {
        event: name,
        handler: "service::tests::handled",
        delivery,
        call: handled,
    }));
    let metrics = Arc::new(EventMetrics::with_names([name].into_iter()));
    let app = AppCtx::new(AppState::default());
    let (fanout, runners) = EventFanout::from_handlers([handler], metrics, app);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let service = EventService::new(fabric, fanout, None);
    service.activate();
    (service, runners)
}

fn emit_until_rejected(service: &EventService, name: &'static str) -> Reject {
    for _ in 0..100_000 {
        if let Err(reject) = service.emit_encoded(name, Bytes::from_static(b"x")) {
            return reject;
        }
    }
    panic!("the subscriber queue never filled up");
}

#[tokio::test]
async fn single_process_reports_busy_when_every_local_subscriber_rejects() {
    for (name, delivery) in [
        ("service::tests::each", OnDelivery::EveryProcess),
        ("service::tests::once", OnDelivery::Once),
    ] {
        let (service, _runners) = single_process(name, delivery).await;
        assert_eq!(emit_until_rejected(&service, name), Reject::Busy);
        assert_eq!(service.metrics_snapshot().drop_total, 1, "{name}");
    }
}

#[tokio::test]
async fn single_process_without_subscribers_accepts_the_emit() {
    let (service, _runners) =
        single_process("service::tests::other", OnDelivery::EveryProcess).await;
    let unheard = service.emit_encoded("service::tests::unheard", Bytes::from_static(b"x"));
    assert_eq!(unheard, Ok(()));
}

/// 命令进程里有缺省或 `every_process` 订阅者的事件被拒绝，不进本机队列；没有订阅者的事件照常接纳。
#[tokio::test]
async fn a_command_process_refuses_events_with_default_or_every_process_subscribers() {
    for (name, delivery) in [
        ("service::tests::command_each", OnDelivery::EveryProcess),
        ("service::tests::command_once", OnDelivery::Once),
    ] {
        let (service, _runners) = single_process(name, delivery).await;
        let service = service.for_command_process(true);
        for _ in 0..3 {
            let refused = service.emit_encoded(name, Bytes::from_static(b"x"));
            assert_eq!(refused, Err(Reject::Closed), "{name}");
        }
        assert_eq!(service.metrics_snapshot().drop_total, 0, "{name}");
        let unheard = service.emit_encoded("service::tests::command_unheard", Bytes::new());
        assert_eq!(unheard, Ok(()), "{name}");
    }
}
