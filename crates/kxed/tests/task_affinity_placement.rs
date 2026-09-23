//! 亲和 Task 必须真的落到 HRW 算出的那个进程。两个真实 Fabric 执行节点负载
//! 完全相同，最闲选路只会一直选中同一个；两个不同的 affinity key 分别落到两个
//! 不同的节点，只有按 HRW 目标投递才可能成立。

use bytes::Bytes;
use kxed::{
    resident, task, App, ConfigLoader, NormalTask, Resident, ResidentCtx, ResidentFuture,
    RuntimeConfig, TaskAffinity, TaskContext, TaskFuture, TaskOptions, TaskOutcome, TaskService,
};
use kxed_fabric::{
    AskHandlerError, Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeCapabilities,
    NodeId, KIND_TASK_EXECUTE,
};
use kxed_task::TaskSettings;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const AFFINITY_NAMESPACE: &str = "kxed.tests.affine_room";

#[path = "task_affinity_placement/storage.rs"]
mod storage;

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 64111
)]
struct AffineTask(u32);

impl NormalTask for AffineTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0 + 1) })
    }
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct RoomCall;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct RoomReply;

struct AffineRoom;

/// 只为让 App 成为放置候选：`ResidentPlugin` 没有任何 declaration 时不发布
/// `resident_hosting`，本机就不会出现在 `resident_hosts()` 里。
#[resident(
    namespace = "kxed.tests.affine_room",
    call = RoomCall,
    reply = RoomReply,
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m",
    version = 1,
)]
impl Resident for AffineRoom {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(AffineRoom) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: RoomCall,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<RoomReply, String>> {
        Box::pin(async { Ok(RoomReply) })
    }
}

/// 记录本节点收到的 `KIND_TASK_EXECUTE` 帧数，再交给本节点自己的
/// `TaskService` 真正执行——计数就是「这次投递打到了哪个进程」的直接证据。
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
    store: Arc<kxed::task_storage::SqlTaskStore>,
) -> Executor {
    let received = Arc::new(AtomicUsize::new(0));
    let (manager, service) = storage::receiver(store).await;
    let handler = Arc::new(RecordingExecutor {
        service,
        received: received.clone(),
    });
    // 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，
    // 并行用例可能抢到同一个号，boot 随机以 AddrInUse 失败。
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricConfig {
        node_id: NodeId(node),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: NodeCapabilities::TASK_EXECUTION,
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        // seeds 非空的进程 quorum 必须 >= 2，否则被隔离的节点会继续自认 owner；
        // 执行节点自己不做放置，这里只是让配置成立。
        placement_quorum: if seeds.is_empty() { 1 } else { 2 },
        retire_deadline: Duration::from_secs(3),
        seeds,
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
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

fn app_config(seeds: Vec<String>) -> RuntimeConfig {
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
        .with_override("fabric.seeds", seeds)
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

/// 放置候选集稳定且非 degraded 才谈得上亲和：这与 `route()`、`execute_remote()`
/// 读的是同一个快照，收敛后三处必然一致。
async fn wait_for_hosts(fabric: &FabricHandle, expected: usize) -> Vec<NodeId> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let hosts = fabric.resident_hosts();
        if !hosts.degraded() && hosts.len() == expected {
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
    let digest = kxed_fabric::placement::key_digest(AFFINITY_NAMESPACE, key);
    kxed_fabric::placement::hrw_winner(digest, hosts)
        .expect("a non-empty candidate set has a winner")
}

fn key_owned_by(target: NodeId, hosts: &[NodeId]) -> String {
    (0..2_000)
        .map(|index| format!("room-{index}"))
        .find(|key| winner(key, hosts) == target)
        .unwrap_or_else(|| panic!("no affinity key hashes to {target:?}"))
}

async fn submit_affine(service: &TaskService, value: u32, key: &str) {
    let affinity =
        TaskAffinity::new(AFFINITY_NAMESPACE, Bytes::from(key.to_owned())).expect("affinity key");
    let handle = AffineTask(value)
        .submit(
            service,
            TaskOptions::new(64).unwrap().with_affinity(affinity),
        )
        .await
        .expect("submit accepted");
    let outcome = handle.result().await.expect("result available");
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Succeeded(value + 1),
        "affine task did not succeed: {outcome:?}"
    );
}

/// 两个执行节点空载相同，最闲选路会稳定选中同一个；两个 key 各自落到自己的
/// HRW owner，证明投递目标来自亲和判据而不是负载快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_affine_task_runs_on_its_hrw_owner_not_on_the_least_busy_node() {
    let store = storage::new().await;
    let first = start_executor(0xA1, Vec::new(), store.clone()).await;
    let second = start_executor(0xA2, vec![first.seed.clone()], store.clone()).await;

    let app = App::new()
        .runtime_config(app_config(vec![first.seed.clone()]))
        .task_store(store)
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let hosts = wait_for_hosts(&fabric, 3).await;

    let first_key = key_owned_by(first.id, &hosts);
    let second_key = key_owned_by(second.id, &hosts);

    let service = app.state::<TaskService>().expect("TaskService state");
    submit_affine(&service, 1, &first_key).await;
    assert_eq!(first.taken(), 1, "the first owner did not receive its task");
    assert_eq!(second.taken(), 0, "a foreign key reached the second owner");

    submit_affine(&service, 2, &second_key).await;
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
        .runtime_config(app_config(vec![peer.seed.clone()]))
        .task_store(store)
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let hosts = wait_for_hosts(&fabric, 2).await;
    let local_key = key_owned_by(fabric.local_id(), &hosts);

    let service = app.state::<TaskService>().expect("TaskService state");
    submit_affine(&service, 3, &local_key).await;

    assert_eq!(
        peer.taken(),
        0,
        "a locally owned affinity key was still sent across the mesh"
    );

    app.shutdown().await.expect("app shutdown");
    peer.shutdown().await;
}
