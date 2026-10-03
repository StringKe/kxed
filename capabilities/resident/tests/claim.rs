//! 接管门控黑盒合同（docs/RESIDENT.md 第 6 节）：真实 gossip 收敛 + 真实
//! `KIND_RESIDENT_RELEASE` wire round-trip 证明门控接线；纳秒级边界与
//! `Retained`/`Unreachable`/`lease_wait` 分支见 `src/placement/claim/tests.rs`。

use kxed_core::plugin::PluginManager;
use kxed_fabric::placement::{hrw_winner, key_digest};
use kxed_fabric::{FabricConfig, FabricHandle, NodeCapabilities, NodeId, PLACEMENT_PROBE_TTL};
use kxed_resident::{
    Resident, ResidentCtx, ResidentDecl, ResidentFuture, ResidentId, ResidentPlugin,
    ResidentReleaseOutcome, ResidentService, ResidentSettings,
};
use predecessor::ScriptedPredecessor;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::wait_until;

#[path = "claim/predecessor.rs"]
mod predecessor;
mod support;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Room;

impl Resident for Room {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.claim-room";
    const KIND: u16 = 41_000;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Room) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

inventory::submit! {
    ResidentDecl {
        kind: Room::KIND,
        namespace: Room::NAMESPACE,
        type_path: concat!(module_path!(), "::Room"),
        version: Room::VERSION,
        max_call_bytes: Room::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Room::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Room::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Room>,
    }
}

fn unique_node_id() -> NodeId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed)))
}

fn node_config(seeds: Vec<String>) -> FabricConfig {
    // 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，
    // 并行用例可能抢到同一个号，boot 随机以 AddrInUse 失败。
    let cluster_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let gossip_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricConfig {
        node_id: unique_node_id(),
        generation: 1,
        cluster_id: "kxed-resident-claim-tests".to_string(),
        capabilities: NodeCapabilities::TASK_EXECUTION,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        seeds,
        placement_quorum: 2,
        retire_deadline: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    }
}

/// takeover window（`lease_ttl + claim_grace`）取 5s：跳过握手的路径要求窗口盖得住
/// 探针 TTL 3s、lease_tick 0.05s 与一个 fence 秒（合计 4.05s），
/// 更短的窗口一律走握手，「视图稳定后零 RTT 激活」那一步就永远等不到。
fn probe_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_secs(4),
        placement_claim_grace: Duration::from_secs(1),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: Duration::from_secs(3),
        ..ResidentSettings::default()
    }
}

/// 接管跨度：这份配置下是不握手下界 4.05s 加 `lease_ttl`，长于 takeover window。
fn claim_span(settings: &ResidentSettings) -> Duration {
    PLACEMENT_PROBE_TTL
        + settings.placement_lease_tick
        + Duration::from_secs(1)
        + settings.placement_lease_ttl
}

/// 在 `[local, other]` 之间挑一个 `hrw_winner` 判给 `local` 的 id，从
/// `start` 开始找——否则这次冷激活根本不会落在 `local` 的接管门控上。
fn id_favoring(local: NodeId, other: NodeId, start: usize) -> ResidentId {
    for index in start..start + 10_000 {
        let candidate = format!("room-{index}");
        let digest = key_digest(Room::NAMESPACE, &candidate);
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
            node_config(vec![predecessor_fabric
                .gossip_advertise()
                .unwrap()
                .to_string()]),
            Arc::new(kxed_fabric::EchoHandler),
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
                hosts.len() == 2 && !hosts.degraded()
            },
            Duration::from_secs(10),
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

/// 刚 join 不能零 RTT，第一次调用只发起握手。假前任对这个 id 回 `Absent`；owner 的真实
/// 握手走完整条 ask -> 解码 -> 清空前任集合 -> 启动静默期的路径，静默期与零 RTT 的稳定判据同时到期。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_gate_hands_off_from_an_absent_predecessor_over_a_real_wire_path() {
    let cluster = Cluster::boot().await;
    let owner = cluster.owner.clone();
    let absent_id = cluster.id_favoring_owner(0);
    cluster
        .predecessor
        .script(&absent_id, vec![ResidentReleaseOutcome::Absent]);
    assert!(owner
        .of::<Room>(absent_id.clone())
        .call(Unit)
        .await
        .is_err());
    assert_eq!(owner.placement_metrics_snapshot().claim_skipped, 0);
    activate_with_retries(&owner, absent_id, claim_span(&cluster.settings)).await;
    assert!(owner.placement_metrics_snapshot().claim_absent >= 1);
    assert_eq!(owner.active(), 1);
    cluster.shutdown().await;
}

/// 让视图再变一次（假前任退出又回到候选集），使稳定窗口重新计时；假前任先回两次
/// `Retained` 再回 `Released`；owner 必须真实退避重试，不能把 `Retained` 当成清除信号，最终仍然成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_gate_backs_off_while_the_predecessor_retains_over_a_real_wire_path() {
    let cluster = Cluster::boot().await;
    let owner = cluster.owner.clone();
    cluster.predecessor_fabric.set_resident_hosting(false);
    wait_until(
        || cluster.owner_fabric.resident_hosts().len() == 1,
        Duration::from_secs(10),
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

/// 窗口（5s）盖住不经握手的下界（探针 TTL 3s + lease tick 0.05s + fence 秒 1s），
/// 视图稳定了一整个接管跨度，冷激活零 RTT 直接放行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_gate_skips_the_handshake_once_the_view_is_stable_over_a_real_wire_path() {
    let cluster = Cluster::boot().await;
    let owner = cluster.owner.clone();
    tokio::time::sleep(claim_span(&cluster.settings)).await;
    let stable_id = cluster.id_favoring_owner(20_000);
    owner.of::<Room>(stable_id).call(Unit).await.unwrap();
    assert!(owner.placement_metrics_snapshot().claim_skipped >= 1);
    assert_eq!(owner.active(), 1);
    cluster.shutdown().await;
}

/// 门控不阻塞调用：非零重试次数就是它没有在第一次调用里挂到超时的证据；
/// 真正的「立刻返回」时序断言在白盒测试里用 paused clock 做过精确证明。
async fn activate_with_retries(owner: &Arc<ResidentService>, id: ResidentId, gate: Duration) {
    let deadline = tokio::time::Instant::now() + gate + Duration::from_secs(5);
    loop {
        if owner.of::<Room>(id.clone()).call(Unit).await.is_ok() {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("claim gate never let the owner activate {id:?}");
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}
