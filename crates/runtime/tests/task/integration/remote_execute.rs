use crate::support;

use kxed_runtime::task::{
    InstanceTrigger, RemoteExecuteError, TaskLookupError, TaskOutcome, TaskService, TaskSettings,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::adapters::{DeadAdapter, ForwardAdapter};
use support::graph::{ChildBehavior, GraphChild, MapPlan};
use support::EchoTask;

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
        .submit(EchoTask(vec![9, 8, 7]))
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![9, 8, 7])
    );
    assert!(matches!(
        dest.lookup_task::<EchoTask>(handle.id()).await,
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
    let key = kxed_runtime::task::IdempotencyKey::new("remote-identity").unwrap();
    let handle = source
        .submit(support::IdentityTask)
        .max_result(512)
        .key(key.as_str())
        .timeout(Duration::from_secs(30))
        .await
        .unwrap();
    let id = handle.id();
    let TaskOutcome::Succeeded(observed) = handle.outcome().await.unwrap().as_ref().clone() else {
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
        kxed_runtime::task::TaskOrigin::Instance(InstanceTrigger::Now)
    );
    assert_eq!(observed.idempotency_key.as_deref(), Some(key.as_str()));
    assert!(observed.has_deadline, "context deadline 必须跨 wire 保留");
    assert!(observed.app_deadline, "远端 AppCtx 同样带 deadline");
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

/// 只依赖 kxed-core 的出站 plugin 经 `AppCtx::deadline()` 读 Task 的期限；没设期限的 Task 没有。
#[tokio::test]
async fn the_task_deadline_reaches_its_app_context() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<support::IdentityTask>().unwrap();
    let mut seen = Vec::new();
    for timeout in [Some(Duration::from_secs(30)), None] {
        let submit = service.submit(support::IdentityTask).max_result(512);
        let handle = match timeout {
            Some(timeout) => submit.timeout(timeout).await,
            None => submit.await,
        }
        .unwrap();
        let TaskOutcome::Succeeded(observed) = handle.outcome().await.unwrap().as_ref().clone()
        else {
            panic!("local execution must succeed");
        };
        seen.push((observed.has_deadline, observed.app_deadline));
    }
    assert_eq!(seen, [(true, true), (false, false)]);
    service.shutdown().await.unwrap();
}

/// 与 `EchoTask` 同 `KEY` 与 `NAME` 但 `VERSION` 不同：远端拒绝执行并回落本机，避免按错误版本解码负载。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct EchoV2(Vec<u8>);

static V2_RUNS: AtomicUsize = AtomicUsize::new(0);

impl kxed_runtime::task::TaskSpec for EchoV2 {
    type Output = Vec<u8>;
    type Error = String;

    const KEY: u64 = 41_002;
    const NAME: &'static str = "test.echo";
    const VERSION: u32 = 2;
    const MODE: kxed_runtime::task::TaskMode = kxed_runtime::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl kxed_runtime::task::NormalTask for EchoV2 {
    async fn run(self, _context: &kxed_runtime::task::TaskCtx) -> Result<Vec<u8>, String> {
        V2_RUNS.fetch_add(1, Ordering::AcqRel);
        Ok(self.0)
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
        .submit(EchoTask(vec![4, 5]))
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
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
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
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
    let retry = kxed_runtime::task::RetryPolicy::fixed(3, Duration::from_millis(1)).idempotent();
    let handle = service
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .retry(retry)
        .key("indeterminate")
        .await
        .unwrap();
    let outcome = handle.outcome().await.unwrap();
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
        .submit(support::PanicTask)
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(kxed_runtime::task::TaskFailure::Panic)
    );
    let metric = "kxed_task_panic_total{phase=\"normal\"}";
    assert_eq!(
        support::metrics::gauge(&source.render_metrics(), metric),
        Some(1)
    );
    assert_eq!(
        support::metrics::gauge(&dest.render_metrics(), metric),
        Some(0)
    );
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

fn one_child_report() -> kxed_runtime::task::MapReport {
    kxed_runtime::task::MapReport {
        accepted: 1,
        succeeded: 1,
        failed: 0,
        failed_business: 0,
        failed_transport: 0,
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
    let handle = source.submit(map_plan(7)).max_result(512).await.unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(one_child_report())
    );
    assert!(matches!(
        dest.lookup_task::<MapPlan>(handle.id()).await,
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
    let handle = service.submit(map_plan(1)).max_result(512).await.unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(one_child_report())
    );
    service.shutdown().await.unwrap();
}
