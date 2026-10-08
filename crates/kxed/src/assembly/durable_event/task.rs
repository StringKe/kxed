use kxed_core::FailureClass;
use kxed_event::{durable_handler, invoke_durable, Bytes, EventOnOutcome};
use kxed_task::{
    NormalTask, RetryPolicy, RetryableFailure, TaskCtx, TaskMode, TaskOptions, TaskOptionsError,
    TaskRegistrationError, TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub(crate) const DURABLE_EVENT_IDENTITY: &str = "kxed.event.durable";

/// 记录只保存 handler 名与 Event 的原始 payload，执行时按名字找回 `#[on(E, durable)]` 订阅者。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct DurableEventDelivery {
    pub(super) identity: String,
    pub(super) version: u32,
    pub(super) handler: String,
    pub(super) payload: Vec<u8>,
}

/// 只有 handler 返回的未执行或结局未知的 `Err` 值得重试；`Settled` 与改名、删除或版本不符的记录重试也不会成功，直接进入死信。
/// 变体只追加在末尾：死信里存的是 postcard 编码的变体序号。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DurableDeliveryError {
    HandlerMissing {
        handler: String,
    },
    VersionMismatch {
        handler: String,
        delivered: u32,
        expected: u32,
    },
    Rejected {
        handler: String,
    },
    Failed(String),
    Settled(String),
}

impl TaskSpec for DurableEventDelivery {
    type Output = ();
    type Error = DurableDeliveryError;
    const KEY: u64 = kxed_task::key_of(DURABLE_EVENT_IDENTITY);
    const IDENTITY: &'static str = DURABLE_EVENT_IDENTITY;
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    /// Task 能接受的最大输入；payload 加 identity 与 handler 名超出时 `emit_durable` 返回 `InputTooLarge`。
    const MAX_ENCODED_INPUT_BYTES: usize =
        kxed_task::MAX_REMOTE_ENCODED_BYTES - kxed_task::REQUEST_ENVELOPE_OVERHEAD;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const DEAD_LETTER: bool = true;
}

impl NormalTask for DurableEventDelivery {
    async fn run(self, ctx: &TaskCtx) -> Result<(), DurableDeliveryError> {
        deliver(self, ctx.app().clone(), ctx.idempotency_key().cloned()).await
    }

    fn should_retry(error: &DurableDeliveryError) -> bool {
        matches!(error, DurableDeliveryError::Failed(_))
    }
}

pub(super) async fn deliver(
    record: DurableEventDelivery,
    app: kxed_core::AppCtx,
    key: Option<kxed_task::IdempotencyKey>,
) -> Result<(), DurableDeliveryError> {
    let Some(handler) = durable_handler(&record.handler) else {
        return Err(DurableDeliveryError::HandlerMissing {
            handler: record.handler,
        });
    };
    if handler.identity != record.identity || handler.version != record.version {
        return Err(DurableDeliveryError::VersionMismatch {
            handler: record.handler,
            delivered: record.version,
            expected: handler.version,
        });
    }
    let invocation = invoke_durable(handler, Bytes::from(record.payload), app);
    match super::key::within_delivery(key, invocation).await {
        EventOnOutcome::Handled => Ok(()),
        EventOnOutcome::DecodeRejected => Err(DurableDeliveryError::Rejected {
            handler: record.handler,
        }),
        EventOnOutcome::Failed {
            message,
            class: Some(FailureClass::Settled),
        } => Err(DurableDeliveryError::Settled(message)),
        EventOnOutcome::Failed { message, .. } => Err(DurableDeliveryError::Failed(message)),
    }
}

/// handler 可能已经运行过的失败也重试，所以每条记录都带幂等键；退避从 500ms 起指数增长。
pub(super) fn delivery_options(idempotency_key: String) -> Result<TaskOptions, TaskOptionsError> {
    let retry =
        RetryPolicy::exponential(10, Duration::from_millis(500)).with_retryable_failures(&[
            RetryableFailure::Business,
            RetryableFailure::AttemptTimeout,
            RetryableFailure::Panic,
            RetryableFailure::NotExecuted,
            RetryableFailure::Indeterminate,
        ]);
    Ok(TaskOptions::default()
        .with_retry(retry)
        .with_idempotency_key(kxed_task::IdempotencyKey::new(idempotency_key)?))
}

/// 死信需要持久存储：没有存储的显式内存模式跳过注册，`emit_durable` 在那里直接返回 `DurableStorageRequired`。
fn register(service: &TaskService) -> Result<(), TaskRegistrationError> {
    match service.register_normal::<DurableEventDelivery>() {
        Err(TaskRegistrationError::DeadLetterRequiresDurable { .. }) => Ok(()),
        registered => registered,
    }
}

kxed_task::__inventory::submit! {
    kxed_task::TaskDeclaration {
        key: <DurableEventDelivery as TaskSpec>::KEY,
        identity: DURABLE_EVENT_IDENTITY,
        explicit: true,
        aliases: &[],
        source: "kxed::assembly::durable_event::DurableEventDelivery",
        version: <DurableEventDelivery as TaskSpec>::VERSION,
        mode: TaskMode::Normal,
        register,
    }
}

kxed_task::__inventory::submit! {
    kxed_core::WireShape {
        surface: kxed_core::WireSurface::Task,
        identity: DURABLE_EVENT_IDENTITY,
        version: <DurableEventDelivery as TaskSpec>::VERSION,
        shape: kxed_task::key_of("kxed.event.durable:identity:String,version:u32,handler:String,payload:Vec<u8>"),
    }
}
