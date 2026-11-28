use super::log_capture::Logs;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppCtx, ConfigLoader};
use kxed_runtime::event::{event, on, Event, EventPlugin, EventService};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};

#[event]
struct TimeoutProbe {
    hang: bool,
}

struct Observed {
    started: Notify,
    cancelled: AtomicU64,
    handled: mpsc::UnboundedSender<u64>,
}

struct Cancelled(Arc<Observed>);

impl Drop for Cancelled {
    fn drop(&mut self) {
        self.0.cancelled.fetch_add(1, Ordering::SeqCst);
    }
}

#[on(TimeoutProbe)]
async fn observe(ctx: &AppCtx, event: TimeoutProbe) {
    let observed = ctx.state::<Observed>().unwrap();
    if event.hang {
        let _cancelled = Cancelled(observed.clone());
        observed.started.notify_one();
        std::future::pending::<()>().await;
    } else {
        observed
            .handled
            .send(observed.cancelled.load(Ordering::SeqCst))
            .unwrap();
    }
}

#[tokio::test]
async fn timeout_cancels_future_continues_queue_and_rate_limits_warnings() {
    let logs = Logs::at(tracing::Level::WARN);
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let config = ConfigLoader::testing()
        .with_override("event.handler_timeout", "10ms")
        .unwrap()
        .load()
        .unwrap();
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    let (handled, mut results) = mpsc::unbounded_channel();
    manager.provide(config).unwrap();
    manager.provide(fabric.clone()).unwrap();
    let observed = manager
        .provide(Observed {
            started: Notify::new(),
            cancelled: AtomicU64::new(0),
            handled,
        })
        .unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    for expected in 1..=2 {
        service.emit(TimeoutProbe { hang: true }).unwrap();
        tokio::time::timeout(EVENT_LIMIT, observed.started.notified())
            .await
            .unwrap();
        service.emit(TimeoutProbe { hang: false }).unwrap();
        assert_eq!(
            tokio::time::timeout(EVENT_LIMIT, results.recv())
                .await
                .unwrap(),
            Some(expected)
        );
    }
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;

    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.handler_timeout_total, 2);
    assert_eq!(metrics.handler_total, 4);
    assert_eq!(metrics.handler_in_flight, 0);
    assert_eq!(metrics.in_flight_bytes, 0);
    assert_eq!(metrics.drop_total, 0);
    assert_eq!(metrics.panic_total, 0);
    assert_eq!(metrics.decode_reject_total, 0);
    assert!(service.render_metrics().contains(&format!(
        "kxed_event_handler_timeout_total{{name=\"{}\"}} 2",
        TimeoutProbe::NAME
    )));
    let entries = logs.entries();
    let warnings = entries
        .iter()
        .filter(|fields| {
            fields.get("message").is_some_and(|message| {
                message == "event subscriber timed out; invocation cancelled"
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1, "{entries:?}");
    assert_eq!(warnings[0].get("event_name").unwrap(), TimeoutProbe::NAME);
    assert_eq!(warnings[0].get("suppressed").unwrap(), "0");
}
