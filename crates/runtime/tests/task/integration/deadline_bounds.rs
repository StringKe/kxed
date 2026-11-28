use crate::support;

use kxed_runtime::task::{
    RetryPolicy, TaskFailure, TaskOptionsError, TaskOutcome, TaskService, TaskSettings,
    TaskSubmitError, MAX_ATTEMPT_TIMEOUT, MAX_EXECUTION_TIMEOUT,
};
use std::time::{Duration, SystemTime};
use support::EchoTask;

#[tokio::test]
async fn execution_and_attempt_timeouts_accept_24h_and_reject_zero_or_longer() {
    assert_eq!(MAX_EXECUTION_TIMEOUT, Duration::from_secs(24 * 60 * 60));
    assert_eq!(MAX_ATTEMPT_TIMEOUT, Duration::from_secs(24 * 60 * 60));
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    for invalid in [
        Duration::ZERO,
        MAX_EXECUTION_TIMEOUT + Duration::from_nanos(1),
    ] {
        let result = service
            .submit(EchoTask(vec![0]))
            .max_result(128)
            .timeout(invalid)
            .await;
        assert_eq!(rejected(result), TaskOptionsError::InvalidExecutionTimeout);
    }

    let retry = RetryPolicy::fixed(2, Duration::ZERO);
    let accepted = retry.with_attempt_timeout(MAX_ATTEMPT_TIMEOUT);
    assert_eq!(accepted.attempt_timeout(), Some(MAX_ATTEMPT_TIMEOUT));
    let handle = service
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .retry(accepted)
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    for invalid in [
        Duration::ZERO,
        MAX_ATTEMPT_TIMEOUT + Duration::from_nanos(1),
    ] {
        let result = service
            .submit(EchoTask(vec![0]))
            .max_result(128)
            .retry(retry.with_attempt_timeout(invalid))
            .await;
        assert_eq!(rejected(result), TaskOptionsError::InvalidAttemptTimeout);
    }
    service.shutdown().await.unwrap();
}

fn rejected(result: Result<impl Sized, TaskSubmitError>) -> TaskOptionsError {
    match result {
        Err(TaskSubmitError::InvalidOptions(error)) => error,
        Err(other) => panic!("expected an options rejection, got {other}"),
        Ok(_) => panic!("invalid deadline options were admitted"),
    }
}

/// deadline 与 timeout 互斥；非未来的 deadline 与早于触发时刻的 deadline 在准入前拒绝，后续合法提交照常接纳。
#[tokio::test]
async fn admission_runs_a_24h_timeout_and_rejects_conflicting_or_unreachable_deadlines() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .timeout(MAX_EXECUTION_TIMEOUT)
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );

    let now = SystemTime::now();
    let result = service
        .submit(EchoTask(vec![2]))
        .max_result(128)
        .deadline(now + Duration::from_secs(60))
        .timeout(Duration::from_secs(1))
        .await;
    assert_eq!(rejected(result), TaskOptionsError::ConflictingDeadlines);

    let result = service
        .submit(EchoTask(vec![3]))
        .max_result(128)
        .deadline(now - Duration::from_secs(1))
        .await;
    assert_eq!(rejected(result), TaskOptionsError::DeadlineNotFuture);

    let result = service
        .submit(EchoTask(vec![4]))
        .after(Duration::from_secs(100))
        .max_result(128)
        .deadline(SystemTime::now() + Duration::from_secs(10))
        .await;
    assert_eq!(rejected(result), TaskOptionsError::DeadlineBeforeTrigger);

    let handle = service
        .submit(EchoTask(vec![5]))
        .max_result(128)
        .deadline(SystemTime::now() + Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![5])
    );
    service.shutdown().await.unwrap();
}

/// 不写 `.max_result` 时结果上限跟随声明；写了只能收紧。
#[tokio::test]
async fn default_options_follow_the_declared_result_limit_and_new_tightens_it() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let payload = vec![7; 3_000];
    let handle = service.submit(EchoTask(payload.clone())).await.unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(payload.clone())
    );
    let tight = service
        .submit(EchoTask(payload))
        .max_result(64)
        .await
        .unwrap();
    assert_eq!(
        tight.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::ResultTooLarge { limit: 64 })
    );
    service.shutdown().await.unwrap();
}
