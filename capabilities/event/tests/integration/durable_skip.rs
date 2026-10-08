//! 只有 durable 订阅者的 Event：普通 emit 不进任何进程内队列，按 identity 计数被跳过的次数，
//! durable 订阅者按 handler 名可查回，执行时不受每进程订阅的 Task 接纳闸门约束。

use kxed_core::plugin::PluginManager;
use kxed_event::{
    durable_handler, durable_subscribers, event_json_result, postcard_from, Bytes, Event,
    EventCodecReg, EventJsonError, EventOn, EventOnOutcome, EventPlugin, EventService, OnDelivery,
    OnFut,
};
use kxed_fabric::{CountingHandler, FabricHandle};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static RAN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Audited {
    value: u64,
}

impl Event for Audited {
    const IDENTITY: &'static str = "durable_skip::Audited";
    const KIND: &'static str = "DurableSkipAudited";
    const VERSION: u32 = 1;
}

fn audited_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = postcard_from::<Audited>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Audited::KIND, &event)
}

/// durable 订阅只执行一次，不在每进程订阅的 Task 接纳闸门里，可以派生 Task。
fn audit(_bytes: Bytes, _app: &kxed_core::AppCtx) -> OnFut<'_> {
    Box::pin(async {
        if kxed_event::in_event_handler() {
            return EventOnOutcome::Failed {
                message: "durable subscriber ran under the Task gate".to_owned(),
                class: None,
            };
        }
        RAN.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: Audited::IDENTITY,
        explicit: false,
        source: Audited::IDENTITY,
        kind: Audited::KIND,
        version: Audited::VERSION,
        codec: kxed_event::__event_codec(Audited::IDENTITY),
        json: audited_json,
    }
}

kxed_event::__inventory::submit! {
    EventOn {
        identity: Audited::IDENTITY,
        version: Audited::VERSION,
        handler: "durable_skip::audit",
        delivery: OnDelivery::Durable,
        call: audit,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_emit_skips_durable_subscribers_and_counts_it() {
    let subscribers = durable_subscribers(Audited::IDENTITY);
    assert_eq!(subscribers.len(), 1);
    assert_eq!(subscribers[0].handler, "durable_skip::audit");
    let found = durable_handler("durable_skip::audit").expect("durable handler by name");
    assert_eq!(found.identity, Audited::IDENTITY);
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
        "kxed_event_durable_skipped_total{{identity=\"{}\"}}",
        Audited::IDENTITY
    );
    assert!(service.render_metrics().contains(&format!("{series} 0")));

    service.emit(Audited { value: 1 }).unwrap();
    service.emit(Audited { value: 2 }).unwrap();
    assert_eq!(service.metrics().durable_skipped_total, 2);
    assert!(service.render_metrics().contains(&format!("{series} 2")));
    assert_eq!(service.metrics().drop_total, 0);

    let outcome = kxed_event::invoke_durable(
        found,
        Bytes::new(),
        kxed_core::AppCtx::new(manager.app_state()),
    )
    .await;
    assert_eq!(outcome, EventOnOutcome::Handled);
    assert_eq!(RAN.load(Ordering::Relaxed), 1);

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}
