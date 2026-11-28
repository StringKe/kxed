//! 多节点冷 key 在 `notify` 唤醒下的握手激活测试：`notify` 在自身重试预算内等待释放握手完成并消费 `Cleared` 激活实体。

use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::fabric::placement::{hrw_winner, key_digest};
use kxed_runtime::fabric::{
    Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId, ProcessCapabilities,
    PLACEMENT_PROBE_TTL,
};
use kxed_runtime::resident::{
    encode_bounded, Resident, ResidentCtx, ResidentId, ResidentPlugin, ResidentRegistration,
    ResidentReleaseOutcome, ResidentReleaseReply, ResidentService, ResidentSettings,
    WIRE_MAX_PAYLOAD,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

static HANDLED: AtomicUsize = AtomicUsize::new(0);

struct Account;

impl Resident for Account {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.claim-notify-account";
    const KEY: u64 = 41_010;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Account)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        HANDLED.fetch_add(1, Ordering::SeqCst);
        Ok(Unit)
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Account::KEY,
        name: Account::NAME,
        type_path: concat!(module_path!(), "::Account"),
        max_call_bytes: Account::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Account::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Account::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Account>,
    }
}

type AskFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, kxed_runtime::fabric::AskHandlerError>> + Send>>;

/// 对每次 release 都回 `Absent` 的前任：owner 的握手一次 RTT 就能清除它。
struct AbsentPredecessor;

impl MailboxHandler for AbsentPredecessor {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let reply = ResidentReleaseReply::new(ResidentReleaseOutcome::Absent, 0);
        Box::pin(async move { Ok(encode_bounded(&reply, WIRE_MAX_PAYLOAD).expect("reply fits")) })
    }
}

fn node_config(seeds: Vec<String>) -> FabricSettings {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let cluster_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let gossip_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricSettings {
        node_id: NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed))),
        generation: 1,
        cluster_id: "kxed-resident-claim-notify-tests".to_string(),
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

/// 默认 takeover window（`lease_duration` 3s 加 `claim_grace` 1s）短于不握手下界，冷激活一律走握手。
fn settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(50),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: Duration::from_secs(3),
        ..ResidentSettings::default()
    }
}

fn claim_span(settings: &ResidentSettings) -> Duration {
    PLACEMENT_PROBE_TTL
        + settings.placement_lease_renew_interval
        + Duration::from_secs(1)
        + settings.placement_lease_duration
}

fn id_favoring(local: NodeId, other: NodeId) -> ResidentId {
    (0..10_000)
        .map(|index| format!("account-{index}"))
        .find(|candidate| {
            hrw_winner(key_digest(Account::NAME, candidate), &[local, other]) == Some(local)
        })
        .map(|candidate| ResidentId::new(candidate).expect("valid id"))
        .expect("HRW favors local for some id")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_notify_activates_a_cold_key_behind_the_claim_handshake() {
    let settings = settings();
    let predecessor = FabricHandle::boot(node_config(Vec::new()), Arc::new(AbsentPredecessor))
        .await
        .expect("boot predecessor fabric");
    predecessor.set_resident_hosting(true);
    let seed = predecessor.gossip_advertise().unwrap().to_string();
    let owner_fabric = FabricHandle::boot(
        node_config(vec![seed]),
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

    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    while {
        let hosts = owner_fabric.resident_hosts();
        hosts.len() != 2 || hosts.is_degraded()
    } {
        assert!(
            tokio::time::Instant::now() < deadline,
            "owner 没有与前任达成 quorum"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // 就绪满一个接管跨度后握手无需等待静默期，单次释放往返即可清除前任。
    tokio::time::sleep(claim_span(&settings) + Duration::from_millis(500)).await;

    let id = id_favoring(owner_fabric.local_id(), predecessor.local_id());
    owner
        .resident::<Account>(id)
        .notify(Unit)
        .await
        .expect("notify 在重试预算内等到握手清除并投递");
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    while HANDLED.load(Ordering::SeqCst) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "notify 没有激活实体"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let placement = owner.placement_metrics_snapshot();
    assert_eq!(placement.claim_skipped, 0);
    assert!(placement.claim_absent >= 1);

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    owner_fabric.shutdown().await;
    predecessor.shutdown().await;
}
