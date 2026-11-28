//! 亲和 Task 必须落到 HRW 选出的目标节点：两个真实 Fabric 执行节点负载完全相同（最闲选路始终命中同一节点），两个不同 affinity key 分别命中各自节点即可证明按 HRW 目标投递。

use bytes::Bytes;
use kxed::app::AppCtxAccess as _;
use kxed::config::ConfigLoader;
use kxed::resident::{Handles, Resident, ResidentCtx};
use kxed::task::{AppCtxTasks, NormalTask, TaskAffinity, TaskCtx, TaskService};
use kxed::{resident, task, App, AppCtx};
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId,
    ProcessCapabilities, KIND_TASK_EXECUTE,
};
use kxed_runtime::task::TaskSettings;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const AFFINITY_NAMESPACE: &str = "kxed.tests.affine_room";

pub(crate) mod storage;

#[derive(kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
struct AffineTask(u32);

#[task(max_input = 64, max_result = 64)]
impl NormalTask for AffineTask {
    async fn run(self, _: &TaskCtx) -> Result<u32, String> {
        Ok(self.0 + 1)
    }
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct RoomCall;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct RoomReply;

struct AffineRoom;

/// 使 App 成为放置候选：`ResidentPlugin` 无任何声明时不发布 `resident_hosting`，本机不会进入 `resident_hosts()`。
#[resident(
    name = "kxed.tests.affine_room",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m",
)]
impl Resident for AffineRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(AffineRoom)
    }
}

#[kxed::handles]
impl Handles<RoomCall> for AffineRoom {
    type Reply = RoomReply;

    async fn handle(&mut self, _call: RoomCall, _ctx: &ResidentCtx) -> Result<RoomReply, String> {
        Ok(RoomReply)
    }
}

/// 记录本节点收到的 `KIND_TASK_EXECUTE` 帧数后转交本机 `TaskService` 执行，以帧计数直接证明投递落点。
struct RecordingExecutor {
    service: TaskService,
    received: Arc<AtomicUsize>,
}

impl MailboxHandler for RecordingExecutor {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        if envelope.kind == KIND_TASK_EXECUTE {
            self.received.fetch_add(1, Ordering::AcqRel);
        }
        let service = self.service.clone();
        Box::pin(async move {
            service
                .accept_remote_execution(envelope.payload)
                .await
                .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    }
}

struct Executor {
    id: NodeId,
    received: Arc<AtomicUsize>,
    seed: String,
    _fabric: FabricHandle,
    manager: kxed::plugin::PluginManager,
}

impl Executor {
    fn taken(&self) -> usize {
        self.received.load(Ordering::Acquire)
    }

    async fn shutdown(mut self) {
        self.manager.shutdown().await.unwrap();
    }
}

async fn start_executor(
    node: u128,
    seeds: Vec<String>,
    store: Arc<kxed::task::storage::SqlTaskStore>,
) -> Executor {
    let received = Arc::new(AtomicUsize::new(0));
    let (manager, service) = storage::receiver(store).await;
    let handler = Arc::new(RecordingExecutor {
        service,
        received: received.clone(),
    });
    // 端口交由内核在 bind 时直接分配，避免「先预留再 bind」窗口期内被并行用例抢占导致 `AddrInUse`。
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricSettings {
        node_id: NodeId(node),
        generation: 1,
        cluster_id: crate::support::cluster_id(),
        capabilities: ProcessCapabilities::TASK_EXECUTION,
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        // seeds 非空时配置校验要求 quorum >= 2。
        placement_quorum: if seeds.is_empty() { 1 } else { 2 },
        retire_timeout: Duration::from_secs(3),
        seeds,
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    };
    let fabric = FabricHandle::boot(config, handler)
        .await
        .expect("executor Fabric boot");
    fabric.set_resident_hosting(true);
    let seed = fabric
        .gossip_advertise()
        .expect("executor gossip bound")
        .to_string();
    Executor {
        id: NodeId(node),
        received,
        seed,
        _fabric: fabric,
        manager,
    }
}

fn app_config(seeds: Vec<String>) -> ConfigLoader {
    crate::support::clustered(seeds)
}

/// 等待放置候选集收敛且非 degraded（与 `route()`、`execute_remote()` 读取同一份快照）。
async fn wait_for_hosts(fabric: &FabricHandle, expected: usize) -> Vec<NodeId> {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let hosts = fabric.resident_hosts();
        if !hosts.is_degraded() && hosts.len() == expected {
            return hosts.as_slice().iter().map(|(node, _)| *node).collect();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "placement candidates did not converge on {expected} hosts"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn winner(key: &str, hosts: &[NodeId]) -> NodeId {
    let digest = kxed_runtime::fabric::placement::key_digest(AFFINITY_NAMESPACE, key);
    kxed_runtime::fabric::placement::hrw_winner(digest, hosts)
        .expect("a non-empty candidate set has a winner")
}

fn key_owned_by(target: NodeId, hosts: &[NodeId]) -> String {
    (0..2_000)
        .map(|index| format!("room-{index}"))
        .find(|key| winner(key, hosts) == target)
        .unwrap_or_else(|| panic!("no affinity key hashes to {target:?}"))
}

async fn submit_affine(ctx: &AppCtx, value: u32, key: &str) {
    let affinity =
        TaskAffinity::new(AFFINITY_NAMESPACE, Bytes::from(key.to_owned())).expect("affinity key");
    let output = ctx
        .submit(AffineTask(value))
        .max_result(64)
        .affinity(affinity)
        .await
        .expect("submit accepted")
        .output()
        .await;
    assert_eq!(output, Ok(value + 1), "affine task did not succeed");
}

/// 两个执行节点空载相同，最闲选路会固定选中同一个；两个 key 各自命中其 HRW owner，证明投递目标由亲和判据决定。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_affine_task_runs_on_its_hrw_owner_not_on_the_least_busy_node() {
    let store = storage::new().await;
    let first = start_executor(0xA1, Vec::new(), store.clone()).await;
    let second = start_executor(0xA2, vec![first.seed.clone()], store.clone()).await;

    let app = App::new()
        .config(app_config(vec![first.seed.clone()]))
        .task_store(store)
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let hosts = wait_for_hosts(&fabric, 3).await;

    let first_key = key_owned_by(first.id, &hosts);
    let second_key = key_owned_by(second.id, &hosts);

    submit_affine(app.app(), 1, &first_key).await;
    assert_eq!(first.taken(), 1, "the first owner did not receive its task");
    assert_eq!(second.taken(), 0, "a foreign key reached the second owner");

    submit_affine(app.app(), 2, &second_key).await;
    assert_eq!(
        second.taken(),
        1,
        "the second owner did not receive its task"
    );
    assert_eq!(first.taken(), 1, "a foreign key reached the first owner");

    app.shutdown().await.expect("app shutdown");
    first.shutdown().await;
    second.shutdown().await;
}

/// HRW owner 是本机时框架不跨进程投递：同一批远端候选一直在线，投递计数不动。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_affine_task_owned_by_the_local_node_never_leaves_the_process() {
    let store = storage::new().await;
    let peer = start_executor(0xB1, Vec::new(), store.clone()).await;

    let app = App::new()
        .config(app_config(vec![peer.seed.clone()]))
        .task_store(store)
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let hosts = wait_for_hosts(&fabric, 2).await;
    let local_key = key_owned_by(fabric.local_id(), &hosts);

    submit_affine(app.app(), 3, &local_key).await;

    assert_eq!(
        peer.taken(),
        0,
        "a locally owned affinity key was still sent across the mesh"
    );

    app.shutdown().await.expect("app shutdown");
    peer.shutdown().await;
}
