//! 优雅停机交接：旧 owner 走真实 `ResidentPlugin` 的停机顺序（watch loop 先停，再撤 hosting 并停用），
//! 接任者经真实 gossip 与 `KIND_RESIDENT_RELEASE` 拿到旧 owner 的明确结论。接任者用 crate 内的
//! `with_fabric` 与 watch loop，便于逐步驱动接管的每一轮。

use super::super::*;
use super::AskFuture;
use crate::{
    dispatch_call, dispatch_release, erased_resident, Resident, ResidentCtx, ResidentId,
    ResidentMetricsSnapshot, ResidentPlugin, ResidentRegistration, ResidentService,
};
use bytes::Bytes;
use kxed_core::plugin::{AppState, PluginManager, PluginStopSignal};
use kxed_fabric::placement::{hrw_winner, key_digest};
use kxed_fabric::{
    AskHandlerError, EchoHandler, Envelope, FabricSettings, MailboxHandler, ProcessCapabilities,
    KIND_RESIDENT_CALL, KIND_RESIDENT_RELEASE,
};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Lobby;

impl Resident for Lobby {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.graceful-handover";
    const KEY: u64 = 40_950;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Lobby)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Lobby::KEY,
        name: Lobby::NAME,
        type_path: concat!(module_path!(), "::Lobby"),
        max_call_bytes: Lobby::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Lobby::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Lobby::IDLE_TIMEOUT,
        erased: erased_resident::<Lobby>,
    }
}

/// 把入站 Resident ask 交给本进程的 service，与 facade 的 `resident_routes` 同一分发。
#[derive(Default)]
pub(super) struct Routes(pub(super) OnceLock<Arc<ResidentService>>);

impl MailboxHandler for Routes {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> AskFuture {
        let service = self.0.get().cloned();
        Box::pin(async move {
            match (envelope.kind, service) {
                (KIND_RESIDENT_RELEASE, Some(service)) => {
                    Ok(dispatch_release(service, envelope.source, envelope.payload).await)
                }
                (KIND_RESIDENT_CALL, Some(service)) => {
                    Ok(dispatch_call(service, envelope.payload).await)
                }
                _ => Err(AskHandlerError::Handler(Bytes::new())),
            }
        })
    }
}

pub(super) fn node_config(seeds: Vec<String>) -> FabricSettings {
    static NEXT: AtomicU64 = AtomicU64::new(7_000);
    let any: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricSettings {
        node_id: NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed))),
        generation: 1,
        cluster_id: "kxed-resident-graceful-handover".to_string(),
        capabilities: ProcessCapabilities::TASK_EXECUTION,
        cluster_bind: any,
        gossip_bind: any,
        cluster_advertise: any,
        gossip_advertise: any,
        seeds,
        placement_quorum: 2,
        retire_timeout: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    }
}

/// `departed_hold` 为 5.05s；`placement_lease_duration` 与 `placement_lease_renew_interval` 取短值只为让首次激活的静默期不拖长用例。
pub(super) fn handover_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(50),
        placement_lease_duration: Duration::from_secs(1),
        placement_claim_grace: Duration::from_millis(200),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: Duration::from_secs(2),
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

fn id_owned_by(owner: NodeId, other: NodeId) -> ResidentId {
    (0..10_000)
        .map(|index| format!("lobby-{index}"))
        .find(|id| hrw_winner(key_digest(Lobby::NAME, id), &[owner, other]) == Some(owner))
        .map(|id| ResidentId::new(id).expect("valid id"))
        .expect("HRW favors the owner for some id")
}

fn two_healthy_hosts(fabric: &FabricHandle) -> bool {
    let hosts = fabric.resident_hosts();
    hosts.len() == 2 && !hosts.is_degraded()
}

fn conclusive_releases(snapshot: &ResidentMetricsSnapshot) -> u64 {
    snapshot.release_released + snapshot.release_absent
}

pub(super) async fn wait_for(what: &str, within: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// 接任者第一次在有 quorum 背书的视图里看不到 `departed` 的时刻。此前的耗时是 gossip 传播与 agreement 重建，
/// 由 `fabric.detector.gossip_interval` 决定，与租约无关；交接握手从这一刻才能开始。
async fn departure_confirmed(placement: Arc<PlacementState>, departed: NodeId) -> Instant {
    loop {
        let view = placement.view();
        if !view.is_degraded() && !view.nodes().contains(&departed) {
            return Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// 先读接任者再读旧 owner：接任者的 slot 只能在旧 owner 的 slot 离表之后出现，反过来读会把正常交接误报成双持有。
async fn drive_handover(
    owner: &ResidentService,
    successor: &Arc<ResidentService>,
    id: &ResidentId,
    limit: Duration,
) -> Instant {
    let started = Instant::now();
    loop {
        let successor_active = successor.active();
        assert!(
            successor_active + owner.active() <= 1,
            "two processes hold the entity"
        );
        if successor_active == 1 {
            return Instant::now();
        }
        let _ = successor.resident::<Lobby>(id.clone()).call(Unit).await;
        assert!(started.elapsed() < limit, "no takeover within {limit:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gracefully_stopping_owner_hands_over_without_waiting_for_its_lease() {
    let settings = handover_settings();
    assert_eq!(settings.validate(), Ok(()));
    let witness = FabricHandle::boot(node_config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("boot witness");
    let seeds = vec![witness.gossip_advertise().unwrap().to_string()];

    let successor_routes = Arc::new(Routes::default());
    let successor_config = node_config(seeds.clone());
    let successor_fabric = FabricHandle::boot(successor_config, successor_routes.clone())
        .await
        .expect("boot successor fabric");
    successor_fabric.set_resident_hosting(true);
    let successor = Arc::new(ResidentService::with_fabric(
        settings.clone(),
        AppState::default(),
        successor_fabric.clone(),
    ));
    assert!(successor_routes.0.set(successor.clone()).is_ok());
    let (stop_successor, stop) = PluginStopSignal::new();
    let successor_watch = tokio::spawn(crate::placement::watch::run(
        successor_fabric.clone(),
        successor.placement(),
        successor.table(),
        settings.clone(),
        stop,
    ));

    let owner_routes = Arc::new(Routes::default());
    let owner_fabric = FabricHandle::boot(node_config(seeds), owner_routes.clone())
        .await
        .expect("boot owner fabric");
    let mut manager = PluginManager::new();
    manager.provide(owner_fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(settings.clone()))
        .unwrap();
    manager.boot().await.unwrap();
    let owner = manager.app_state().require::<ResidentService>().unwrap();
    assert!(owner_routes.0.set(owner.clone()).is_ok());
    let converged = || two_healthy_hosts(&successor_fabric) && two_healthy_hosts(&owner_fabric);
    wait_for("both hosts agreeing", Duration::from_secs(10), converged).await;

    let id = id_owned_by(owner_fabric.local_id(), successor_fabric.local_id());
    let span = claim_span(&settings);
    let activation = Instant::now() + span + Duration::from_secs(5);
    while owner
        .resident::<Lobby>(id.clone())
        .call(Unit)
        .await
        .is_err()
    {
        assert!(
            Instant::now() < activation,
            "the owner never activated {id:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(owner.active(), 1);
    // 接任者自己的启动静默期先走完：交接耗时只剩握手本身，不含启动锚点带来的等待。
    let quiet = successor.placement();
    let settled = || Instant::now() >= quiet.ready_at() + span;
    wait_for(
        "the successor's quiet span",
        span + Duration::from_secs(5),
        settled,
    )
    .await;

    let issued = owner.fence().high_water();
    let before = conclusive_releases(&owner.metrics_snapshot());
    let lease_waits = successor.placement_metrics_snapshot().claim_lease_wait;
    let retained = owner.metrics_snapshot().release_retained;
    let claim_retained = successor.placement_metrics_snapshot().claim_retained;
    let hold = departed_hold(&settings);
    let confirmed = tokio::spawn(departure_confirmed(
        successor.placement(),
        owner_fabric.local_id(),
    ));
    // 与 facade kernel 同序：plugin 全部停完立即停 Fabric，此后到达的 release 只能回 Closed。
    let stopping = async {
        manager.begin_shutdown();
        let stopped = manager.shutdown().await;
        owner_fabric.shutdown().await;
        stopped
    };
    let limit = kxed_core::testing::geometric_midpoint(settings.placement_lease_duration, hold);
    let handover = drive_handover(&owner, &successor, &id, limit);
    let (stopped, activated) = tokio::join!(stopping, handover);
    stopped.unwrap();
    let confirmed = confirmed.await.expect("departure watcher");

    // 旧 owner 停止续约后，冻结视图最多再判定一个 `placement_lease_duration` 的 Local：交接必须由应答完成，不能靠租约过期。
    let ttl = settings.placement_lease_duration;
    let elapsed = activated.saturating_duration_since(confirmed);
    assert!(
        elapsed < ttl,
        "handover took {elapsed:?} after the departure was confirmed, placement_lease_duration is {ttl:?}, lease wait is {hold:?}"
    );
    assert_eq!(owner.metrics_snapshot().release_retained, retained);
    assert_eq!(
        successor.placement_metrics_snapshot().claim_retained,
        claim_retained
    );
    assert!(
        conclusive_releases(&owner.metrics_snapshot()) > before,
        "the old owner never answered released or absent"
    );
    assert_eq!(
        successor.placement_metrics_snapshot().claim_lease_wait,
        lease_waits
    );
    assert!(successor.fence().high_water() > issued);
    assert_eq!(owner.active(), 0);
    successor.resident::<Lobby>(id).call(Unit).await.unwrap();

    stop_successor.cancel();
    successor_watch.await.expect("successor watch loop");
    successor.drain();
    assert!(
        successor
            .wait_drained(kxed_core::testing::EVENT_LIMIT)
            .await
    );
    owner_fabric.shutdown().await;
    successor_fabric.shutdown().await;
    witness.shutdown().await;
}
