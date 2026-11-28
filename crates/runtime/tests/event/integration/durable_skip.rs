//! 有 durable 订阅者的 Event：普通 emit 跳过它们并按 Event 计数，混合订阅时其余订阅者照常执行；durable 订阅者按 handler 名可查回，执行时不受 `every_process` 订阅的 Task 接纳闸门约束。

use kxed_core::plugin::PluginManager;
use kxed_runtime::event::{
    decode_payload, durable_handler, durable_subscribers, event_json_result, Bytes, Event,
    EventCodecRegistration, EventJsonError, EventOn, EventOnOutcome, EventPlugin, EventService,
    OnDelivery, OnFuture,
};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static RAN: AtomicU64 = AtomicU64::new(0);
static MIXED_PLAIN_RAN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Audited {
    value: u64,
}

impl Event for Audited {
    const NAME: &'static str = "DurableSkipAudited";
}

fn audited_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<Audited>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Audited::NAME, &event)
}

/// durable 订阅只执行一次，不在 `every_process` 订阅的 Task 接纳闸门里，可以派生 Task。
fn audit<'a>(
    _bytes: Bytes,
    _app: &'a kxed_core::AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async {
        if kxed_runtime::event::is_in_event_handler() {
            return EventOnOutcome::Failed {
                message: "durable subscriber ran under the Task gate".to_owned(),
                class: None,
            };
        }
        RAN.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration {
        name: Audited::NAME,
        explicit: true,
        source: "durable_skip::Audited",
        codec: kxed_runtime::event::__event_codec(Audited::NAME),
        json: audited_json,
    }
}

kxed_runtime::event::__inventory::submit! {
    EventOn {
        event: Audited::NAME,
        handler: "durable_skip::audit",
        delivery: OnDelivery::Durable,
        call: audit,
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Mixed {
    value: u64,
}

impl Event for Mixed {
    const NAME: &'static str = "DurableSkipMixed";
}

fn mixed_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<Mixed>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Mixed::NAME, &event)
}

fn mixed_plain<'a>(
    _bytes: Bytes,
    _app: &'a kxed_core::AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async {
        MIXED_PLAIN_RAN.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

fn mixed_durable<'a>(
    _bytes: Bytes,
    _app: &'a kxed_core::AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async { EventOnOutcome::Handled })
}

kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration {
        name: Mixed::NAME,
        explicit: true,
        source: "durable_skip::Mixed",
        codec: kxed_runtime::event::__event_codec(Mixed::NAME),
        json: mixed_json,
    }
}

kxed_runtime::event::__inventory::submit! {
    EventOn {
        event: Mixed::NAME,
        handler: "durable_skip::mixed_plain",
        delivery: OnDelivery::Once,
        call: mixed_plain,
    }
}

kxed_runtime::event::__inventory::submit! {
    EventOn {
        event: Mixed::NAME,
        handler: "durable_skip::mixed_durable",
        delivery: OnDelivery::Durable,
        call: mixed_durable,
    }
}

async fn plain_runs(expected: u64) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while MIXED_PLAIN_RAN.load(Ordering::Relaxed) < expected {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the default subscriber of the mixed event runs");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_emit_of_a_mixed_event_runs_the_rest_and_counts_the_skip() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let series = format!("kxed_event_durable_skip_total{{name=\"{}\"}}", Mixed::NAME);

    service.emit(Mixed { value: 1 }).unwrap();
    plain_runs(1).await;
    assert!(service.render_metrics().contains(&format!("{series} 1")));

    let payload = kxed_runtime::event::payload_bytes(&Mixed { value: 2 }).unwrap();
    service.emit_beside_durable(Mixed::NAME, payload).unwrap();
    plain_runs(2).await;
    assert!(
        service.render_metrics().contains(&format!("{series} 1")),
        "the publish that also admits durable records is not a skip"
    );

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_emit_skips_durable_subscribers_and_counts_it() {
    let subscribers = durable_subscribers(Audited::NAME);
    assert_eq!(subscribers.len(), 1);
    assert_eq!(subscribers[0].handler, "durable_skip::audit");
    let found = durable_handler("durable_skip::audit").expect("durable handler by name");
    assert_eq!(found.event, Audited::NAME);
    assert!(durable_handler("durable_skip::renamed").is_none());

    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let series = format!(
        "kxed_event_durable_skip_total{{name=\"{}\"}}",
        Audited::NAME
    );
    assert!(service.render_metrics().contains(&format!("{series} 0")));

    service.emit(Audited { value: 1 }).unwrap();
    service.emit(Audited { value: 2 }).unwrap();
    assert_eq!(service.metrics_snapshot().durable_skip_total, 2);
    assert!(service.render_metrics().contains(&format!("{series} 2")));
    assert_eq!(service.metrics_snapshot().drop_total, 0);

    let outcome = kxed_runtime::event::invoke_durable(
        found,
        Bytes::new(),
        kxed_core::AppCtx::new(manager.app_state()),
        None,
    )
    .await;
    assert_eq!(outcome, EventOnOutcome::Handled);
    assert_eq!(RAN.load(Ordering::Relaxed), 1);

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}
