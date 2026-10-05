//! 共享存储让后加入的执行实例直接领取提交进程登记的任务。

use bytes::Bytes;
use kxed::task_storage::{SqlTaskStore, SqlTaskStoreConfig};
use kxed::{
    task, App, ConfigLoader, InstanceTrigger, NormalTask, RuntimeConfig, TaskContext, TaskOptions,
    TaskOutcome, TaskService, TaskStatus,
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
    async fn run(self, _: TaskContext) -> Result<Self::Output, Self::Error> {
        Ok(self.0 + 1)
    }
}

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
async fn start_remote_executor(
    seeds: Vec<String>,
    store: Arc<SqlTaskStore>,
) -> (FabricHandle, String, TaskService) {
    let service = TaskService::with_storage(TaskSettings::default(), Default::default(), store)
        .await
        .expect("remote TaskService");
    let handler = Arc::new(RemoteExecutorHandler {
        service: service.clone(),
    });
    let config = executor_fabric_config(seeds);
    let fabric = FabricHandle::boot(config, handler)
        .await
        .expect("remote executor Fabric boot");
    let seed = fabric
        .gossip_advertise()
        .expect("remote executor gossip bound")
        .to_string();
    (fabric, seed, service)
}

async fn task_store() -> Arc<SqlTaskStore> {
    let config = SqlTaskStoreConfig {
        url: "sqlite::memory:".to_owned().into(),
        ..Default::default()
    };
    Arc::new(SqlTaskStore::connect(&config).await.unwrap())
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
        // 提交节点只写持久队列，业务 handler 由执行实例领取。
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

async fn start_scheduler(seeds: &[String], store: Arc<SqlTaskStore>) -> kxed::Running {
    App::new()
        .runtime_config(scheduler_config(seeds))
        .task_store(store)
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

/// 读取失败不产生 Task outcome。单次读取超时返回的 `Unavailable` 与等连接超时的 `Overloaded` 按合同重读，持续失败由调用方的总时限暴露。
async fn settled<T: kxed_task::TaskSpec>(
    handle: &kxed_task::TaskHandle<T>,
) -> kxed_task::TaskResult<T> {
    use kxed_task::storage::TaskStoreError;
    loop {
        match handle.result().await {
            Err(kxed_task::ResultReadError::Storage(
                TaskStoreError::Unavailable | TaskStoreError::Overloaded,
            )) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            result => return result,
        }
    }
}

async fn submit_and_expect_success(service: &TaskService, value: u32) {
    let handle = service
        .submit(
            RemoteRouteTask(value),
            InstanceTrigger::Now,
            TaskOptions::new(64).unwrap(),
        )
        .await
        .expect("submit accepted");
    let outcome = tokio::time::timeout(Duration::from_secs(10), settled(&handle))
        .await
        .unwrap()
        .expect("result available");
    assert_eq!(
        outcome.as_ref(),
        &TaskOutcome::Succeeded(value + 1),
        "task {value} did not succeed: {outcome:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_execution_instance_claims_a_producers_persistent_tasks() {
    let store = task_store().await;
    let (_executor_fabric, seed, executor) = start_remote_executor(Vec::new(), store.clone()).await;

    let scheduler = start_scheduler(&[seed], store).await;
    let scheduler_fabric = scheduler
        .state::<FabricHandle>()
        .expect("FabricHandle state");
    wait_for_eligible_remotes(&scheduler_fabric, 1, Duration::from_secs(10)).await;

    let service = scheduler.state::<TaskService>().expect("TaskService state");
    for value in 0..20u32 {
        submit_and_expect_success(&service, value).await;
    }

    scheduler.shutdown().await.expect("scheduler shutdown");
    executor.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_storage_preserves_results_with_multiple_execution_instances() {
    let store = task_store().await;
    let (_executor_one, seed, first) = start_remote_executor(Vec::new(), store.clone()).await;
    let (_executor_two, _seed_two, second) =
        start_remote_executor(vec![seed.clone()], store.clone()).await;

    let scheduler = start_scheduler(&[seed], store).await;
    let scheduler_fabric = scheduler
        .state::<FabricHandle>()
        .expect("FabricHandle state");
    wait_for_eligible_remotes(&scheduler_fabric, 2, Duration::from_secs(10)).await;

    let service = scheduler.state::<TaskService>().expect("TaskService state");
    let submissions = (0..60u32).map(|value| submit_and_expect_success(&service, value));
    futures_util::future::join_all(submissions).await;

    scheduler.shutdown().await.expect("scheduler shutdown");
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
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
    async fn run(self, _: TaskContext) -> Result<Self::Output, Self::Error> {
        SCHEDULING_ONLY_RAN_LOCALLY.store(true, Ordering::Release);
        Ok(self.0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_work_waits_for_an_executor_without_running_on_the_producer() {
    let store = task_store().await;
    let scheduler = start_scheduler(&[], store.clone()).await;
    let service = scheduler.state::<TaskService>().expect("TaskService state");

    let handle = service
        .submit(
            SchedulingOnlyTask(7),
            InstanceTrigger::Now,
            TaskOptions::new(64).unwrap(),
        )
        .await
        .expect("submit accepted");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(handle.status().await.unwrap(), TaskStatus::Queued);
    assert!(!SCHEDULING_ONLY_RAN_LOCALLY.load(Ordering::Acquire));

    let (_fabric, _seed, executor) = start_remote_executor(Vec::new(), store).await;
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(7));

    scheduler.shutdown().await.expect("scheduler shutdown");
    executor.shutdown().await.unwrap();
}
