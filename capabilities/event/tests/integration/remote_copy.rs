use kxed_core::plugin::PluginManager;
use kxed_event::{
    encode_event_frame, event_json_result, postcard_bytes, postcard_from, Bytes, Event,
    EventCodecReg, EventJsonError, EventOn, EventOnOutcome, EventPlugin, EventService, Events,
    OnFut,
};
use kxed_fabric::{tcp_pair, CountingHandler};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

static RECEIVED_AT: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Deserialize, Serialize)]
struct Remote(u64);

impl Event for Remote {
    const IDENTITY: &'static str = "remote_copy::Remote";
    const KIND: &'static str = "Remote";
    const VERSION: u32 = 1;
}

fn remote_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = postcard_from::<Remote>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Remote::KIND, &event)
}

fn remote_on(bytes: Bytes, _app: kxed_core::AppCtx) -> OnFut {
    RECEIVED_AT.store(bytes.as_ptr() as usize, Ordering::Release);
    Box::pin(async { EventOnOutcome::Handled })
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: Remote::IDENTITY,
        source: Remote::IDENTITY,
        kind: Remote::KIND,
        version: Remote::VERSION,
        codec: kxed_event::__event_codec(Remote::IDENTITY),
        json: remote_json,
    }
}

kxed_event::__inventory::submit! {
    EventOn {
        identity: Remote::IDENTITY,
        version: Remote::VERSION,
        delivery: kxed_event::OnDelivery::EachProcess,
        call: remote_on,
    }
}

/// 跨进程帧是 Fabric 读缓冲的切片；排队的 Event 若继续引用它，一个小 payload 就能钉住整块缓冲，
/// 而 subscriber 预算只计 payload 长度。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_remote_event_does_not_keep_the_read_buffer_alive() {
    let (fabric, remote) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let mut events = Events::default();
    events.register::<Remote>();
    manager.register(EventPlugin::new(events)).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    let payload = postcard_bytes(&Remote(7)).unwrap();
    let frame = encode_event_frame(Remote::IDENTITY, Remote::VERSION, &payload).unwrap();
    let mut buffer = vec![0_u8; 8 * 1024];
    buffer[1024..1024 + frame.len()].copy_from_slice(&frame);
    let read_buffer = Bytes::from(buffer);
    let range = read_buffer.as_ptr_range();
    service
        .accept(
            Remote::IDENTITY,
            read_buffer.slice(1024..1024 + frame.len()),
        )
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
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
