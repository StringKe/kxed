use kxed_core::plugin::PluginManager;
use kxed_event::{
    encode_event_frame, event_json_result, on, AppCtxEvents, Bytes, Event, EventCodecReg,
    EventJsonError, EventPlugin, Reject, EVENT_FRAME_OVERHEAD,
};
use kxed_fabric::{CountingHandler, FabricHandle, MAX_PAYLOAD};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};

const TOO_LONG: &str = match std::str::from_utf8(&[b'x'; u16::MAX as usize]) {
    Ok(identity) => identity,
    Err(_) => panic!("the identity contains only ASCII"),
};
const EXACT: &str = match std::str::from_utf8(&[b'y'; MAX_PAYLOAD - EVENT_FRAME_OVERHEAD]) {
    Ok(identity) => identity,
    Err(_) => panic!("the identity contains only ASCII"),
};
static INVALID_HITS: AtomicUsize = AtomicUsize::new(0);
static EXACT_HITS: AtomicUsize = AtomicUsize::new(0);

#[derive(Serialize, Deserialize)]
struct UnencodableEnvelope;

impl Event for UnencodableEnvelope {
    const IDENTITY: &'static str = TOO_LONG;
    const KIND: &'static str = "UnencodableEnvelope";
    const VERSION: u32 = u32::MAX;
}

#[derive(Serialize, Deserialize)]
struct ExactEnvelope;

impl Event for ExactEnvelope {
    const IDENTITY: &'static str = EXACT;
    const KIND: &'static str = "ExactEnvelope";
    const VERSION: u32 = u32::MAX;
}

fn invalid_json(_: &[u8]) -> Result<Bytes, EventJsonError> {
    event_json_result(UnencodableEnvelope::KIND, &UnencodableEnvelope)
}

fn exact_json(_: &[u8]) -> Result<Bytes, EventJsonError> {
    event_json_result(ExactEnvelope::KIND, &ExactEnvelope)
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: UnencodableEnvelope::IDENTITY,
        explicit: false,
        source: UnencodableEnvelope::IDENTITY,
        kind: UnencodableEnvelope::KIND,
        version: UnencodableEnvelope::VERSION,
        codec: kxed_event::__event_codec(UnencodableEnvelope::IDENTITY),
        json: invalid_json,
    }
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: ExactEnvelope::IDENTITY,
        explicit: false,
        source: ExactEnvelope::IDENTITY,
        kind: ExactEnvelope::KIND,
        version: ExactEnvelope::VERSION,
        codec: kxed_event::__event_codec(ExactEnvelope::IDENTITY),
        json: exact_json,
    }
}

#[on(UnencodableEnvelope)]
async fn invalid_handler(_: UnencodableEnvelope) {
    INVALID_HITS.fetch_add(1, Ordering::AcqRel);
}

#[on(ExactEnvelope)]
async fn exact_handler(_: ExactEnvelope) {
    EXACT_HITS.fetch_add(1, Ordering::AcqRel);
}

#[tokio::test]
async fn an_event_rejected_by_wire_size_never_reaches_its_local_handler() {
    assert!(postcard::to_allocvec(&UnencodableEnvelope)
        .unwrap()
        .is_empty());
    let exact_frame = encode_event_frame(EXACT, u32::MAX, &Bytes::new()).unwrap();
    assert_eq!(exact_frame.len(), MAX_PAYLOAD);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let ctx = kxed_core::AppCtx::new(manager.app_state());
    let rejected = ctx.emit(UnencodableEnvelope);
    let accepted = ctx.emit(ExactEnvelope);
    // 完整 drain 消费所有已接纳消息，不能用短 sleep 推断没有投递。
    let cleanup = manager.shutdown().await;
    fabric.shutdown().await;
    cleanup.unwrap();
    assert_eq!(rejected, Err(Reject::TooLarge));
    assert_eq!(accepted, Ok(()));
    assert_eq!(EXACT_HITS.load(Ordering::Acquire), 1);
    assert_eq!(
        INVALID_HITS.load(Ordering::Acquire),
        0,
        "emit returned TooLarge after admitting the Event to a local subscriber"
    );
}
