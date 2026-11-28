use kxed_core::plugin::PluginManager;
use kxed_runtime::event::{
    decode_payload, encode_event_frame, event_json_result, payload_bytes, Bytes, Event,
    EventCodecRegistration, EventJsonError, EventOn, EventOnOutcome, EventPlugin, EventService,
    OnFuture,
};
use kxed_runtime::fabric::{tcp_pair, CountingHandler};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};

static RECEIVED_AT: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Deserialize, Serialize)]
struct Remote(u64);

impl Event for Remote {
    const NAME: &'static str = "Remote";
}

fn remote_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<Remote>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Remote::NAME, &event)
}

fn remote_on<'a>(
    bytes: Bytes,
    _app: &'a kxed_core::AppCtx,
    _task: Option<&'a kxed_runtime::event::DeliveryTask>,
) -> OnFuture<'a> {
    RECEIVED_AT.store(bytes.as_ptr() as usize, Ordering::Release);
    Box::pin(async { EventOnOutcome::Handled })
}

kxed_runtime::event::__inventory::submit! {
    EventCodecRegistration {
        name: Remote::NAME,
        explicit: false,
        source: "remote_copy::Remote",
        codec: kxed_runtime::event::__event_codec(Remote::NAME),
        json: remote_json,
    }
}

kxed_runtime::event::__inventory::submit! {
    EventOn {
        event: Remote::NAME,
        handler: "remote_copy::remote_on",
        delivery: kxed_runtime::event::OnDelivery::EveryProcess,
        call: remote_on,
    }
}

/// 跨进程帧是 Fabric 读缓冲的切片；排队的 Event 若继续引用它，一个小 payload 就能钉住整块缓冲，而 subscriber 预算只计 payload 长度。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remote_event_does_not_keep_the_read_buffer_alive() {
    let (fabric, remote) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    let payload = payload_bytes(&Remote(7)).unwrap();
    let frame = encode_event_frame(Remote::NAME, &payload).unwrap();
    let mut buffer = vec![0_u8; 8 * 1024];
    buffer[1024..1024 + frame.len()].copy_from_slice(&frame);
    let read_buffer = Bytes::from(buffer);
    let range = read_buffer.as_ptr_range();
    service
        .accept(Remote::NAME, read_buffer.slice(1024..1024 + frame.len()))
        .unwrap();

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while RECEIVED_AT.load(Ordering::Acquire) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the remote Event reached its handler");
    let received = RECEIVED_AT.load(Ordering::Acquire) as *const u8;
    assert!(!range.contains(&received));

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
    remote.shutdown().await;
}
