use crate::support;

use bytes::Bytes;
use kxed_task::{
    IdempotencyKey, InstanceTrigger, NormalTask, RemoteExecuteError, RemoteExecuteFuture,
    RemoteExecuteReply, RemoteRejection, RetryPolicy, RetryableFailure, TaskAffinity, TaskContext,
    TaskFailure, TaskFuture, TaskMode, TaskOptions, TaskOptionsError, TaskOutcome, TaskRoute,
    TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::adapters::{DeadAdapter, ForwardAdapter};
use support::EchoTask;

static RUNS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

fn runs(error: &str) -> usize {
    RUNS.lock()
        .unwrap()
        .as_ref()
        .and_then(|runs| runs.get(error).copied())
        .unwrap_or(0)
}

/// 每次运行都以 `error` 失败；以 `invalid` 开头的错误由 `is_retryable` 标成永久。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Verdict(String);

impl TaskSpec for Verdict {
    type Output = ();
    type Error = String;
    const KIND: u16 = 41_310;
    const IDENTITY: &'static str = "test.retry-verdict";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Verdict {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            *RUNS
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .entry(self.0.clone())
                .or_default() += 1;
            Err(self.0)
        })
    }

    fn is_retryable(error: &String) -> bool {
        !error.starts_with("invalid")
    }
}

fn business(attempts: u32, key: &str) -> TaskOptions {
    let retry = RetryPolicy::fixed(attempts, Duration::ZERO)
        .unwrap()
        .with_retryable_failures(&[RetryableFailure::Business])
        .unwrap();
    TaskOptions::default()
        .with_retry(retry)
        .with_idempotency_key(IdempotencyKey::new(key).unwrap())
}

fn counter(metrics: &str, series: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' '))
        .unwrap_or_else(|| panic!("missing {series}"))
        .parse()
        .unwrap()
}

/// 亲和目标前几次以 `Busy` 拒收，之后转交给目标进程执行。
struct BusyThenForward {
    dest: Arc<TaskService>,
    busy: AtomicUsize,
}

impl TaskRouteAdapter for BusyThenForward {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Affine
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let busy = self
            .busy
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        let dest = self.dest.clone();
        Box::pin(async move {
            if busy {
                let rejected = RemoteExecuteReply::Rejected(RemoteRejection::Busy);
                return Ok(Bytes::from(postcard::to_allocvec(&rejected).unwrap()));
            }
            dest.accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

#[tokio::test]
async fn a_rejected_affine_attempt_is_retried_by_default_until_the_target_recovers() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<EchoTask>().unwrap();
    let adapter = Arc::new(BusyThenForward {
        dest: dest.clone(),
        busy: AtomicUsize::new(1),
    });
    let service = TaskService::with_adapter(TaskSettings::default(), adapter).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let options = TaskOptions::default()
        .with_retry(RetryPolicy::fixed(3, Duration::ZERO).unwrap())
        .with_affinity(TaskAffinity::new("kxed.room", b"room-9".to_vec()).unwrap());
    let handle = service
        .submit(EchoTask(vec![9]), InstanceTrigger::Now, options)
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![9])
    );
    let metrics = service.render_metrics();
    assert_eq!(
        counter(
            &metrics,
            "kxed_task_attempt_total{outcome=\"not_executed\"}"
        ),
        1
    );
    service.shutdown().await.unwrap();
    dest.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unknown_remote_outcome_is_retried_only_when_selected() {
    let calls = Arc::new(AtomicUsize::new(0));
    let adapter = Arc::new(DeadAdapter {
        error: RemoteExecuteError::Indeterminate,
        calls: calls.clone(),
    });
    let service = TaskService::with_adapter(TaskSettings::default(), adapter).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let default_retry =
        TaskOptions::default().with_retry(RetryPolicy::fixed(3, Duration::ZERO).unwrap());
    let handle = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, default_retry)
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Indeterminate { attempt: 0 })
    );
    assert_eq!(calls.load(Ordering::Acquire), 1);

    let selected = RetryPolicy::fixed(3, Duration::ZERO)
        .unwrap()
        .with_retryable_failures(&[RetryableFailure::Indeterminate])
        .unwrap();
    let unkeyed = TaskOptions::default().with_retry(selected);
    assert_eq!(
        unkeyed.validate(),
        Err(TaskOptionsError::RetryRequiresIdempotency)
    );
    let keyed = unkeyed.with_idempotency_key(IdempotencyKey::new("unknown-outcome").unwrap());
    let handle = service
        .submit(EchoTask(vec![2]), InstanceTrigger::Now, keyed)
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Indeterminate { attempt: 2 })
    );
    assert_eq!(calls.load(Ordering::Acquire), 4);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_permanent_business_error_runs_once_and_keeps_its_variant() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Verdict>().unwrap();
    let handle = service
        .submit(
            Verdict("invalid-local".into()),
            InstanceTrigger::Now,
            business(5, "permanent-local"),
        )
        .await
        .unwrap();
    let outcome = handle.result().await.unwrap();
    let TaskOutcome::Failed(failure) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!(failure, &TaskFailure::Business("invalid-local".to_owned()));
    assert_eq!(
        failure.business_error().map(String::as_str),
        Some("invalid-local")
    );
    assert_eq!(runs("invalid-local"), 1);

    let handle = service
        .submit(
            Verdict("again-local".into()),
            InstanceTrigger::Now,
            business(5, "exhausted-local"),
        )
        .await
        .unwrap();
    let outcome = handle.result().await.unwrap();
    let TaskOutcome::Failed(failure) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        failure,
        &TaskFailure::RetryExhausted {
            attempts: 5,
            last: "again-local".to_owned()
        }
    );
    assert_eq!(
        failure.business_error().map(String::as_str),
        Some("again-local")
    );
    assert_eq!(runs("again-local"), 5);
    service.shutdown().await.unwrap();
}

/// 远端回来的业务错误由 coordinator 按本地同 kind 的声明判定，wire 不带永久标记。
#[tokio::test]
async fn a_permanent_business_error_from_a_remote_attempt_runs_once() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<Verdict>().unwrap();
    let service = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    service.register_normal::<Verdict>().unwrap();
    let handle = service
        .submit(
            Verdict("invalid-remote".into()),
            InstanceTrigger::Now,
            business(5, "permanent-remote"),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Business("invalid-remote".to_owned()))
    );
    assert_eq!(runs("invalid-remote"), 1);
    service.shutdown().await.unwrap();
    dest.shutdown().await.unwrap();
}
