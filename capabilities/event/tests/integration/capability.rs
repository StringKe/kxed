use kxed_core::audit::{current_actor, Actor};
use kxed_core::plugin::PluginManager;
use kxed_core::{execution_origin, AppCtx, ExecutionOrigin};
use kxed_event::{
    encode_event_frame, event_json_result, postcard_from, AppCtxEvents, Bytes, EncodedEvent, Event,
    EventCodecReg, EventJsonError, EventOn, EventOnOutcome, EventPlugin, EventService, Events,
    OnFut, Reject,
};
use kxed_fabric::{
    tcp_pair, AskHandlerError, CountingHandler, Envelope, MailboxHandler, KIND_EVENT,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static HANDLED: AtomicU64 = AtomicU64::new(0);
static SERIALIZE_CALLS: AtomicU64 = AtomicU64::new(0);
static JSON_CALLS: AtomicU64 = AtomicU64::new(0);
static ORIGIN_CHECKS: AtomicU64 = AtomicU64::new(0);

struct Capture {
    envelopes: Mutex<Vec<Envelope>>,
}

impl MailboxHandler for Capture {
    fn on_tell(&self, envelope: Envelope) {
        self.envelopes.lock().unwrap().push(envelope);
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Probe {
    value: u64,
}

impl Event for Probe {
    const IDENTITY: &'static str = "capability::Probe";
    const KIND: &'static str = "Probe";
    const VERSION: u32 = 3;
}

fn probe_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    JSON_CALLS.fetch_add(1, Ordering::Relaxed);
    let event = postcard_from::<Probe>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Probe::KIND, &event)
}

fn probe_on(bytes: Bytes, _app: AppCtx) -> OnFut {
    Box::pin(async move {
        let Some(event) = postcard_from::<Probe>(&bytes) else {
            return EventOnOutcome::DecodeRejected;
        };
        if event.value == 7 {
            panic!("isolated Event panic");
        }
        if event.value == 99 {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        if execution_origin() == ExecutionOrigin::EventHandler && kxed_event::in_event_handler() {
            tokio::task::yield_now().await;
            if execution_origin() == ExecutionOrigin::EventHandler
                && current_actor() == Actor::event()
            {
                ORIGIN_CHECKS.fetch_add(1, Ordering::Relaxed);
            }
        }
        HANDLED.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: Probe::IDENTITY,
        source: Probe::IDENTITY,
        kind: Probe::KIND,
        version: Probe::VERSION,
        codec: kxed_event::__event_codec(Probe::IDENTITY),
        json: probe_json,
    }
}

kxed_event::__inventory::submit! {
    EventOn {
        identity: Probe::IDENTITY,
        version: Probe::VERSION,
        delivery: kxed_event::OnDelivery::EachProcess,
        call: probe_on,
    }
}

#[derive(Deserialize)]
struct CountedEvent(u8);

impl Serialize for CountedEvent {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        SERIALIZE_CALLS.fetch_add(1, Ordering::Relaxed);
        serializer.serialize_u8(self.0)
    }
}

impl Event for CountedEvent {
    const IDENTITY: &'static str = "capability::CountedEvent";
    const KIND: &'static str = "CountedEvent";
    const VERSION: u32 = 1;
}

#[test]
fn encoded_event_caches_json_across_clones() {
    JSON_CALLS.store(0, Ordering::Relaxed);
    let encoded = EncodedEvent::encode(&Probe { value: 12 }).unwrap();
    let cloned = encoded.clone();

    let first = encoded.websocket_json().unwrap();
    let second = cloned.websocket_json().unwrap();

    assert_eq!(first, second);
    assert_eq!(JSON_CALLS.load(Ordering::Relaxed), 1);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&first).unwrap(),
        serde_json::json!({"kind": "Probe", "body": {"value": 12}})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_gates_admission_isolates_handlers_and_drains_accepted_work() {
    HANDLED.store(0, Ordering::Relaxed);
    SERIALIZE_CALLS.store(0, Ordering::Relaxed);
    ORIGIN_CHECKS.store(0, Ordering::Relaxed);
    assert_eq!(execution_origin(), ExecutionOrigin::Application);
    assert!(!kxed_event::in_event_handler());
    let capture = Arc::new(Capture {
        envelopes: Mutex::new(Vec::new()),
    });
    let (fabric, remote) = tcp_pair(CountingHandler::new(), capture.clone())
        .await
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let mut events = Events::default();
    events.register::<Probe>();
    manager.register(EventPlugin::new(events)).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let ctx = AppCtx::new(manager.app_state());

    assert_eq!(service.emit(CountedEvent(1)), Err(Reject::Closed));
    assert_eq!(SERIALIZE_CALLS.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.emit(Probe { value: 1 }), Err(Reject::Closed));

    manager.ready().await.unwrap();
    service.emit(CountedEvent(2)).unwrap();
    assert_eq!(SERIALIZE_CALLS.load(Ordering::Relaxed), 1);
    ctx.emit(Probe { value: 1 }).unwrap();
    wait_handled(1).await;

    let undecodable = encode_event_frame(
        Probe::IDENTITY,
        Probe::VERSION,
        &Bytes::from_static(&[0xff]),
    )
    .unwrap();
    service.accept(Probe::IDENTITY, undecodable).unwrap();
    wait_metric(|| service.metrics().decode_reject_total == 1).await;
    ctx.emit(Probe { value: 7 }).unwrap();
    wait_metric(|| service.metrics().panic_total == 1).await;
    ctx.emit(Probe { value: 2 }).unwrap();
    wait_handled(2).await;

    ctx.emit(Probe { value: 99 }).unwrap();
    manager.begin_shutdown();
    // drain 窗口内 emit 必须仍然成立：begin_shutdown 只翻 draining 与
    // not_ready_soft，而 not_ready_soft 只表达 readiness，不关能力准入。
    service.emit(CountedEvent(3)).unwrap();
    manager.shutdown().await.unwrap();

    assert_eq!(HANDLED.load(Ordering::Relaxed), 3);
    assert_eq!(ORIGIN_CHECKS.load(Ordering::Relaxed), 3);
    assert_eq!(execution_origin(), ExecutionOrigin::Application);
    assert_eq!(ctx.emit(Probe { value: 3 }), Err(Reject::Closed));
    assert_eq!(
        service.accept(Probe::IDENTITY, Bytes::new()),
        Err(Reject::Closed)
    );
    let metrics = service.metrics();
    assert_eq!(metrics.decode_reject_total, 1);
    assert_eq!(metrics.panic_total, 1);
    wait_metric(|| !capture.envelopes.lock().unwrap().is_empty()).await;
    assert!(capture.envelopes.lock().unwrap().iter().all(|envelope| {
        envelope.kind == KIND_EVENT
            && matches!(&envelope.dest, kxed_fabric::Dest::Topic(topic) if !topic.0.is_empty())
    }));
    fabric.shutdown().await;
    remote.shutdown().await;
}

async fn wait_handled(target: u64) {
    wait_metric(|| HANDLED.load(Ordering::Relaxed) >= target).await;
}

async fn wait_metric(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Event behavior reached its deadline");
}
