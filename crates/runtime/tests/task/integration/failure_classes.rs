use crate::support;

use bytes::Bytes;
use kxed_core::{CallFailure, FailureClass};
use kxed_runtime::task::{
    NormalTask, RemoteExecuteError, RemoteExecuteFuture, RemoteExecuteReply, RemoteRejection,
    RetryPolicy, TaskAffinity, TaskCtx, TaskFailure, TaskMode, TaskOutcome, TaskRoute,
    TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::adapters::{DeadAdapter, ForwardAdapter};
use support::{EchoTask, FlakyTask, PanicTask};

static RUNS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

fn runs(error: &str) -> usize {
    RUNS.lock()
        .unwrap()
        .as_ref()
        .and_then(|runs| runs.get(error).copied())
        .unwrap_or(0)
}

/// 以 `invalid` 开头的错误结局已定，其余结果未知。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct VerdictError(String);

impl std::fmt::Display for VerdictError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for VerdictError {}

impl CallFailure for VerdictError {
    fn code(&self) -> &'static str {
        "verdict"
    }

    fn class(&self) -> FailureClass {
        if self.0.starts_with("invalid") {
            FailureClass::Settled
        } else {
            FailureClass::Indeterminate
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Verdict(String);

impl TaskSpec for Verdict {
    type Output = ();
    type Error = VerdictError;
    const KEY: u64 = 41_310;
    const NAME: &'static str = "test.retry-verdict";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;

    fn call_failure(error: &VerdictError) -> Option<&(dyn CallFailure + 'static)> {
        Some(error)
    }
}

impl NormalTask for Verdict {
    async fn run(self, _context: &TaskCtx) -> Result<(), VerdictError> {
        *RUNS
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .entry(self.0.clone())
            .or_default() += 1;
        Err(VerdictError(self.0))
    }
}

fn idempotent(attempts: u32) -> RetryPolicy {
    RetryPolicy::fixed(attempts, Duration::ZERO).idempotent()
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
        let mut left = self.busy.load(Ordering::Acquire);
        let busy = loop {
            let Some(next) = left.checked_sub(1) else {
                break false;
            };
            match self
                .busy
                .compare_exchange_weak(left, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break true,
                Err(observed) => left = observed,
            }
        };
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
    let handle = service
        .submit(EchoTask(vec![9]))
        .retry(RetryPolicy::fixed(3, Duration::ZERO))
        .affinity(TaskAffinity::new("kxed.room", b"room-9".to_vec()).unwrap())
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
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

/// 结果未知只在 idempotent 档重试，且不需要幂等键：重试发生在同一条记录内。
#[tokio::test]
async fn an_unknown_remote_outcome_is_retried_only_in_the_idempotent_tier() {
    let calls = Arc::new(AtomicUsize::new(0));
    let adapter = Arc::new(DeadAdapter {
        error: RemoteExecuteError::Indeterminate,
        calls: calls.clone(),
    });
    let service = TaskService::with_adapter(TaskSettings::default(), adapter).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(EchoTask(vec![1]))
        .retry(RetryPolicy::fixed(3, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Indeterminate { attempt: 0 })
    );
    assert_eq!(calls.load(Ordering::Acquire), 1);

    let handle = service
        .submit(EchoTask(vec![2]))
        .retry(idempotent(3))
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Indeterminate { attempt: 2 })
    );
    assert_eq!(calls.load(Ordering::Acquire), 4);
    service.shutdown().await.unwrap();
}

/// 没有实现 `CallFailure` 的错误按结果未知处理：普通档不重试，idempotent 档重试。
#[tokio::test]
async fn an_unclassified_business_error_is_retried_only_in_the_idempotent_tier() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<FlakyTask>().unwrap();
    let fixed = service
        .submit(FlakyTask { fail_before: 1 })
        .retry(RetryPolicy::fixed(3, Duration::ZERO))
        .await
        .unwrap();
    assert_eq!(
        fixed.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Business("attempt 0".to_owned()))
    );
    let retried = service
        .submit(FlakyTask { fail_before: 1 })
        .retry(idempotent(3))
        .await
        .unwrap();
    assert_eq!(
        retried.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1)
    );
    service.shutdown().await.unwrap();
}

/// panic 后 handler 可能已产生副作用：普通档以 `Panic` 收尾，idempotent 档重试到次数用尽。
#[tokio::test]
async fn a_panic_is_retried_only_in_the_idempotent_tier() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<PanicTask>().unwrap();
    for retry in [RetryPolicy::fixed(3, Duration::ZERO), idempotent(3)] {
        let handle = service.submit(PanicTask).retry(retry).await.unwrap();
        assert_eq!(
            handle.outcome().await.unwrap().as_ref(),
            &TaskOutcome::Failed(TaskFailure::Panic)
        );
    }
    let metrics = service.render_metrics();
    assert_eq!(
        counter(&metrics, "kxed_task_attempt_total{outcome=\"panic\"}"),
        4
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_settled_business_error_runs_once_and_keeps_its_variant() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Verdict>().unwrap();
    let handle = service
        .submit(Verdict("invalid-local".into()))
        .retry(idempotent(5))
        .await
        .unwrap();
    let outcome = handle.outcome().await.unwrap();
    let TaskOutcome::Failed(failure) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    let invalid = VerdictError("invalid-local".to_owned());
    assert_eq!(failure, &TaskFailure::Business(invalid.clone()));
    assert_eq!(failure.business_error(), Some(&invalid));
    assert_eq!(runs("invalid-local"), 1);

    let handle = service
        .submit(Verdict("again-local".into()))
        .retry(idempotent(5))
        .await
        .unwrap();
    let outcome = handle.outcome().await.unwrap();
    let TaskOutcome::Failed(failure) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    let again = VerdictError("again-local".to_owned());
    assert_eq!(
        failure,
        &TaskFailure::RetryExhausted {
            attempts: 5,
            last: again.clone()
        }
    );
    assert_eq!(failure.business_error(), Some(&again));
    assert_eq!(runs("again-local"), 5);
    service.shutdown().await.unwrap();
}

/// 远端回来的业务错误由 coordinator 按本地同 kind 的声明分类，wire 不带分类。
#[tokio::test]
async fn a_settled_business_error_from_a_remote_attempt_runs_once() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<Verdict>().unwrap();
    let service = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    service.register_normal::<Verdict>().unwrap();
    let handle = service
        .submit(Verdict("invalid-remote".into()))
        .retry(idempotent(5))
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::Business(VerdictError(
            "invalid-remote".to_owned()
        )))
    );
    assert_eq!(runs("invalid-remote"), 1);
    service.shutdown().await.unwrap();
    dest.shutdown().await.unwrap();
}
