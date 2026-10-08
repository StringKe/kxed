use crate::support;

use kxed_task::{
    InstanceTrigger, RetryPolicy, TaskFailure, TaskOptions, TaskOptionsError, TaskOutcome,
    TaskService, TaskSettings, TaskSubmitError, MAX_ATTEMPT_TIMEOUT, MAX_EXECUTION_TIMEOUT,
};
use std::time::{Duration, SystemTime};
use support::{options, EchoTask};

#[tokio::test]
async fn execution_and_attempt_timeouts_accept_24h_and_reject_zero_or_longer() {
    let over = MAX_EXECUTION_TIMEOUT + Duration::from_nanos(1);
    assert_eq!(MAX_EXECUTION_TIMEOUT, Duration::from_secs(24 * 60 * 60));
    let accepted = options(128).with_timeout(MAX_EXECUTION_TIMEOUT);
    assert_eq!(accepted.timeout(), Some(MAX_EXECUTION_TIMEOUT));
    assert_eq!(accepted.validate(), Ok(()));
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    for invalid in [Duration::ZERO, over] {
        let rejected_options = options(128).with_timeout(invalid);
        assert_eq!(
            rejected_options.validate(),
            Err(TaskOptionsError::InvalidExecutionTimeout)
        );
        let result = service
            .submit(EchoTask(vec![0]), InstanceTrigger::Now, rejected_options)
            .await;
        assert_eq!(rejected(result), TaskOptionsError::InvalidExecutionTimeout);
    }
    service.shutdown().await.unwrap();

    let over = MAX_ATTEMPT_TIMEOUT + Duration::from_nanos(1);
    assert_eq!(MAX_ATTEMPT_TIMEOUT, Duration::from_secs(24 * 60 * 60));
    let retry = RetryPolicy::fixed(2, Duration::ZERO);
    let accepted = retry.with_attempt_timeout(MAX_ATTEMPT_TIMEOUT);
    assert_eq!(accepted.attempt_timeout(), Some(MAX_ATTEMPT_TIMEOUT));
    assert_eq!(options(128).with_retry(accepted).validate(), Ok(()));
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    for invalid in [Duration::ZERO, over] {
        let rejected_options = options(128).with_retry(retry.with_attempt_timeout(invalid));
        assert_eq!(
            rejected_options.validate(),
            Err(TaskOptionsError::InvalidAttemptTimeout)
        );
        let result = service
            .submit(EchoTask(vec![0]), InstanceTrigger::Now, rejected_options)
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

/// deadline 与 timeout 只能二选一；过去的 deadline 与早于触发时间的 deadline 在接纳前拒绝，拒绝后服务照常接纳。
#[tokio::test]
async fn admission_runs_a_24h_timeout_and_rejects_conflicting_or_unreachable_deadlines() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let longest = options(128).with_timeout(MAX_EXECUTION_TIMEOUT);
    let handle = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, longest)
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );

    let now = SystemTime::now();
    let conflicting = options(128)
        .with_deadline(now + Duration::from_secs(60))
        .with_timeout(Duration::from_secs(1));
    assert_eq!(
        conflicting.validate(),
        Err(TaskOptionsError::ConflictingDeadlines)
    );
    let result = service
        .submit(EchoTask(vec![2]), InstanceTrigger::Now, conflicting)
        .await;
    assert_eq!(rejected(result), TaskOptionsError::ConflictingDeadlines);

    let past = options(128).with_deadline(now - Duration::from_secs(1));
    let result = service
        .submit(EchoTask(vec![3]), InstanceTrigger::Now, past)
        .await;
    assert_eq!(rejected(result), TaskOptionsError::DeadlineNotFuture);

    let before_trigger = options(128).with_deadline(SystemTime::now() + Duration::from_secs(10));
    let later = InstanceTrigger::after(Duration::from_secs(100)).unwrap();
    let result = service
        .submit(EchoTask(vec![4]), later, before_trigger)
        .await;
    assert_eq!(rejected(result), TaskOptionsError::DeadlineBeforeTrigger);

    let recovery = options(128).with_deadline(SystemTime::now() + Duration::from_secs(60));
    let handle = service
        .submit(EchoTask(vec![5]), InstanceTrigger::Now, recovery)
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![5])
    );
    service.shutdown().await.unwrap();
}

/// 默认 options 的结果上限跟随声明，不必再写一遍；显式 `new(limit)` 仍可收紧。
#[tokio::test]
async fn default_options_follow_the_declared_result_limit_and_new_tightens_it() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let payload = vec![7; 3_000];
    let handle = service
        .submit(
            EchoTask(payload.clone()),
            InstanceTrigger::Now,
            TaskOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(payload.clone())
    );
    let tight = service
        .submit(EchoTask(payload), InstanceTrigger::Now, options(64))
        .await
        .unwrap();
    assert_eq!(
        tight.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::ResultTooLarge { limit: 64 })
    );
    service.shutdown().await.unwrap();
}
