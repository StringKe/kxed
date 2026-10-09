//! 对端 begin_shutdown 的那一刻起，本机不再把新 dispatch 与新亲和 Task 交给它：陈旧选路撞上
//! 证明未执行的拒收时改投别的候选或本机，gossip 通告到达后候选集直接剔除它，Resident 放置候选不变。

use super::task_affinity_placement::storage;
use bytes::Bytes;
use kxed::plugin::{PluginManager, PluginReadiness};
use kxed::{
    App, AppCtx, AppCtxTasks, AppErr, ConfigLoader, NormalTask, RuntimeConfig, TaskAffinity,
    TaskCtx, TaskOptions, TaskOutcome, TaskService,
};
use kxed_fabric::{
    AskHandlerError, Envelope, FabricConfig, FabricHandle, InboundMode, MailboxHandler,
    NodeCapabilities, NodeId, Reject, KIND_RESERVED, KIND_TASK_EXECUTE,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const NAMESPACE: &str = "kxed.tests.drain_withdrawal";

#[kxed::task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 64,
    max_result = 64
)]
struct DrainAffineTask(u32);

impl NormalTask for DrainAffineTask {
    async fn run(self, _: &TaskCtx) -> Result<Self::Output, Self::Error> {
        Ok(self.0 + 1)
    }
}

/// 本机执行时稍作停顿，让并发调用抬高本机负载，选路才会把一部分调用派给对端。
#[kxed::dispatch]
async fn drain_probe(_ctx: &kxed::AppCtx, value: u32) -> Result<u32, AppErr> {
    tokio::time::sleep(Duration::from_millis(30)).await;
    Ok(value + 1)
}

#[derive(Default)]
struct Probe {
    dispatch_rejects: AtomicUsize,
    late_task_attempts: AtomicUsize,
    executed: AtomicUsize,
}

/// 对端进程，Task 执行交给真实 `TaskService`。dispatch 在 drain 之前回 Busy（原缺陷里已关闭的
/// Mailbox），drain 之后与 facade Mailbox 一样对新 dispatch 与新 Task 执行回 Closed。
struct DrainingPeer {
    service: TaskService,
    readiness: PluginReadiness,
    probe: Arc<Probe>,
}

impl MailboxHandler for DrainingPeer {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        let draining = self.readiness.is_draining();
        if envelope.kind > KIND_RESERVED {
            self.probe.dispatch_rejects.fetch_add(1, Ordering::AcqRel);
            return Err(if draining {
                Reject::Closed
            } else {
                Reject::Busy
            });
        }
        if envelope.kind == KIND_TASK_EXECUTE && draining {
            self.probe.late_task_attempts.fetch_add(1, Ordering::AcqRel);
            return Err(Reject::Closed);
        }
        Ok(())
    }

    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        if envelope.kind != KIND_TASK_EXECUTE {
            return Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(b"unused"))) });
        }
        self.probe.executed.fetch_add(1, Ordering::AcqRel);
        let service = self.service.clone();
        Box::pin(async move {
            service
                .accept_remote_execution(envelope.payload)
                .await
                .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    }
}

struct Peer {
    id: NodeId,
    seed: String,
    probe: Arc<Probe>,
    _fabric: FabricHandle,
    manager: PluginManager,
}

/// 与 facade kernel 相同的接线：intake 判定读 PluginReadiness 的 draining，begin_shutdown 即关闭。
async fn start_peer(store: Arc<kxed::task::storage::SqlTaskStore>) -> Peer {
    let (manager, service) = storage::receiver(store).await;
    let readiness = manager.readiness();
    let probe = Arc::new(Probe::default());
    let handler = Arc::new(DrainingPeer {
        service,
        readiness: readiness.clone(),
        probe: probe.clone(),
    });
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricConfig {
        node_id: NodeId(0xC1),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: NodeCapabilities::TASK_EXECUTION,
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 1,
        retire_deadline: Duration::from_secs(3),
        seeds: Vec::new(),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    };
    let fabric = FabricHandle::boot(config, handler)
        .await
        .expect("peer Fabric boot");
    fabric.set_resident_hosting(true);
    assert!(fabric.set_work_intake(move || !readiness.is_draining()));
    let seed = fabric.gossip_advertise().expect("peer gossip").to_string();
    Peer {
        id: fabric.local_id(),
        seed,
        probe,
        _fabric: fabric,
        manager,
    }
}

fn app_config(seed: String) -> RuntimeConfig {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("fabric.seeds", vec![seed])
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

async fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn has<T>(nodes: &[(NodeId, T)], node: NodeId) -> bool {
    nodes.iter().any(|(candidate, _)| *candidate == node)
}

fn key_owned_by(target: NodeId, hosts: &[NodeId]) -> String {
    (0..2_000)
        .map(|index| format!("room-{index}"))
        .find(|key| {
            let digest = kxed_fabric::placement::key_digest(NAMESPACE, key);
            kxed_fabric::placement::hrw_winner(digest, hosts) == Some(target)
        })
        .expect("an affinity key hashes to the peer")
}

async fn submit_affine(ctx: &AppCtx, value: u32, key: &str) {
    let affinity = TaskAffinity::new(NAMESPACE, Bytes::from(key.to_owned())).expect("affinity");
    let handle = ctx
        .submit(
            DrainAffineTask(value),
            TaskOptions::default()
                .with_max_result(64)
                .with_affinity(affinity),
        )
        .await
        .expect("submit accepted");
    let outcome = handle.result().await.expect("result available");
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Succeeded(value + 1),
        "affine task failed while its owner drains: {outcome:?}"
    );
}

/// 每一次调用都必须成功：对端拒收只证明 handler 没跑，调用方改投本机，不向业务返回 503。
async fn dispatch_burst(ctx: &AppCtx, round: u32) {
    let calls: Vec<_> = (0..24)
        .map(|index| round * 100 + index)
        .map(|value| {
            let ctx = ctx.clone();
            (
                value,
                tokio::spawn(async move { drain_probe(&ctx, value).await }),
            )
        })
        .collect();
    for (value, call) in calls {
        match call.await.expect("dispatch task joins") {
            Ok(reply) => assert_eq!(reply, value + 1),
            Err(error) => panic!("dispatch failed with {}: {error}", error.status()),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_draining_peer_stops_receiving_new_dispatch_and_affine_tasks() {
    let store = storage::new().await;
    let peer = start_peer(store.clone()).await;
    let app = App::new()
        .runtime_config(app_config(peer.seed.clone()))
        .task_store(store)
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    assert!(app.state::<TaskService>().is_some());
    let ctx = app.app().clone();
    wait_until(
        "the peer never became a dispatch candidate and host",
        || {
            let hosts = fabric.resident_hosts();
            !hosts.degraded()
                && has(hosts.as_slice(), peer.id)
                && has(fabric.eligible_task_load_snapshot().as_slice(), peer.id)
        },
    )
    .await;
    let hosts: Vec<NodeId> = fabric
        .resident_hosts()
        .as_slice()
        .iter()
        .map(|(node, _)| *node)
        .collect();
    let key = key_owned_by(peer.id, &hosts);
    submit_affine(&ctx, 1, &key).await;
    assert_eq!(
        peer.probe.executed.load(Ordering::Acquire),
        1,
        "the peer owns the affinity key before its drain"
    );

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let mut round = 0;
    while peer.probe.dispatch_rejects.load(Ordering::Acquire) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no dispatch call was routed to the peer"
        );
        dispatch_burst(&ctx, round).await;
        round += 1;
    }

    peer.manager.begin_shutdown();
    for value in 10..14 {
        submit_affine(&ctx, value, &key).await;
        dispatch_burst(&ctx, round).await;
        round += 1;
    }
    wait_until("the peer's drain was never gossiped to the caller", || {
        !has(fabric.eligible_task_load_snapshot().as_slice(), peer.id)
            && !fabric.work_intake_of(peer.id)
    })
    .await;
    let hosts = fabric.resident_hosts();
    assert!(
        !hosts.degraded() && has(hosts.as_slice(), peer.id),
        "a draining peer must stay a resident host"
    );

    let dispatch_seen = peer.probe.dispatch_rejects.load(Ordering::Acquire);
    let task_seen = peer.probe.late_task_attempts.load(Ordering::Acquire);
    for value in 20..24 {
        submit_affine(&ctx, value, &key).await;
        dispatch_burst(&ctx, round).await;
        round += 1;
    }
    assert_eq!(
        peer.probe.dispatch_rejects.load(Ordering::Acquire),
        dispatch_seen,
        "dispatch was still routed to a withdrawn peer"
    );
    assert_eq!(
        peer.probe.late_task_attempts.load(Ordering::Acquire),
        task_seen,
        "an affine Task was still routed to a withdrawn peer"
    );
    assert_eq!(
        peer.probe.executed.load(Ordering::Acquire),
        1,
        "a Task executed on the peer after its drain began"
    );

    app.shutdown().await.expect("app shutdown");
    let mut manager = peer.manager;
    manager.shutdown().await.expect("peer shutdown");
}
