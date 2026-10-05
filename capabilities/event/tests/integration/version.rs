use kxed_core::plugin::PluginManager;
use kxed_event::{
    decode_event_frame, encode_event_frame, event_json_result, event_payload_limit, postcard_bytes,
    postcard_from, Bytes, Event, EventCodecReg, EventJsonError, EventOn, EventOnOutcome,
    EventPlugin, EventService, EventWireError, Events, OnFut, Reject,
};
use kxed_fabric::{CountingHandler, FabricHandle, MAX_PAYLOAD};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

static HANDLED: AtomicU64 = AtomicU64::new(0);
static LAST_VALUE: AtomicU64 = AtomicU64::new(0);
static SAW_APP_STATE: AtomicBool = AtomicBool::new(false);

const UNSUBSCRIBED: &str = "version::Unsubscribed";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Probe {
    value: u64,
}

impl Event for Probe {
    const IDENTITY: &'static str = "version::Probe";
    const KIND: &'static str = "VersionProbe";
    const VERSION: u32 = 2;
}

fn probe_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = postcard_from::<Probe>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Probe::KIND, &event)
}

fn probe_on(bytes: Bytes, app: kxed_core::AppCtx) -> OnFut {
    Box::pin(async move {
        let Some(event) = postcard_from::<Probe>(&bytes) else {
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

#[test]
fn frame_round_trips_identity_version_and_payload() {
    let payload = Bytes::from_static(b"round-trip");
    let frame = encode_event_frame(Probe::IDENTITY, 7, &payload).unwrap();
    let decoded = decode_event_frame(&frame).unwrap();

    assert_eq!(decoded.identity, Probe::IDENTITY);
    assert_eq!(decoded.version, 7);
    assert_eq!(decoded.payload, payload);
}

#[test]
fn bare_payload_without_envelope_fails_to_decode() {
    let bare = postcard_bytes(&Probe { value: 5 }).unwrap();

    assert_eq!(decode_event_frame(&bare), Err(EventWireError::Codec));
    assert_eq!(
        decode_event_frame(&Bytes::from(vec![0_u8; MAX_PAYLOAD + 1])),
        Err(EventWireError::TooLarge)
    );
}

#[test]
fn full_payload_still_fits_the_frame() {
    let limit = event_payload_limit(Probe::IDENTITY.len());
    let full = Bytes::from(vec![0_u8; limit]);

    let frame = encode_event_frame(Probe::IDENTITY, Probe::VERSION, &full).unwrap();

    assert!(frame.len() <= MAX_PAYLOAD);
    assert_eq!(decode_event_frame(&frame).unwrap().payload.len(), limit);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_frames_fail_closed_on_version_while_local_emit_stays_bare() {
    HANDLED.store(0, Ordering::Relaxed);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let mut events = Events::default();
    events.register::<Probe>();
    manager.register(EventPlugin::new(events)).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let body = postcard_bytes(&Probe { value: 5 }).unwrap();

    let stale = encode_event_frame(Probe::IDENTITY, Probe::VERSION - 1, &body).unwrap();
    service.accept(Probe::IDENTITY, stale).unwrap();
    assert_eq!(HANDLED.load(Ordering::Relaxed), 0);
    assert_eq!(service.metrics().version_mismatch_total, 1);
    assert!(service.render_metrics().contains(&format!(
        "kxed_event_version_mismatch_total{{identity=\"{}\"}} 1",
        Probe::IDENTITY
    )));

    let current = encode_event_frame(Probe::IDENTITY, Probe::VERSION, &body).unwrap();
    service.accept(Probe::IDENTITY, current).unwrap();
    wait_handled(1).await;
    // handler 拿到的 AppCtx 来自 plugin 的 AppState：这里能读到 build 前 provide 的 FabricHandle。
    assert!(SAW_APP_STATE.load(Ordering::Relaxed));

    let elsewhere = encode_event_frame(UNSUBSCRIBED, 1, &body).unwrap();
    service.accept(UNSUBSCRIBED, elsewhere.clone()).unwrap();
    assert_eq!(service.metrics().version_mismatch_total, 1);
    assert_eq!(service.metrics().wire_reject_total, 0);

    service.accept(Probe::IDENTITY, body.clone()).unwrap();
    assert_eq!(service.metrics().wire_reject_total, 1);
    service.accept(Probe::IDENTITY, elsewhere).unwrap();
    assert_eq!(service.metrics().wire_reject_total, 2);
    assert_eq!(HANDLED.load(Ordering::Relaxed), 1);

    service.emit(Probe { value: 9 }).unwrap();
    wait_handled(2).await;
    assert_eq!(LAST_VALUE.load(Ordering::Relaxed), 9);
    assert_eq!(service.metrics().decode_reject_total, 0);
    assert_eq!(service.metrics().version_mismatch_total, 1);
    assert_eq!(service.metrics().wire_reject_total, 2);

    // 对端在末尾多出一个字节（例如新版本追加了字段）：按解码失败拒绝，不丢尾执行。
    let mut longer = postcard_bytes(&Probe { value: 11 }).unwrap().to_vec();
    longer.push(0);
    let longer = encode_event_frame(Probe::IDENTITY, Probe::VERSION, &Bytes::from(longer)).unwrap();
    service.accept(Probe::IDENTITY, longer).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while service.metrics().decode_reject_total < 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("trailing bytes were rejected before the deadline");
    assert_eq!(HANDLED.load(Ordering::Relaxed), 2);
    assert_eq!(LAST_VALUE.load(Ordering::Relaxed), 9);
    assert_eq!(service.metrics().version_mismatch_total, 1);

    let limit = event_payload_limit(Probe::IDENTITY.len());
    assert_eq!(
        service.emit_encoded(
            Probe::IDENTITY,
            Probe::VERSION,
            Bytes::from(vec![0_u8; limit + 1])
        ),
        Err(Reject::TooLarge)
    );
    service
        .emit_encoded(
            Probe::IDENTITY,
            Probe::VERSION,
            Bytes::from(vec![0_u8; limit]),
        )
        .unwrap();

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}

async fn wait_handled(target: u64) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while HANDLED.load(Ordering::Relaxed) < target {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("event handler reached its deadline");
}
