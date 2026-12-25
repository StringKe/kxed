//! 接管门控端到端黑盒测试：基于真实 gossip 收敛与 `KIND_RESIDENT_RELEASE` 跨节点往返验证门控接线。

use kxed_core::plugin::PluginManager;
use kxed_runtime::fabric::placement::{hrw_winner, key_digest};
use kxed_runtime::fabric::{
    FabricHandle, FabricSettings, NodeId, PLACEMENT_PROBE_TTL, ProcessCapabilities,
};
use kxed_runtime::resident::{
    Resident, ResidentCtx, ResidentId, ResidentPlugin, ResidentRegistration,
    ResidentReleaseOutcome, ResidentService, ResidentSettings,
};
use predecessor::ScriptedPredecessor;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use support::wait_until;

mod predecessor;
#[path = "../support/mod.rs"]
mod support;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Room;

impl Resident for Room {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.claim-room";
    const KEY: u64 = 41_000;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Room)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Room::KEY,
        name: Room::NAME,
        type_path: concat!(module_path!(), "::Room"),
        max_call_bytes: Room::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Room::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Room::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Room>,
    }
}

fn unique_node_id() -> NodeId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed)))
}

fn node_config(seeds: Vec<String>) -> FabricSettings {
    // 传入端口 0 交由内核在 `bind` 时直接分配，避免预留端口与实际绑定之间的并发抢占竞争。
    let cluster_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let gossip_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricSettings {
        node_id: unique_node_id(),
        generation: 1,
        cluster_id: "kxed-resident-claim-tests".to_string(),
        capabilities: ProcessCapabilities::TASK_EXECUTION,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds,
        placement_quorum: 2,
        retire_timeout: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    }
}

/// 接管窗口（`lease_duration + claim_grace`）取 5s 以覆盖免握手下界（探针 TTL 3s + 续约间隔 0.05s + fence 秒 1s = 4.05s），使视图稳定后可触发零 RTT 激活。
fn probe_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(50),
        placement_lease_duration: Duration::from_secs(4),
        placement_claim_grace: Duration::from_secs(1),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: Duration::from_secs(3),
        ..ResidentSettings::default()
    }
}

/// 接管跨度：这份配置下是不握手下界 4.05s 加 `lease_duration`，长于 takeover window。
fn claim_span(settings: &ResidentSettings) -> Duration {
    PLACEMENT_PROBE_TTL
        + settings.placement_lease_renew_interval
        + Duration::from_secs(1)
        + settings.placement_lease_duration
}

/// 从 `start` 起查找一个在 `[local, other]` 候选集下由 HRW 分配给 `local` 的业务标识。
fn id_favoring(local: NodeId, other: NodeId, start: usize) -> ResidentId {
    for index in start..start + 10_000 {
        let candidate = format!("room-{index}");
        let digest = key_digest(Room::NAME, &candidate);
        if hrw_winner(digest, &[local, other]) == Some(local) {
            return ResidentId::new(candidate).expect("valid id");
        }
    }
    unreachable!("HRW must favor local for some id in a reasonably sized search space")
}

/// 一个假前任先起来并申报 hosting；owner 以它为 seed 加入，quorum = 2。
struct Cluster {
    settings: ResidentSettings,
    predecessor: Arc<ScriptedPredecessor>,
    predecessor_fabric: FabricHandle,
    owner_fabric: FabricHandle,
    manager: PluginManager,
    owner: Arc<ResidentService>,
}

impl Cluster {
    async fn boot() -> Self {
        let settings = probe_settings();
        let predecessor = Arc::new(ScriptedPredecessor::new(0));
        let predecessor_fabric = FabricHandle::boot(node_config(Vec::new()), predecessor.clone())
            .await
            .expect("boot predecessor fabric");
        predecessor_fabric.set_resident_hosting(true);
        let owner_fabric = FabricHandle::boot(
            node_config(vec![
                predecessor_fabric.gossip_advertise().unwrap().to_string(),
            ]),
            Arc::new(kxed_runtime::fabric::EchoHandler),
        )
        .await
        .expect("boot owner fabric");
        owner_fabric.set_resident_hosting(true);
        let mut manager = PluginManager::new();
        manager.provide(owner_fabric.clone()).unwrap();
        manager
            .register(ResidentPlugin::new(settings.clone()))
            .unwrap();
        manager.boot().await.unwrap();
        let owner = manager.app_state().require::<ResidentService>().unwrap();
        let cluster = Self {
            settings,
            predecessor,
            predecessor_fabric,
            owner_fabric,
            manager,
            owner,
        };
        cluster
            .wait_for_quorum("owner reaching quorum with the predecessor")
            .await;
        cluster
    }

    async fn wait_for_quorum(&self, what: &str) {
        wait_until(
            || {
                let hosts = self.owner_fabric.resident_hosts();
                hosts.len() == 2 && !hosts.is_degraded()
            },
            what,
        )
        .await;
    }

    fn id_favoring_owner(&self, start: usize) -> ResidentId {
        id_favoring(
            self.owner_fabric.local_id(),
            self.predecessor_fabric.local_id(),
            start,
        )
    }

    async fn shutdown(mut self) {
        self.manager.begin_shutdown();
        self.manager.shutdown().await.unwrap();
        self.owner_fabric.shutdown().await;
        self.predecessor_fabric.shutdown().await;
    }
}

/// 刚加入集群时尚未满足免握手稳定条件，首次调用发起后台握手；前任返回 `Absent` 且等满启动静默期后放行激活。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_gate_hands_off_from_an_absent_predecessor_over_a_real_wire_path() {
    let cluster = Cluster::boot().await;
    let owner = cluster.owner.clone();
    let absent_id = cluster.id_favoring_owner(0);
    cluster
        .predecessor
        .script(&absent_id, vec![ResidentReleaseOutcome::Absent]);
    assert!(
        owner
            .resident::<Room>(absent_id.clone())
            .call(Unit)
            .await
            .is_err()
    );
    assert_eq!(owner.placement_metrics_snapshot().claim_skipped, 0);
    activate_with_retries(&owner, absent_id, claim_span(&cluster.settings)).await;
    assert!(owner.placement_metrics_snapshot().claim_absent >= 1);
    assert_eq!(owner.active(), 1);
    cluster.shutdown().await;
}

/// 触发视图再次变更以重置稳定窗口，前任先返回两次 `Retained` 再返回 `Released`，验证归属节点执行真实退避重试直至成功激活。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_gate_backs_off_while_the_predecessor_retains_over_a_real_wire_path() {
    let cluster = Cluster::boot().await;
    let owner = cluster.owner.clone();
    cluster.predecessor_fabric.set_resident_hosting(false);
    wait_until(
        || cluster.owner_fabric.resident_hosts().len() == 1,
        "owner noticing the predecessor left the candidate set",
    )
    .await;
    cluster.predecessor_fabric.set_resident_hosting(true);
    cluster
        .wait_for_quorum("owner noticing the predecessor rejoined")
        .await;
    let retained_id = cluster.id_favoring_owner(10_000);
    cluster.predecessor.script(
        &retained_id,
        vec![
            ResidentReleaseOutcome::Retained,
            ResidentReleaseOutcome::Retained,
            ResidentReleaseOutcome::Released,
        ],
    );
    activate_with_retries(&owner, retained_id, claim_span(&cluster.settings)).await;
    let snapshot = owner.placement_metrics_snapshot();
    assert!(snapshot.claim_retained >= 2);
    assert!(snapshot.claim_released >= 1);
    assert_eq!(owner.active(), 1);
    cluster.shutdown().await;
}

/// 接管窗口覆盖免握手下界且视图已稳定满一个接管跨度时，冷激活走零 RTT 免握手路径直接放行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_gate_skips_the_handshake_once_the_view_is_stable_over_a_real_wire_path() {
    let cluster = Cluster::boot().await;
    let owner = cluster.owner.clone();
    tokio::time::sleep(claim_span(&cluster.settings)).await;
    let stable_id = cluster.id_favoring_owner(20_000);
    owner.resident::<Room>(stable_id).call(Unit).await.unwrap();
    assert!(owner.placement_metrics_snapshot().claim_skipped >= 1);
    assert_eq!(owner.active(), 1);
    cluster.shutdown().await;
}

/// 轮询重试直至门控放行并完成激活。
async fn activate_with_retries(owner: &Arc<ResidentService>, id: ResidentId, gate: Duration) {
    let deadline = tokio::time::Instant::now() + gate + Duration::from_secs(5);
    loop {
        if owner.resident::<Room>(id.clone()).call(Unit).await.is_ok() {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("claim gate never let the owner activate {id:?}");
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}
