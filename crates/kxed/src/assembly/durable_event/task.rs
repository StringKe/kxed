use kxed_core::FailureClass;
use kxed_event::{durable_handler, invoke_durable, Bytes, EventOnOutcome};
use kxed_task::{
    NormalTask, RetryPolicy, TaskCtx, TaskMode, TaskOptions, TaskOptionsError,
    TaskRegistrationError, TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const DURABLE_EVENT_IDENTITY: &str = "kxed.event.durable";

/// 记录只保存 handler 名与 Event 的原始 payload，执行时按名字找回 `#[on(E, durable)]` 订阅者。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct DurableEventDelivery {
    pub(super) identity: String,
    pub(super) version: u32,
    pub(super) handler: String,
    pub(super) payload: Vec<u8>,
}

/// 找不到订阅者或版本不符时，滚动升级里另一个版本的进程可能还认得这条记录，按退避重试到用完次数再进死信；
/// `Settled` 与解码失败重试也不会成功，直接进入死信。变体只追加在末尾：死信里存的是 postcard 编码的变体序号。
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
    /// 整条记录（payload 加 identity、handler 名与 version）超出时 `emit_durable` 返回 `Encode(Reject::TooLarge)`。
    const MAX_ENCODED_INPUT_BYTES: usize = kxed_task::MAX_TASK_INPUT_BYTES;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
    const DEAD_LETTER: bool = true;
    /// handler 可能已经运行过的失败也重试，所以每条记录都带幂等键。
    const RETRY: RetryPolicy = RetryPolicy::at_least_once();
}

impl NormalTask for DurableEventDelivery {
    async fn run(self, ctx: &TaskCtx) -> Result<(), DurableDeliveryError> {
        deliver(self, ctx.app().clone(), ctx.idempotency_key().cloned()).await
    }

    fn should_retry(error: &DurableDeliveryError) -> bool {
        matches!(
            error,
            DurableDeliveryError::Failed(_)
                | DurableDeliveryError::HandlerMissing { .. }
                | DurableDeliveryError::VersionMismatch { .. }
        )
    }
}

pub(super) async fn deliver(
    record: DurableEventDelivery,
    app: kxed_core::AppCtx,
    key: Option<kxed_task::IdempotencyKey>,
) -> Result<(), DurableDeliveryError> {
    let Some(handler) = durable_handler(&record.handler) else {
        if throttled() {
            tracing::warn!(
                handler = %record.handler,
                "durable event delivery names a subscriber this binary does not declare; it retries with backoff and then moves to the dead letters. If the subscriber was renamed or moved, add aliases = [\"{}\"] to its #[on(.., durable, identity = \"..\")] and requeue the dead letters with TaskService::requeue_dead",
                record.handler
            );
        }
        return Err(DurableDeliveryError::HandlerMissing {
            handler: record.handler,
        });
    };
    if handler.identity != record.identity || handler.version != record.version {
        if throttled() {
            tracing::warn!(
                handler = %record.handler,
                delivered_event = %record.identity,
                delivered_version = record.version,
                expected_event = handler.identity,
                expected_version = handler.version,
                "durable event delivery carries an event identity or version this subscriber does not accept; it retries with backoff so a process of the other release can take it, and then moves to the dead letters"
            );
        }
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

/// 与 `TaskService::submit` 编码输入时的上限一致：声明上限与 `tasks.ready.bytes` 取小。
pub(super) fn input_limit(ready_bytes: usize) -> usize {
    DurableEventDelivery::MAX_ENCODED_INPUT_BYTES.min(ready_bytes)
}

impl DurableEventDelivery {
    /// 提交前逐条核对：handler 名长度不同，任一条装不下就整次拒收，不留下前面已接纳的部分投递。
    pub(super) fn fits(&self, limit: usize) -> bool {
        postcard::experimental::serialized_size(self).is_ok_and(|size| size <= limit)
    }
}

pub(super) fn delivery_options(idempotency_key: String) -> Result<TaskOptions, TaskOptionsError> {
    Ok(TaskOptions::default()
        .with_idempotency_key(kxed_task::IdempotencyKey::new(idempotency_key)?))
}

/// 一次改名或升级会让大量在途记录同时找不到订阅者，全进程每 10 秒只写一条。
fn throttled() -> bool {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let last = LAST.load(Ordering::Relaxed);
    now >= last.saturating_add(10)
        && LAST
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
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
