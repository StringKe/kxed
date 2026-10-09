use crate::support;

use kxed_task::{
    CancellationToken, ChildKey, CronSchedule, IdempotencyKey, InstanceTrigger, MapChildOutcome,
    MapReport, NormalTask, RetryPolicy, TaskCtx, TaskFailure, TaskMode, TaskOptions,
    TaskOptionsError, TaskOutcome, TaskRegistrationError, TaskService, TaskServiceError,
    TaskSettings, TaskSpec, TaskStatus, TaskSubmitError, MAX_REMOTE_ENCODED_BYTES,
    MAX_TASK_INPUT_BYTES, MAX_TASK_RESULT_BYTES, MIN_ENCODED_RESULT_BYTES,
    REQUEST_ENVELOPE_OVERHEAD,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use support::{options, CountingTask, EchoTask, SERIALIZATIONS, SERIAL_TEST};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.scheduled_horizon = Duration::from_secs(30);
    settings.admission_deadline = Duration::from_secs(2);
    settings.control_deadline = Some(Duration::from_secs(2));
    settings
}

#[test]
fn settings_and_options_fail_closed() {
    let mut invalid = settings();
    invalid.ready_items = 0;
    assert_eq!(invalid.validate().unwrap_err().field, "ready_items");
    assert!(matches!(
        TaskService::new(settings()),
        Err(TaskServiceError::RuntimeUnavailable)
    ));
    assert_eq!(
        TaskOptions::default().with_max_result(63).validate(),
        Err(TaskOptionsError::InvalidResultLimit)
    );
    // 只重试确定未执行的 attempt 不需要幂等键；选入可能已执行的类别才需要。
    let retry = RetryPolicy::fixed(2, Duration::ZERO);
    assert_eq!(options(128).with_retry(retry).validate(), Ok(()));
    let business = retry.with_retryable_failures(&[kxed_task::RetryableFailure::Business]);
    assert_eq!(
        options(128).with_retry(business).validate(),
        Err(TaskOptionsError::RetryRequiresIdempotency)
    );
    assert_eq!(
        options(128)
            .with_retry(RetryPolicy::none().with_attempt_timeout(Duration::ZERO))
            .validate(),
        Err(TaskOptionsError::InvalidAttemptTimeout)
    );
    assert!(InstanceTrigger::after(Duration::ZERO).is_err());
}

#[tokio::test(start_paused = true)]
async fn registry_rejects_duplicate_mode_and_schema_declarations() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    assert_eq!(
        service.register_normal::<EchoTask>(),
        Err(TaskRegistrationError::DuplicateKey(EchoTask::KEY))
    );
    assert!(matches!(
        service.register_normal::<WrongMode>(),
        Err(TaskRegistrationError::ModeMismatch { .. })
    ));
    assert!(matches!(
        service.register_normal::<DuplicateIdentity>(),
        Err(TaskRegistrationError::DuplicateIdentity { .. })
    ));
    assert!(matches!(
        service.register_normal::<InvalidSchema>(),
        Err(TaskRegistrationError::InvalidVersion { .. })
    ));
    assert!(matches!(
        service.register_normal::<ReservedKind>(),
        Err(TaskRegistrationError::ReservedKey { key: 31 })
    ));
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn payload_is_encoded_once_and_event_handler_is_rejected_first() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<CountingTask>().unwrap();
    let handle = service
        .submit(CountingTask(7), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 1);

    SERIALIZATIONS.store(0, Ordering::Release);
    let result = kxed_core::within_execution_origin(
        kxed_core::ExecutionOrigin::EventHandler,
        service.submit(CountingTask(8), InstanceTrigger::Now, options(128)),
    )
    .await;
    assert!(matches!(result, Err(TaskSubmitError::ForbiddenOrigin)));
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 0);

    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let result = service
        .submit(
            CountingTask(9),
            InstanceTrigger::Now,
            options(128).with_cancellation(cancellation),
        )
        .await;
    assert!(matches!(
        result,
        Err(TaskSubmitError::CancelledBeforeAdmission)
    ));
    assert_eq!(SERIALIZATIONS.load(Ordering::Acquire), 0);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn horizon_and_result_schema_limits_are_admission_errors() {
    let mut limits = settings();
    limits.scheduled_horizon = Duration::from_secs(5);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    assert!(matches!(
        service
            .submit(
                EchoTask(vec![]),
                InstanceTrigger::after(Duration::from_secs(6)).unwrap(),
                options(128),
            )
            .await,
        Err(TaskSubmitError::InvalidTrigger(_))
    ));
    assert!(matches!(
        service
            .submit(EchoTask(vec![]), InstanceTrigger::Now, options(8_192))
            .await,
        Err(TaskSubmitError::InvalidOptions(
            TaskOptionsError::ResultLimitExceedsSpec { .. }
        ))
    ));
    service.shutdown().await.unwrap();
}

#[test]
fn cron_and_outcome_wire_contracts_are_separate_and_bounded() {
    assert_eq!(
        CronSchedule::parse("*/5 * * * *").unwrap().as_str(),
        "*/5 * * * *"
    );
    assert!(CronSchedule::parse("only two").is_err());
    assert!(serde_json::from_str::<CronSchedule>("\"only two\"").is_err());
    let report = MapReport::checked(2, 1, 0, 0, 0, 1, 6).unwrap();
    let outcome: TaskOutcome<(), String> = TaskOutcome::Failed(TaskFailure::Children { report });
    let wire = postcard::to_allocvec(&outcome).unwrap();
    assert_eq!(
        postcard::from_bytes::<TaskOutcome<(), String>>(&wire),
        Ok(outcome)
    );
    let child = MapChildOutcome {
        child_key: ChildKey::new("child-1").unwrap(),
        attempts: 2,
        outcome: Arc::new(TaskOutcome::<u8, String>::Succeeded(7)),
    };
    let wire = postcard::to_allocvec(&child).unwrap();
    assert_eq!(
        postcard::from_bytes::<MapChildOutcome<u8, String>>(&wire),
        Ok(child)
    );
    let statuses = [
        TaskStatus::Scheduled,
        TaskStatus::Queued,
        TaskStatus::Running,
        TaskStatus::Mapping,
        TaskStatus::WaitingChildren,
        TaskStatus::Reducing,
        TaskStatus::Succeeded,
        TaskStatus::Failed,
        TaskStatus::Cancelled,
        TaskStatus::DeadlineExceeded,
        TaskStatus::Lost,
        TaskStatus::Dead,
    ];
    assert_eq!(statuses.len(), 12);
}

macro_rules! spec {
    ($task:ty, $kind:expr, $identity:expr, $version:expr, $mode:expr) => {
        spec!($task, $kind, $identity, $version, $mode, 64, 128);
    };
    ($task:ty, $kind:expr, $identity:expr, $version:expr, $mode:expr, $input:expr, $result:expr) => {
        impl TaskSpec for $task {
            type Output = ();
            type Error = String;
            const KEY: u64 = $kind;
            const IDENTITY: &'static str = $identity;
            const VERSION: u32 = $version;
            const MODE: TaskMode = $mode;
            const MAX_ENCODED_INPUT_BYTES: usize = $input;
            const MAX_ENCODED_RESULT_BYTES: usize = $result;
        }
        impl NormalTask for $task {
            async fn run(self, _context: &TaskCtx) -> Result<Self::Output, Self::Error> {
                Ok(())
            }
        }
    };
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WrongMode;
spec!(WrongMode, 43_001, "test.wrong", 1, TaskMode::Map);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DuplicateIdentity;
spec!(DuplicateIdentity, 43_002, "test.echo", 2, TaskMode::Normal);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct InvalidSchema;
spec!(InvalidSchema, 43_003, "test.invalid", 0, TaskMode::Normal);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ReservedKind;
spec!(ReservedKind, 31, "test.reserved", 1, TaskMode::Normal);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HugeInput;
spec!(
    HugeInput,
    43_004,
    "test.huge-input",
    1,
    TaskMode::Normal,
    MAX_REMOTE_ENCODED_BYTES + 1,
    128
);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HugeResult;
spec!(
    HugeResult,
    43_005,
    "test.huge-result",
    1,
    TaskMode::Normal,
    64,
    MAX_REMOTE_ENCODED_BYTES + 1
);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EnvelopeInput;
spec!(
    EnvelopeInput,
    43_007,
    "test.envelope-input",
    1,
    TaskMode::Normal,
    MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD + 1,
    128
);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EnvelopeResult;
spec!(
    EnvelopeResult,
    43_006,
    "test.envelope-result",
    1,
    TaskMode::Normal,
    64,
    MAX_REMOTE_ENCODED_BYTES
);

/// 声明期就按跨进程 frame 上限 fail-closed：超帧声明会让同一份代码在 `N=1`
/// 正常跑、在 `N>1` 落成终态。满额结果套一层 `RemoteExecuteReply`、满额输入与
/// affinity 共用一帧，两个上限都必须先扣掉各自的信封开销。
#[tokio::test(start_paused = true)]
async fn declared_limits_above_the_remote_frame_are_rejected_at_registration() {
    let service = TaskService::new(settings()).unwrap();
    let huge_input = service.register_normal::<HugeInput>().unwrap_err();
    assert_eq!(
        huge_input,
        TaskRegistrationError::InvalidInputLimit {
            identity: "test.huge-input",
            declared: HugeInput::MAX_ENCODED_INPUT_BYTES,
            limit: MAX_TASK_INPUT_BYTES,
        }
    );
    let message = huge_input.to_string();
    assert!(message.contains("test.huge-input"), "{message}");
    assert!(
        message.contains(&MAX_TASK_INPUT_BYTES.to_string()),
        "{message}"
    );
    assert_eq!(
        service.register_normal::<HugeResult>(),
        Err(TaskRegistrationError::InvalidResultLimit {
            identity: "test.huge-result",
            declared: MAX_REMOTE_ENCODED_BYTES + 1,
            min: MIN_ENCODED_RESULT_BYTES,
            limit: MAX_TASK_RESULT_BYTES,
        })
    );
    assert_eq!(
        service.register_normal::<EnvelopeResult>(),
        Err(TaskRegistrationError::InvalidResultLimit {
            identity: "test.envelope-result",
            declared: MAX_REMOTE_ENCODED_BYTES,
            min: MIN_ENCODED_RESULT_BYTES,
            limit: MAX_TASK_RESULT_BYTES,
        })
    );
    assert_eq!(
        service.register_normal::<EnvelopeInput>(),
        Err(TaskRegistrationError::InvalidInputLimit {
            identity: "test.envelope-input",
            declared: MAX_TASK_INPUT_BYTES + 1,
            limit: MAX_TASK_INPUT_BYTES,
        })
    );
    assert_eq!(MAX_TASK_INPUT_BYTES, 63_001);
    assert_eq!(MAX_TASK_RESULT_BYTES, 64_504);
    service.shutdown().await.unwrap();
}

#[test]
fn idempotency_key_is_bounded() {
    assert!(IdempotencyKey::new("root-1").is_ok());
    assert!(IdempotencyKey::new("").is_err());
}
