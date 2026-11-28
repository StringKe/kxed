//! 同一 OS 进程内的两个 Fabric 节点共享一个 store：App 领取持久任务后按亲和把 `KIND_TASK_EXECUTE`
//! 帧经 Fabric TCP 投给执行节点，handler 在那里以帧携带的提交者作为审计操作者执行。
//! 这里证明的是操作者随帧跨节点传递，不是跨 OS 进程的部署证据。

use bytes::Bytes;
use kxed::app::AppCtxAccess as _;
use kxed::audit::{current_actor, within_actor, Actor};
use kxed::config::ConfigLoader;
use kxed::plugin::PluginManager;
use kxed::resident::{Handles, Resident, ResidentCtx};
use kxed::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
use kxed::task::{AppCtxTasks, NormalTask, TaskAffinity, TaskCtx, TaskOutputError, TaskService};
use kxed::{resident, task, App, AppCtx};
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId,
    ProcessCapabilities, KIND_TASK_EXECUTE,
};
use kxed_runtime::task::{
    RemoteExecuteError, RemoteExecuteFuture, TaskPlugin, TaskRoute, TaskRouteAdapter,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const NAMESPACE: &str = "kxed.tests.actor_room";

type ActorView = (String, Option<String>);
type Seen = (ActorView, ActorView);

fn view(actor: &Actor) -> ActorView {
    (actor.actor_type().to_owned(), actor.id().map(str::to_owned))
}

#[derive(kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
struct WhoRuns(u8);

#[task(max_input = 64, max_result = 1024)]
impl NormalTask for WhoRuns {
    async fn run(self, ctx: &TaskCtx) -> Result<Seen, String> {
        Ok((view(&current_actor()), view(ctx.actor())))
    }
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct RoomCall;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct RoomReply;

struct ActorRoom;

/// 只为让 App 成为放置候选，亲和 key 才能按 HRW 在两个节点之间挑出执行节点。
#[resident(
    name = "kxed.tests.actor_room",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m",
)]
impl Resident for ActorRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(ActorRoom)
    }
}

#[kxed::handles]
impl Handles<RoomCall> for ActorRoom {
    type Reply = RoomReply;

    async fn handle(&mut self, _call: RoomCall, _ctx: &ResidentCtx) -> Result<RoomReply, String> {
        Ok(RoomReply)
    }
}

/// 执行节点不领取任务，只执行 Fabric 投来的帧；回落本机被禁止，成功结果只能来自这里。
struct ReceiverOnly;

impl TaskRouteAdapter for ReceiverOnly {
    fn allows_local_execution(&self) -> bool {
        false
    }

    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Local
    }

    fn execute_remote(
        &self,
        _: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }
}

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
    manager: PluginManager,
}

async fn start_executor(node: u128, store: Arc<SqlTaskStore>) -> Executor {
    let mut manager = PluginManager::new();
    manager
        .register(
            TaskPlugin::new(Default::default())
                .with_storage(store)
                .with_adapter(Arc::new(ReceiverOnly)),
        )
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    let received = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(RecordingExecutor {
        service: service.as_ref().clone(),
        received: received.clone(),
    });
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
        placement_quorum: 1,
        retire_timeout: Duration::from_secs(3),
        seeds: Vec::new(),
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

fn app_config(seed: String) -> ConfigLoader {
    crate::support::clustered(vec![seed])
}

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

fn key_owned_by(target: NodeId, hosts: &[NodeId]) -> String {
    (0..2_000)
        .map(|index| format!("room-{index}"))
        .find(|key| {
            let digest = kxed_runtime::fabric::placement::key_digest(NAMESPACE, key);
            kxed_runtime::fabric::placement::hrw_winner(digest, hosts) == Some(target)
        })
        .unwrap_or_else(|| panic!("no affinity key hashes to {target:?}"))
}

async fn run_affine(ctx: &AppCtx, key: String) -> Result<Seen, TaskOutputError<String>> {
    let affinity = TaskAffinity::new(NAMESPACE, Bytes::from(key)).expect("affinity key");
    ctx.submit(WhoRuns(0))
        .max_result(1_024)
        .affinity(affinity)
        .await
        .expect("submit accepted")
        .output()
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_executed_on_another_fabric_node_runs_as_its_submitter() {
    let store = Arc::new(
        SqlTaskStore::connect(&SqlTaskStoreConfig::default().with_url("sqlite::memory:"))
            .await
            .unwrap(),
    );
    let executor = start_executor(0xC1, store.clone()).await;
    let app = App::new()
        .config(app_config(executor.seed.clone()))
        .task_store(store)
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let hosts = wait_for_hosts(&fabric, 2).await;
    let key = key_owned_by(executor.id, &hosts);
    let submitter = Actor::new("admin", "42").unwrap();

    let output = within_actor(submitter.clone(), run_affine(app.app(), key)).await;

    assert_eq!(output, Ok((view(&submitter), view(&submitter))));
    assert_eq!(
        executor.received.load(Ordering::Acquire),
        1,
        "the task frame did not reach the executor node"
    );
    app.shutdown().await.expect("app shutdown");
    let mut manager = executor.manager;
    manager.shutdown().await.unwrap();
}
