use kxed_core::plugin::PluginManager;
use kxed_runtime::event::{
    encode_event_frame, event_payload_limit, Bytes, EventCodecRegistration, EventJsonError,
    EventOn, EventOnOutcome, EventPlugin, EventService, OnDelivery, OnFuture, Reject,
};
use kxed_runtime::fabric::{CountingHandler, FabricHandle, MAX_PAYLOAD};
use std::sync::atomic::{AtomicUsize, Ordering};

const NAME: &str = "frame_preflight.Sized";
static OVERSIZED_HITS: AtomicUsize = AtomicUsize::new(0);
static EXACT_HITS: AtomicUsize = AtomicUsize::new(0);

fn no_json(_: &[u8]) -> Result<Bytes, EventJsonError> {
    Err(EventJsonError::Decode)
}

/// 按 payload 长度区分两次 emit：被 TooLarge 拒绝的那次绝不能先投递给本机订阅者。
fn count<'a>(
    bytes: Bytes,
    _app: &'a kxed_core::AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    let limit = event_payload_limit(NAME.len());
    if bytes.len() > limit {
        OVERSIZED_HITS.fetch_add(1, Ordering::AcqRel);
    } else if bytes.len() == limit {
        EXACT_HITS.fetch_add(1, Ordering::AcqRel);
    }
    Box::pin(async { EventOnOutcome::Handled })
}

kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration {
        name: NAME,
        explicit: true,
        source: "frame_preflight::Sized",
        codec: kxed_runtime::event::__event_codec(NAME),
        json: no_json,
    }
}

kxed_runtime::event::__inventory::submit! {
    EventOn {
        event: NAME,
        handler: "frame_preflight::count",
        delivery: OnDelivery::EveryProcess,
        call: count,
    }
}

#[tokio::test]
async fn an_event_rejected_by_wire_size_never_reaches_its_local_handler() {
    let limit = event_payload_limit(NAME.len());
    assert_eq!(limit, MAX_PAYLOAD - 8 - NAME.len());
    let exact_frame = encode_event_frame(NAME, &Bytes::from(vec![0_u8; limit])).unwrap();
    // 上限按 name 长度前缀最多 3 字节预留，短 name 的前缀只占 1 字节，帧比 MAX_PAYLOAD 恰好短 2 字节。
    assert_eq!(MAX_PAYLOAD - exact_frame.len(), 2);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let rejected = service.emit_encoded(NAME, Bytes::from(vec![0_u8; limit + 1]));
    let accepted = service.emit_encoded(NAME, Bytes::from(vec![0_u8; limit]));
    // 完整 drain 消费所有已接纳消息，不能用短 sleep 推断没有投递。
    let cleanup = manager.shutdown().await;
    fabric.shutdown().await;
    cleanup.unwrap();
    assert_eq!(rejected, Err(Reject::TooLarge));
    assert_eq!(accepted, Ok(()));
    assert_eq!(EXACT_HITS.load(Ordering::Acquire), 1);
    assert_eq!(
        OVERSIZED_HITS.load(Ordering::Acquire),
        0,
        "emit returned TooLarge after admitting the Event to a local subscriber"
    );
}
