use kxed_core::plugin::PluginManager;
use kxed_runtime::event::{
    decode_event_frame, decode_payload, encode_event_frame, event_json_result, event_payload_limit,
    payload_bytes, Bytes, Event, EventCodecRegistration, EventJsonError, EventOn, EventOnOutcome,
    EventPlugin, EventService, EventWireError, OnFuture, Reject,
};
use kxed_runtime::fabric::{CountingHandler, FabricHandle, MAX_PAYLOAD};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static HANDLED: AtomicU64 = AtomicU64::new(0);
static LAST_VALUE: AtomicU64 = AtomicU64::new(0);
static SAW_APP_STATE: AtomicBool = AtomicBool::new(false);

const UNSUBSCRIBED: &str = "compat.Unsubscribed";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Probe {
    value: u64,
}

impl Event for Probe {
    const NAME: &'static str = "compat.Probe";
}

/// 附带未在接收端结构声明中的额外字段，用于验证 serde 忽略未知字段的前向兼容行为。
#[derive(Serialize)]
struct ProbeWithNote {
    value: u64,
    note: String,
}

fn probe_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<Probe>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Probe::NAME, &event)
}

fn probe_on<'a>(
    bytes: Bytes,
    app: &'a kxed_core::AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async move {
        let Some(event) = decode_payload::<Probe>(&bytes) else {
            return EventOnOutcome::DecodeRejected;
        };
        if app.state::<FabricHandle>().is_some() {
            SAW_APP_STATE.store(true, Ordering::Relaxed);
        }
        LAST_VALUE.store(event.value, Ordering::Relaxed);
        HANDLED.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration {
        name: Probe::NAME,
        explicit: true,
        source: "payload_compat::Probe",
        codec: kxed_runtime::event::__event_codec(Probe::NAME),
        json: probe_json,
    }
}

kxed_runtime::event::__inventory::submit! {
    EventOn {
        event: Probe::NAME,
        handler: "payload_compat::probe_on",
        delivery: kxed_runtime::event::OnDelivery::EveryProcess,
        call: probe_on,
    }
}

#[test]
fn frame_round_trips_name_and_payload() {
    let payload = Bytes::from_static(b"round-trip");
    let frame = encode_event_frame(Probe::NAME, &payload).unwrap();
    let decoded = decode_event_frame(&frame).unwrap();

    assert_eq!(decoded.name, Probe::NAME);
    assert_eq!(decoded.payload, payload);
}

#[test]
fn bare_payload_without_envelope_fails_to_decode() {
    let bare = payload_bytes(&Probe { value: 5 }).unwrap();

    assert_eq!(decode_event_frame(&bare), Err(EventWireError::Codec));
    assert_eq!(
        decode_event_frame(&Bytes::from(vec![0_u8; MAX_PAYLOAD + 1])),
        Err(EventWireError::TooLarge)
    );
}

#[test]
fn full_payload_still_fits_the_frame() {
    let limit = event_payload_limit(Probe::NAME.len());
    let full = Bytes::from(vec![0_u8; limit]);

    let frame = encode_event_frame(Probe::NAME, &full).unwrap();

    assert!(frame.len() <= MAX_PAYLOAD);
    assert_eq!(decode_event_frame(&frame).unwrap().payload.len(), limit);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_payloads_follow_serde_compatibility_and_bad_frames_are_counted() {
    HANDLED.store(0, Ordering::Relaxed);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let body = payload_bytes(&Probe { value: 5 }).unwrap();

    let current = encode_event_frame(Probe::NAME, &body).unwrap();
    service.accept(Probe::NAME, current).unwrap();
    wait_until(|| HANDLED.load(Ordering::Relaxed) >= 1).await;
    // handler 拿到的 AppCtx 来自 plugin 的 AppState：这里能读到 build 前 provide 的 FabricHandle。
    assert!(SAW_APP_STATE.load(Ordering::Relaxed));

    let newer = payload_bytes(&ProbeWithNote {
        value: 6,
        note: "added".into(),
    })
    .unwrap();
    service
        .accept(
            Probe::NAME,
            encode_event_frame(Probe::NAME, &newer).unwrap(),
        )
        .unwrap();
    wait_until(|| HANDLED.load(Ordering::Relaxed) >= 2).await;
    assert_eq!(LAST_VALUE.load(Ordering::Relaxed), 6);

    let elsewhere = encode_event_frame(UNSUBSCRIBED, &body).unwrap();
    service.accept(UNSUBSCRIBED, elsewhere.clone()).unwrap();
    assert_eq!(service.metrics_snapshot().wire_reject_total, 0);

    service.accept(Probe::NAME, body.clone()).unwrap();
    assert_eq!(service.metrics_snapshot().wire_reject_total, 1);
    service.accept(Probe::NAME, elsewhere).unwrap();
    assert_eq!(service.metrics_snapshot().wire_reject_total, 2);
    assert_eq!(HANDLED.load(Ordering::Relaxed), 2);

    service.emit(Probe { value: 9 }).unwrap();
    wait_until(|| HANDLED.load(Ordering::Relaxed) >= 3).await;
    assert_eq!(LAST_VALUE.load(Ordering::Relaxed), 9);
    assert_eq!(service.metrics_snapshot().decode_reject_total, 0);

    // 改了字段类型：解码明确失败，不错位执行。
    let retyped = payload_bytes(&serde_json::json!({ "value": "eleven" })).unwrap();
    service
        .accept(
            Probe::NAME,
            encode_event_frame(Probe::NAME, &retyped).unwrap(),
        )
        .unwrap();
    wait_until(|| service.metrics_snapshot().decode_reject_total >= 1).await;
    // 尾随字节同样按解码失败拒绝。
    let mut longer = payload_bytes(&Probe { value: 11 }).unwrap().to_vec();
    longer.push(0);
    let longer = encode_event_frame(Probe::NAME, &Bytes::from(longer)).unwrap();
    service.accept(Probe::NAME, longer).unwrap();
    wait_until(|| service.metrics_snapshot().decode_reject_total >= 2).await;
    assert_eq!(HANDLED.load(Ordering::Relaxed), 3);
    assert_eq!(LAST_VALUE.load(Ordering::Relaxed), 9);

    let limit = event_payload_limit(Probe::NAME.len());
    assert_eq!(
        service.emit_encoded(Probe::NAME, Bytes::from(vec![0_u8; limit + 1])),
        Err(Reject::TooLarge)
    );
    service
        .emit_encoded(Probe::NAME, Bytes::from(vec![0_u8; limit]))
        .unwrap();

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("event behavior reached its deadline");
}
