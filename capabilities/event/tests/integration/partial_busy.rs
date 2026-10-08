use kxed_core::plugin::PluginManager;
use kxed_event::{
    event_json_result, postcard_from, Bytes, Event, EventCodecReg, EventJsonError, EventOn,
    EventOnOutcome, EventPlugin, EventService, OnFut, Reject,
};
use kxed_fabric::{tcp_pair, CountingHandler, FabricConfig, FabricHandle, INITIAL_CREDIT};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static HANDLED: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicU64 = AtomicU64::new(0);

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

fn heard_on(_bytes: Bytes, _app: &kxed_core::AppCtx) -> OnFut<'_> {
    Box::pin(async {
        HANDLED.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: Heard::IDENTITY,
        explicit: false,
        source: Heard::IDENTITY,
        kind: Heard::KIND,
        version: Heard::VERSION,
        codec: kxed_event::__event_codec(Heard::IDENTITY),
        json: heard_json,
    }
}

kxed_event::__inventory::submit! {
    EventOn {
        identity: Heard::IDENTITY,
        version: Heard::VERSION,
        handler: "partial_busy::handler",
        delivery: kxed_event::OnDelivery::EachProcess,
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
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    remote.pause_all_peers(true);
    let mut emitted = 0;
    while fabric.metrics().topic_partial_busy_total() == 0 {
        assert_eq!(service.emit(Heard(emitted)), Ok(()));
        emitted += 1;
        assert!(
            emitted <= u64::from(INITIAL_CREDIT),
            "the paused peer never ran out of Event credit"
        );
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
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

#[derive(Debug, Deserialize, Serialize)]
struct Seen(u64);

impl Event for Seen {
    const IDENTITY: &'static str = "partial_busy::Seen";
    const KIND: &'static str = "Seen";
    const VERSION: u32 = 1;
}

#[derive(Debug, Deserialize, Serialize)]
struct Unseen(u64);

impl Event for Unseen {
    const IDENTITY: &'static str = "partial_busy::Unseen";
    const KIND: &'static str = "Unseen";
    const VERSION: u32 = 1;
}

fn seen_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = postcard_from::<Seen>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(Seen::KIND, &event)
}

fn seen_on(_bytes: Bytes, _app: &kxed_core::AppCtx) -> OnFut<'_> {
    Box::pin(async {
        SEEN.fetch_add(1, Ordering::Relaxed);
        EventOnOutcome::Handled
    })
}

kxed_event::__inventory::submit! {
    EventCodecReg {
        identity: Seen::IDENTITY,
        explicit: false,
        source: Seen::IDENTITY,
        kind: Seen::KIND,
        version: Seen::VERSION,
        codec: kxed_event::__event_codec(Seen::IDENTITY),
        json: seen_json,
    }
}

kxed_event::__inventory::submit! {
    EventOn {
        identity: Seen::IDENTITY,
        version: Seen::VERSION,
        handler: "partial_busy::handler",
        delivery: kxed_event::OnDelivery::EachProcess,
        call: seen_on,
    }
}

fn counter(metrics: &str, series: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' ')?.parse().ok())
        .unwrap_or_else(|| panic!("missing series {series}"))
}

/// 成员视图仍列着、session 已断的对端不是背压：本机没有接纳时 emit 报 `PeerDead` 并计入
/// `reject{reason="peer_dead"}`，不计 topic Busy；本机已接纳时远端断连同样不让 emit 失败。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn emit_reports_peer_dead_when_the_only_peer_lost_its_session() {
    let peer = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let mut config = FabricConfig::with_ephemeral_ports().unwrap();
    config.seeds = vec![peer.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let fabric = FabricHandle::boot(config, CountingHandler::new())
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fabric.session_count() != 1 || fabric.live_nodes().len() != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();

    peer.emergency_stop();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fabric.session_count() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the stopped peer's session was not torn down");
    let before = fabric.render_metrics();
    assert_eq!(service.emit(Unseen(0)), Err(Reject::PeerDead));
    assert_eq!(service.emit(Seen(0)), Ok(()));
    let after = fabric.render_metrics();
    assert_eq!(
        fabric.live_nodes().len(),
        2,
        "membership dropped the peer before the emits, so they never targeted it"
    );
    let peer_dead = "kxed_fabric_tell_reject_total{reason=\"peer_dead\"}";
    assert!(counter(&after, peer_dead) > counter(&before, peer_dead));
    assert_eq!(
        counter(&after, "kxed_fabric_tell_busy_total{dest=\"topic\"}"),
        0
    );
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while SEEN.load(Ordering::Relaxed) < 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the locally accepted Event did not run");

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
    peer.shutdown().await;
}
