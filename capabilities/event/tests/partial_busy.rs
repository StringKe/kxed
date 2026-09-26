use kxed_core::plugin::PluginManager;
use kxed_event::{
    event_json_result, postcard_from, Bytes, Event, EventCodecReg, EventJsonError, EventOn,
    EventOnOutcome, EventPlugin, EventService, Events, OnFut, Reject,
};
use kxed_fabric::{tcp_pair, CountingHandler, INITIAL_CREDIT};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static HANDLED: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize, Serialize)]
struct Heard(u64);

impl Event for Heard {
    const IDENTITY: &'static str = "partial_busy::Heard";
    const KIND: &'static str = "Heard";
    const VERSION: u32 = 1;
}

#[derive(Debug, Deserialize, Serialize)]
struct Unheard(u64);

impl Event for Unheard {
    const IDENTITY: &'static str = "partial_busy::Unheard";
    const KIND: &'static str = "Unheard";
    const VERSION: u32 = 1;
}

fn heard_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = postcard_from::<Heard>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Heard::KIND, &event)
}

fn heard_on(_bytes: Bytes) -> OnFut {
    Box::pin(async {
        HANDLED.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: Heard::IDENTITY,
        version: Heard::VERSION,
        codec: kxed_event::__event_codec(Heard::IDENTITY),
        json: heard_json,
    }
}

kxed_event::__inventory::submit! {
    EventOn {
        identity: Heard::IDENTITY,
        version: Heard::VERSION,
        call: heard_on,
    }
}

/// 本机 subscriber 已接纳时，对端全部 Busy 不能让 emit 返回 Busy：调用方按失败重发会让本机
/// handler 重复执行。本机没有接纳而对端全部 Busy 时仍是 Busy，重发不会造成重复。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn emit_reports_busy_only_when_nothing_accepted_the_event() {
    let (fabric, remote) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let mut events = Events::default();
    events.register::<Heard>();
    manager.register(EventPlugin::new(events)).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    remote.pause_all_peers(true);
    let mut emitted = 0;
    while fabric.metrics().topic_partial_busy.load(Ordering::Relaxed) == 0 {
        assert_eq!(service.emit(Heard(emitted)), Ok(()));
        emitted += 1;
        assert!(
            emitted <= u64::from(INITIAL_CREDIT),
            "the paused peer never ran out of Event credit"
        );
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while HANDLED.load(Ordering::Relaxed) < emitted {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("every accepted Event ran on this process");
    assert_eq!(service.emit(Unheard(0)), Err(Reject::Busy));

    remote.pause_all_peers(false);
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
    remote.shutdown().await;
}
