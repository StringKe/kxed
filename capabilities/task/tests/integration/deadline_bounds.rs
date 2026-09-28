use crate::support;

use kxed_task::{
    InstanceTrigger, RetryPolicy, TaskOptionsError, TaskOutcome, TaskService, TaskSettings,
    TaskSubmitError, MAX_ATTEMPT_TIMEOUT, MAX_EXECUTION_TIMEOUT,
};
use std::time::{Duration, SystemTime};
use support::{options, EchoTask};

#[test]
fn execution_and_attempt_timeouts_accept_24h_and_reject_zero_or_longer() {
    let over = MAX_EXECUTION_TIMEOUT + Duration::from_nanos(1);
    assert_eq!(MAX_EXECUTION_TIMEOUT, Duration::from_secs(24 * 60 * 60));
    let accepted = options(128).with_timeout(MAX_EXECUTION_TIMEOUT).unwrap();
    assert_eq!(accepted.timeout(), Some(MAX_EXECUTION_TIMEOUT));
    for invalid in [Duration::ZERO, over] {
        assert_eq!(
            options(128).with_timeout(invalid).unwrap_err(),
            TaskOptionsError::InvalidExecutionTimeout
        );
    }

    let over = MAX_ATTEMPT_TIMEOUT + Duration::from_nanos(1);
    assert_eq!(MAX_ATTEMPT_TIMEOUT, Duration::from_secs(24 * 60 * 60));
    let retry = RetryPolicy::fixed(2, Duration::ZERO).unwrap();
    let accepted = retry.with_attempt_timeout(MAX_ATTEMPT_TIMEOUT).unwrap();
    assert_eq!(accepted.attempt_timeout(), Some(MAX_ATTEMPT_TIMEOUT));
    for invalid in [Duration::ZERO, over] {
        assert_eq!(
            retry.with_attempt_timeout(invalid).unwrap_err(),
            TaskOptionsError::InvalidAttemptTimeout
        );
    }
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
    let longest = options(128).with_timeout(MAX_EXECUTION_TIMEOUT).unwrap();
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
        .with_timeout(Duration::from_secs(1))
        .unwrap();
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
