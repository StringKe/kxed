//! `FabricTaskAdapter` 的 route() 与 execute_remote() 必须同源判定，否则会把任务
//! 静默判成 `TaskStatus::Lost`；用真实 Fabric 集群（真实 gossip 收敛、真实 ask RPC）
//! 黑盒验证：存在合格远端时 execute_remote 必须成功，不返回 NoExecutor。

use bytes::Bytes;
use kxed::{
    task, App, ConfigLoader, NormalTask, RuntimeConfig, TaskContext, TaskFailure, TaskFuture,
    TaskOptions, TaskOutcome, TaskService,
};
use kxed_fabric::{
    AskHandlerError, Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeCapabilities, NodeId,
};
use kxed_task::TaskSettings;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 64101
)]
struct RemoteRouteTask(u32);

impl NormalTask for RemoteRouteTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0 + 1) })
    }
}

/// 只转发 `KIND_TASK_EXECUTE`，把 payload 原样交给真实的 `TaskService`
/// 执行——这就是 `FabricTaskAdapter::execute_remote` 在远端真正落地的地方。
struct RemoteExecutorHandler {
    service: TaskService,
}

impl MailboxHandler for RemoteExecutorHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        let service = self.service.clone();
        Box::pin(async move {
            service
                .accept_remote_execution(envelope.payload)
                .await
                .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    }
}

fn unique_node_id() -> NodeId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NodeId(u128::from(NEXT.fetch_add(1, Ordering::Relaxed)))
}

fn executor_fabric_config(seeds: Vec<String>) -> FabricConfig {
    // 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，
    // 并行用例可能抢到同一个号，boot 随机以 AddrInUse 失败。
    let cluster_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let gossip_addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    FabricConfig {
        node_id: unique_node_id(),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: NodeCapabilities::TASK_EXECUTION,
        cluster_bind: cluster_addr,
        gossip_bind: gossip_addr,
        cluster_advertise: cluster_addr,
        gossip_advertise: gossip_addr,
        // seeds 非空的进程 quorum 必须 >= 2，否则被隔离的节点会继续自认 owner；
        // 这两个用例只验证 Task 选路，不依赖 placement quorum。
        placement_quorum: if seeds.is_empty() { 1 } else { 2 },
        retire_deadline: std::time::Duration::from_secs(3),
        seeds,
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    }
}

/// `kxed::App` 进程内只允许一个存活实例（`APP_SLOT` 单进程约束），所以“远端执行
/// 节点”不能再起一个 `App`，改用 `FabricHandle::boot` 直接建真实 Fabric 节点，
/// 配一个转发到 `TaskService::accept_remote_execution` 的 `MailboxHandler`。
async fn start_remote_executor(seeds: Vec<String>) -> (FabricHandle, String) {
    let service = TaskService::new(TaskSettings::default()).expect("remote TaskService");
    let handler = Arc::new(RemoteExecutorHandler { service });
    let config = executor_fabric_config(seeds);
    let fabric = FabricHandle::boot(config, handler)
        .await
        .expect("remote executor Fabric boot");
    let seed = fabric
        .gossip_advertise()
        .expect("remote executor gossip bound")
        .to_string();
    (fabric, seed)
}

fn scheduler_config(seeds: &[String]) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap()
        // 本机不具备 Task 执行能力，逼迫每次 route() 都判 Remote。
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    if !seeds.is_empty() {
        loader = loader
            .with_override("fabric.seeds", seeds.to_vec())
            .unwrap()
            .with_override("fabric.placement.quorum", 2)
            .unwrap();
    }
    let repository = loader.load().unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

async fn start_scheduler(seeds: &[String]) -> kxed::Running {
    App::new()
        .runtime_config(scheduler_config(seeds))
        .start()
        .await
        .expect("scheduler node start")
}

/// 轮询等待 `fabric` 的活体负载快照里出现至少 `min_remote` 个合格执行节点；
/// 这与 route()/execute_remote() 读取的是同一个数据源，收敛后两者必然一致。
async fn wait_for_eligible_remotes(fabric: &FabricHandle, min_remote: usize, timeout: Duration) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if fabric.eligible_task_loads().len() >= min_remote {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("Fabric cluster did not converge on {min_remote} eligible remote executor(s) in time");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn submit_and_expect_success(service: &TaskService, value: u32) {
    let handle = RemoteRouteTask(value)
        .submit(service, TaskOptions::new(64).unwrap())
        .await
        .expect("submit accepted");
    let outcome = handle.result().await.expect("result available");
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Succeeded(value + 1),
        "task {value} did not succeed: {outcome:?}"
    );
}

/// 存在合格远端节点时，execute_remote 不应该返回 NoExecutor：scheduler 节点关闭
/// 本机 Task 执行能力，逼迫每次 route() 都判 Remote，唯一候选就是远端执行节点。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn execute_remote_succeeds_when_an_eligible_remote_executor_exists() {
    let (_executor_fabric, seed) = start_remote_executor(Vec::new()).await;

    let scheduler = start_scheduler(&[seed]).await;
    let scheduler_fabric = scheduler
        .state::<FabricHandle>()
        .expect("FabricHandle state");
    wait_for_eligible_remotes(&scheduler_fabric, 1, Duration::from_secs(10)).await;

    let service = scheduler.state::<TaskService>().expect("TaskService state");
    for value in 0..20u32 {
        submit_and_expect_success(&service, value).await;
    }

    scheduler.shutdown().await.expect("scheduler shutdown");
}

/// route() 的“判 Remote”与 execute_remote 的“选目标”必须同源：两个执行节点
/// 制造真实的负载差异，并发压出大量 route() 决策，一次 NoExecutor / Lost 都
/// 不能出现——否则说明两处读到了不一致的快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn route_decision_and_execute_remote_target_stay_consistent_under_load() {
    let (_executor_one, seed) = start_remote_executor(Vec::new()).await;
    let (_executor_two, _seed_two) = start_remote_executor(vec![seed.clone()]).await;

    let scheduler = start_scheduler(&[seed]).await;
    let scheduler_fabric = scheduler
        .state::<FabricHandle>()
        .expect("FabricHandle state");
    wait_for_eligible_remotes(&scheduler_fabric, 2, Duration::from_secs(10)).await;

    let service = scheduler.state::<TaskService>().expect("TaskService state");
    let submissions = (0..60u32).map(|value| submit_and_expect_success(&service, value));
    futures_util::future::join_all(submissions).await;

    scheduler.shutdown().await.expect("scheduler shutdown");
}

static SCHEDULING_ONLY_RAN_LOCALLY: AtomicBool = AtomicBool::new(false);

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 64102
)]
struct SchedulingOnlyTask(u32);

impl NormalTask for SchedulingOnlyTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        SCHEDULING_ONLY_RAN_LOCALLY.store(true, Ordering::Release);
        Box::pin(async move { Ok(self.0) })
    }
}

/// `tasks.execution.enabled = false` 是进程能力声明而不是负载偏好：没有可达的 execution
/// peer 时框架必须落成终态 NoExecutor，绝不能在这个进程上偷偷跑一次业务 handler。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduling_only_process_never_executes_a_normal_task_locally() {
    let scheduler = start_scheduler(&[]).await;
    let service = scheduler.state::<TaskService>().expect("TaskService state");

    let handle = SchedulingOnlyTask(7)
        .submit(&service, TaskOptions::new(64).unwrap())
        .await
        .expect("submit accepted");
    let outcome = handle.result().await.expect("result available");

    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Failed(TaskFailure::NoExecutor),
        "unexpected outcome: {outcome:?}"
    );
    assert!(!SCHEDULING_ONLY_RAN_LOCALLY.load(Ordering::Acquire));

    scheduler.shutdown().await.expect("scheduler shutdown");
}
