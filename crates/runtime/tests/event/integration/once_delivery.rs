use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, ExecutionOrigin, execution_origin, within_execution_origin};
use kxed_runtime::event::{
    AppCtxEventFanout, Bytes, Event, EventCodecRegistration, EventJsonError, EventOn,
    EventOnOutcome, EventPlugin, EventService, OnDelivery, OnFuture, decode_payload,
    event_json_result,
};
use kxed_runtime::fabric::{
    AskHandlerError, Dest, Envelope, FabricHandle, KIND_EVENT, MailboxHandler, tcp_pair,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

static EACH: AtomicU64 = AtomicU64::new(0);
static ONCE: AtomicU64 = AtomicU64::new(0);
static ONLY_ONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Mixed(u8);

impl Event for Mixed {
    const NAME: &'static str = "OnceDeliveryMixed";
}

#[derive(Serialize, Deserialize)]
struct OnlyOnce(u8);

impl Event for OnlyOnce {
    const NAME: &'static str = "OnceDeliveryOnlyOnce";
}

#[derive(Serialize, Deserialize)]
struct Chained(u8);

impl Event for Chained {
    const NAME: &'static str = "OnceDeliveryChained";
}

static CHAINED: Mutex<Vec<(u8, ExecutionOrigin)>> = Mutex::new(Vec::new());

fn chained_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<Chained>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Chained::NAME, &event)
}

fn on_chained<'a>(
    bytes: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async move {
        let event = decode_payload::<Chained>(&bytes).expect("chained payload");
        CHAINED.lock().unwrap().push((event.0, execution_origin()));
        EventOnOutcome::Handled
    })
}

fn mixed_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<Mixed>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Mixed::NAME, &event)
}

fn only_once_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<OnlyOnce>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(OnlyOnce::NAME, &event)
}

/// 只有 `every_process` 订阅在 Task 接纳闸门里执行；once 只跑一次，可以派生 Task。
fn counter(counter: &'static AtomicU64, gated: bool) -> OnFuture<'static> {
    Box::pin(async move {
        let origin = execution_origin();
        assert_eq!(origin == ExecutionOrigin::EventHandler, gated, "{origin:?}");
        counter.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

fn on_each<'a>(
    _bytes: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    counter(&EACH, true)
}

fn on_once<'a>(
    _bytes: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    counter(&ONCE, false)
}

fn on_only_once<'a>(
    _bytes: Bytes,
    _app: &'a AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    counter(&ONLY_ONCE, false)
}

kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration { name: Mixed::NAME, explicit: true, source: "once_delivery::Mixed", codec: kxed_runtime::event::__event_codec(Mixed::NAME), json: mixed_json }
}
kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration { name: OnlyOnce::NAME, explicit: true, source: "once_delivery::OnlyOnce", codec: kxed_runtime::event::__event_codec(OnlyOnce::NAME), json: only_once_json }
}
kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration { name: Chained::NAME, explicit: true, source: "once_delivery::Chained", codec: kxed_runtime::event::__event_codec(Chained::NAME), json: chained_json }
}
kxed_runtime::event::__inventory::submit! {
    EventOn { event: Chained::NAME, handler: "once_delivery::on_chained", delivery: OnDelivery::Once, call: on_chained }
}
kxed_runtime::event::__inventory::submit! {
    EventOn { event: Mixed::NAME, handler: "once_delivery::on_each", delivery: OnDelivery::EveryProcess, call: on_each }
}
kxed_runtime::event::__inventory::submit! {
    EventOn { event: Mixed::NAME, handler: "once_delivery::on_once", delivery: OnDelivery::Once, call: on_once }
}
kxed_runtime::event::__inventory::submit! {
    EventOn { event: OnlyOnce::NAME, handler: "once_delivery::on_only_once", delivery: OnDelivery::Once, call: on_only_once }
}

/// 模拟 facade mailbox：Event topic 帧交给本进程的 EventService，并按 name 记下收到的帧。
#[derive(Default)]
struct Relay {
    service: OnceLock<Arc<EventService>>,
    frames: Mutex<Vec<String>>,
}

impl MailboxHandler for Relay {
    fn on_tell(&self, envelope: Envelope) {
        let (KIND_EVENT, Dest::Topic(topic)) = (envelope.kind, &envelope.dest) else {
            return;
        };
        let name = String::from_utf8(topic.0.to_vec()).expect("utf-8 name");
        self.frames.lock().unwrap().push(name.clone());
        if let Some(service) = self.service.get() {
            service.accept(&name, envelope.payload).expect("accepted");
        }
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

async fn start(fabric: &FabricHandle, relay: &Relay) -> PluginManager {
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    assert!(relay.service.set(service).is_ok());
    manager
}

async fn wait_for(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("event delivery reached its deadline");
}

/// 两个进程各注册同一组 handler：每次 emit，缺省的 once handler 全集群只执行一次，`every_process` handler 每个进程各一次；只有 once handler 的事件不产生跨进程帧。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn once_handlers_run_on_the_emitting_process_only() {
    let (relay_a, relay_b) = (Arc::new(Relay::default()), Arc::new(Relay::default()));
    let (fabric_a, fabric_b) = tcp_pair(relay_a.clone(), relay_b.clone()).await.unwrap();
    let mut manager_a = start(&fabric_a, &relay_a).await;
    let mut manager_b = start(&fabric_b, &relay_b).await;
    let ctx_a = AppCtx::new(manager_a.app_state());
    let ctx_b = AppCtx::new(manager_b.app_state());

    for value in 0..3 {
        ctx_a.emit_fanout(Mixed(value)).unwrap();
        ctx_b.emit_fanout(Mixed(value)).unwrap();
    }
    wait_for(|| EACH.load(Ordering::Relaxed) == 12 && ONCE.load(Ordering::Relaxed) == 6).await;

    ctx_a.emit_fanout(OnlyOnce(1)).unwrap();
    ctx_b.emit_fanout(OnlyOnce(2)).unwrap();
    wait_for(|| ONLY_ONCE.load(Ordering::Relaxed) == 2).await;
    ctx_a.emit_fanout(Mixed(9)).unwrap();
    wait_for(|| EACH.load(Ordering::Relaxed) == 14).await;

    assert_eq!(ONCE.load(Ordering::Relaxed), 7);
    assert_eq!(ONLY_ONCE.load(Ordering::Relaxed), 2);

    // `every_process` 订阅里的 emit 已按进程数放大，它触发的 once 订阅沿用发布方来源，仍在 Task 接纳闸门内。
    ctx_a.emit_fanout(Chained(1)).unwrap();
    within_execution_origin(ExecutionOrigin::EventHandler, async {
        ctx_a.emit_fanout(Chained(2)).unwrap();
    })
    .await;
    wait_for(|| CHAINED.lock().unwrap().len() == 2).await;
    let mut chained = CHAINED.lock().unwrap().clone();
    chained.sort_by_key(|(n, _)| *n);
    assert_eq!(
        chained,
        [
            (1, ExecutionOrigin::Application),
            (2, ExecutionOrigin::EventHandler)
        ]
    );
    for relay in [&relay_a, &relay_b] {
        let frames = relay.frames.lock().unwrap();
        assert!(frames.iter().all(|name| name == Mixed::NAME), "{frames:?}");
    }
    manager_a.shutdown().await.unwrap();
    manager_b.shutdown().await.unwrap();
    fabric_a.shutdown().await;
    fabric_b.shutdown().await;
}
