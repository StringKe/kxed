mod support;

use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, RemoteExecuteError, RemoteExecuteFuture, TaskLookupError, TaskOptions,
    TaskOutcome, TaskRoute, TaskRouteAdapter, TaskService, TaskSettings,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::graph::{ChildBehavior, GraphChild, MapPlan};
use support::EchoTask;

struct ForwardAdapter {
    dest: Arc<TaskService>,
}

impl TaskRouteAdapter for ForwardAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(&self, request: Bytes, _deadline: Duration) -> RemoteExecuteFuture {
        let dest = self.dest.clone();
        Box::pin(async move {
            dest.accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

#[tokio::test]
async fn remote_adapter_keeps_coordinator_on_the_admitter() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<EchoTask>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<EchoTask>().unwrap();
    let handle = source
        .submit(
            EchoTask(vec![9, 8, 7]),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![9, 8, 7])
    );
    assert!(matches!(
        dest.lookup::<EchoTask>(handle.id()),
        Err(TaskLookupError::NotFound)
    ));
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

#[tokio::test]
async fn remote_context_carries_the_coordinator_identity() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<support::IdentityTask>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<support::IdentityTask>().unwrap();
    let key = kxed_task::IdempotencyKey::new("remote-identity").unwrap();
    let options = TaskOptions::new(512)
        .unwrap()
        .with_idempotency_key(key.clone())
        .with_timeout(Duration::from_secs(30))
        .unwrap();
    let handle = source
        .submit(support::IdentityTask, InstanceTrigger::Now, options)
        .await
        .unwrap();
    let id = handle.id();
    let TaskOutcome::Succeeded(observed) = handle.result().await.unwrap().as_ref().clone() else {
        panic!("remote execution must succeed");
    };
    assert_eq!(
        observed.id,
        id.to_string(),
        "远端必须复用 coordinator TaskId"
    );
    assert_eq!(observed.attempt, 0);
    assert_eq!(
        observed.origin,
        kxed_task::TaskOrigin::Instance(InstanceTrigger::Now)
    );
    assert_eq!(observed.idempotency_key.as_deref(), Some(key.as_str()));
    assert!(observed.has_deadline, "context deadline 必须跨 wire 保留");
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

/// 与 `EchoTask` 同 kind、同 identity、不同 VERSION：模拟滚动升级期两侧的
/// schema 分叉。远端必须拒绝而不是让 postcard 按字段顺序错解 payload。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct EchoV2(Vec<u8>);

static V2_RUNS: AtomicUsize = AtomicUsize::new(0);

impl kxed_task::TaskSpec for EchoV2 {
    type Output = Vec<u8>;
    type Error = String;

    const KIND: u16 = 41_002;
    const IDENTITY: &'static str = "test.echo";
    const VERSION: u32 = 2;
    const MODE: kxed_task::TaskMode = kxed_task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl kxed_task::NormalTask for EchoV2 {
    fn run(
        self,
        _context: kxed_task::TaskContext,
    ) -> kxed_task::TaskFuture<'static, Result<Vec<u8>, String>> {
        V2_RUNS.fetch_add(1, Ordering::AcqRel);
        Box::pin(async move { Ok(self.0) })
    }
}

#[tokio::test]
async fn declaration_version_mismatch_is_rejected_and_falls_back_to_local() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<EchoV2>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<EchoTask>().unwrap();
    let handle = source
        .submit(
            EchoTask(vec![4, 5]),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![4, 5])
    );
    assert_eq!(
        V2_RUNS.load(Ordering::Acquire),
        0,
        "VERSION 不匹配时远端 handler 一次也不能运行"
    );
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

struct DeadAdapter {
    error: RemoteExecuteError,
    calls: Arc<AtomicUsize>,
}

impl TaskRouteAdapter for DeadAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(&self, _request: Bytes, _deadline: Duration) -> RemoteExecuteFuture {
        self.calls.fetch_add(1, Ordering::AcqRel);
        let error = self.error;
        Box::pin(async move { Err(error) })
    }
}

#[tokio::test]
async fn a_remote_that_never_ran_the_handler_falls_back_to_local_execution() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(DeadAdapter {
            error: RemoteExecuteError::NotAttempted,
            calls: calls.clone(),
        }),
    )
    .unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(
            EchoTask(vec![1]),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1]),
        "瞬时远端不可用不得把 Task 折成终态"
    );
    assert_eq!(calls.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_indeterminate_remote_result_is_retried_instead_of_being_lost() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(DeadAdapter {
            error: RemoteExecuteError::Indeterminate,
            calls: calls.clone(),
        }),
    )
    .unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let retry = kxed_task::RetryPolicy::fixed(3, Duration::from_millis(1)).unwrap();
    let options = TaskOptions::new(128)
        .unwrap()
        .with_retry(retry)
        .with_idempotency_key(kxed_task::IdempotencyKey::new("indeterminate").unwrap());
    let handle = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options)
        .await
        .unwrap();
    let outcome = handle.result().await.unwrap();
    assert!(
        !matches!(outcome.as_ref(), TaskOutcome::Lost),
        "结果未知的传输失败不是 Lost，实际是 {:?}",
        outcome.as_ref()
    );
    assert_eq!(
        calls.load(Ordering::Acquire),
        3,
        "RetryPolicy 必须参与远端瞬时失败"
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_remote_handler_panic_is_reported_as_a_panic_failure() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<support::PanicTask>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<support::PanicTask>().unwrap();
    let handle = source
        .submit(
            support::PanicTask,
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(kxed_task::TaskFailure::Panic)
    );
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

fn one_child_report() -> kxed_task::MapReport {
    kxed_task::MapReport {
        accepted: 1,
        succeeded: 1,
        failed: 0,
        cancelled: 0,
        deadline_exceeded: 0,
        lost: 0,
        attempts: 1,
    }
}

fn map_plan(value: u8) -> MapPlan {
    MapPlan {
        children: vec![("one".to_owned(), ChildBehavior::Ok(value))],
        seal: true,
        fail_mapper: false,
    }
}

#[tokio::test]
async fn remote_map_child_runs_on_destination() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<GraphChild>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<GraphChild>().unwrap();
    source.register_map::<MapPlan>().unwrap();
    let handle = source
        .submit(
            map_plan(7),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(one_child_report())
    );
    assert!(matches!(
        dest.lookup::<MapPlan>(handle.id()),
        Err(TaskLookupError::NotFound)
    ));
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

#[tokio::test]
async fn a_map_child_whose_remote_never_ran_falls_back_to_local_execution() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(DeadAdapter {
            error: RemoteExecuteError::NotAttempted,
            calls,
        }),
    )
    .unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    let handle = service
        .submit(
            map_plan(1),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(one_child_report())
    );
    service.shutdown().await.unwrap();
}
