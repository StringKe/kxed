use crate::event::{
    Bytes, EventOnOutcome, EventService, declared_event, durable_handler, invoke_durable,
};
use crate::fabric::Reject;
use crate::task::{
    NormalTask, RetryPolicy, TaskCtx, TaskMode, TaskRegisterError, TaskService, TaskSpec,
};
use kxed_core::{AppCtxAccess as _, CallFailure, FailureClass};
#[cfg(not(kxed_loom))]
use kxed_utils::log_gate::SecThrottle;
use serde::{Deserialize, Serialize};
#[cfg(not(kxed_loom))]
use std::sync::OnceLock;

pub const DURABLE_EVENT_NAME: &str = "kxed.event.durable";

/// 带 `.within` 的发布在事务里多写一条记录，订阅者名取这个保留值：执行时把事件投给缺省与 `every_process` 订阅者。
/// 名字带空格，宏校验的持久名字与别名都不能含空格，所以不会与任何 durable 订阅者重名。
pub const AFTER_COMMIT: &str = "after commit";

/// 记录只保存 Event 名、订阅者名与 Event 的原始 payload，执行时按名字找回 `#[on(E, durable)]` 订阅者。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DurableEventDelivery {
    pub event: String,
    pub handler: String,
    pub payload: Bytes,
}

/// 每个字符串字段编码前截到这个长度，最坏的变体（三个字段都截满）也装得进结果上限，失败分类不会被编码上限改写成直接进死信。
pub const FIELD_BYTES: usize = 1024;

/// 找不到订阅者或订阅者改听了另一个 Event 时，滚动升级里另一个版本的进程可能还认得这条记录，按退避重试到用完次数再进死信；
/// `Settled` 与解码失败重试也不会成功，直接进入死信。每个变体都带 Event 名，订阅者的失败另带订阅者名，死信列表据此辨认。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurableDeliveryError {
    HandlerMissing {
        handler: String,
        event: String,
    },
    EventMismatch {
        handler: String,
        delivered: String,
        expected: String,
    },
    Rejected {
        handler: String,
        event: String,
    },
    Failed {
        handler: String,
        event: String,
        message: String,
    },
    Settled {
        handler: String,
        event: String,
        message: String,
    },
    /// 提交后的普通派发没有一方接纳（满载、关闭，或本 binary 没有声明这个 Event），确定没有执行。
    NotAccepted {
        event: String,
        reason: String,
    },
}

impl std::fmt::Display for DurableDeliveryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HandlerMissing { handler, event } => write!(
                formatter,
                "durable subscriber {handler} of {event} is not declared in this binary"
            ),
            Self::EventMismatch {
                handler,
                delivered,
                expected,
            } => write!(
                formatter,
                "durable subscriber {handler} listens to {expected}, the delivery carries {delivered}"
            ),
            Self::Rejected { handler, event } => {
                write!(
                    formatter,
                    "durable subscriber {handler} could not decode {event}"
                )
            }
            Self::Failed {
                handler,
                event,
                message,
            }
            | Self::Settled {
                handler,
                event,
                message,
            } => write!(
                formatter,
                "durable subscriber {handler} of {event} failed: {message}"
            ),
            Self::NotAccepted { event, reason } => write!(
                formatter,
                "the subscribers of committed event {event} did not accept it: {reason}"
            ),
        }
    }
}

pub fn clipped(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(FIELD_BYTES));
    text
}

impl std::error::Error for DurableDeliveryError {}

/// 订阅者可能已经运行过的失败只在幂等档重试；找不到订阅者同样走幂等档，等另一个版本的进程接手。
impl CallFailure for DurableDeliveryError {
    fn code(&self) -> &'static str {
        match self {
            Self::HandlerMissing { .. } => "event_durable_handler_not_registered",
            Self::EventMismatch { .. } => "event_durable_event_mismatch",
            Self::Rejected { .. } => "event_durable_rejected",
            Self::Failed { .. } => "event_durable_failed",
            Self::Settled { .. } => "event_durable_settled",
            Self::NotAccepted { .. } => "event_committed_not_executed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::HandlerMissing { .. } | Self::EventMismatch { .. } | Self::Failed { .. } => {
                FailureClass::Indeterminate
            }
            Self::Rejected { .. } | Self::Settled { .. } => FailureClass::Settled,
            Self::NotAccepted { .. } => FailureClass::NotExecuted,
        }
    }
}

impl TaskSpec for DurableEventDelivery {
    type Output = ();
    type Error = DurableDeliveryError;
    const KEY: u64 = crate::task::key_of(DURABLE_EVENT_NAME);
    const NAME: &'static str = DURABLE_EVENT_NAME;
    const MODE: TaskMode = TaskMode::Normal;
    /// 整条记录（payload 加 Event 名与订阅者名）超出时 `emit` 返回 `Encode(Reject::TooLarge)`。
    const MAX_ENCODED_INPUT_BYTES: usize = crate::task::MAX_TASK_INPUT_BYTES;
    /// 三个截满 `FIELD_BYTES` 的字段加 CBOR 变体名与字段名仍在上限内。
    const MAX_ENCODED_RESULT_BYTES: usize = 4 * FIELD_BYTES;
    const DEAD_LETTER: bool = true;
    const RETRY: RetryPolicy = RetryPolicy::at_least_once();
    const APP_MIDDLEWARE: bool = false;

    fn call_failure(error: &DurableDeliveryError) -> Option<&(dyn CallFailure + 'static)> {
        Some(error)
    }
}

impl NormalTask for DurableEventDelivery {
    async fn run(self, ctx: &TaskCtx) -> Result<(), DurableDeliveryError> {
        let app = ctx.app().clone();
        let task: &(dyn std::any::Any + Send + Sync) = ctx;
        deliver(self, app, Some(task)).await
    }
}

/// `task` 是投递 Task 的 `TaskCtx`，首参写 `&TaskCtx` 的订阅者从这里取回它。
pub async fn deliver(
    record: DurableEventDelivery,
    app: kxed_core::AppCtx,
    task: Option<&(dyn std::any::Any + Send + Sync)>,
) -> Result<(), DurableDeliveryError> {
    if record.handler == AFTER_COMMIT {
        return publish_committed(record, &app);
    }
    let Some(handler) = durable_handler(&record.handler) else {
        if throttled() {
            tracing::warn!(
                handler = %record.handler,
                "durable event delivery names a subscriber this binary does not declare; it retries with backoff and then moves to the dead letters. If the subscriber was renamed or moved, add aliases = [\"{}\"] to its #[on(.., durable, name = \"..\")] and requeue the dead letters with TaskService::requeue_dead",
                record.handler
            );
        }
        return Err(DurableDeliveryError::HandlerMissing {
            handler: clipped(record.handler),
            event: clipped(record.event),
        });
    };
    if handler.event != record.event {
        if throttled() {
            tracing::warn!(
                handler = %record.handler,
                delivered_event = %record.event,
                expected_event = handler.event,
                "durable event delivery carries an event this subscriber does not listen to; it retries with backoff so a process of the other release can take it, and then moves to the dead letters"
            );
        }
        return Err(DurableDeliveryError::EventMismatch {
            handler: clipped(record.handler),
            delivered: clipped(record.event),
            expected: clipped(handler.event.to_owned()),
        });
    }
    let (name, event) = (clipped(record.handler), clipped(record.event));
    match invoke_durable(handler, record.payload, app, task).await {
        EventOnOutcome::Handled => Ok(()),
        EventOnOutcome::DecodeRejected => Err(DurableDeliveryError::Rejected {
            handler: name,
            event,
        }),
        EventOnOutcome::Failed {
            message,
            class: Some(FailureClass::Settled),
        } => Err(DurableDeliveryError::Settled {
            handler: name,
            event,
            message: clipped(message),
        }),
        EventOnOutcome::Failed { message, .. } => Err(DurableDeliveryError::Failed {
            handler: name,
            event,
            message: clipped(message),
        }),
    }
}

/// 事务已提交，按不带 `.within` 的发布同一规则投给缺省与 `every_process` 订阅者；部分接纳算成功，没有一方接纳时退避重试。
fn publish_committed(
    record: DurableEventDelivery,
    app: &kxed_core::AppCtx,
) -> Result<(), DurableDeliveryError> {
    let outcome = match declared_event(&record.event) {
        None => Err("the event is not declared in this binary".to_owned()),
        Some(identity) => app
            .state::<EventService>()
            .ok_or(Reject::Closed)
            .and_then(|service| service.emit_beside_durable(identity, record.payload))
            .map_err(|reject| reject.code().to_owned()),
    };
    outcome.map_err(|reason| DurableDeliveryError::NotAccepted {
        event: clipped(record.event),
        reason: clipped(reason),
    })
}

/// 与 `TaskService::submit` 编码输入时的上限一致：声明上限与 `tasks.ready.bytes` 取小。
pub fn input_limit(ready_bytes: usize) -> usize {
    DurableEventDelivery::MAX_ENCODED_INPUT_BYTES.min(ready_bytes)
}

impl DurableEventDelivery {
    /// 提交前逐条核对：订阅者名长度不同，任一条装不下就整次拒收，不留下前面已接纳的部分投递。
    pub fn fits(&self, limit: usize) -> bool {
        struct LengthCounter {
            written: usize,
            limit: usize,
        }
        impl std::io::Write for LengthCounter {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                let next = self
                    .written
                    .checked_add(bytes.len())
                    .filter(|&total| total <= self.limit)
                    .ok_or_else(|| std::io::Error::other("encoded value exceeds its wire limit"))?;
                self.written = next;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut counter = LengthCounter { written: 0, limit };
        ciborium::ser::into_writer(self, &mut counter).is_ok()
    }
}

/// 一次改名或升级会让大量在途记录同时找不到订阅者，全进程每 10 秒只写一条。
#[cfg(not(kxed_loom))]
fn throttled() -> bool {
    static LAST: OnceLock<SecThrottle> = OnceLock::new();
    LAST.get_or_init(|| SecThrottle::new(10)).is_due_now()
}

/// loom 构建不经过进程级限频：限频器装在 static 里，loom 的原子不能跨模型执行复用。
#[cfg(kxed_loom)]
fn throttled() -> bool {
    false
}

/// 死信需要持久存储：没有存储的显式内存模式跳过注册，有 durable 订阅者的 `emit` 在那里直接返回 `DurableStorageRequired`。
fn register(service: &TaskService) -> Result<(), TaskRegisterError> {
    match service.register_normal::<DurableEventDelivery>() {
        Err(TaskRegisterError::DeadLetterRequiresDurable { .. }) => Ok(()),
        registered => registered,
    }
}

/// 与 `register` 同一规则：显式内存模式不拒绝，`emit` 在那里返回 `DurableStorageRequired`。
fn storage_refusal() -> Option<TaskRegisterError> {
    None
}

crate::task::__inventory::submit! {
    crate::task::TaskRegistration {
        key: <DurableEventDelivery as TaskSpec>::KEY,
        name: DURABLE_EVENT_NAME,
        explicit: true,
        aliases: &[],
        source: "kxed_runtime::event::durable::DurableEventDelivery",
        version: 1,
        mode: TaskMode::Normal,
        queue: <DurableEventDelivery as TaskSpec>::QUEUE,
        retry: <DurableEventDelivery as TaskSpec>::RETRY,
        dead_letter: <DurableEventDelivery as TaskSpec>::DEAD_LETTER,
        encrypted: <DurableEventDelivery as TaskSpec>::ENCRYPTED,
        register,
        storage_refusal,
    }
}

crate::task::__inventory::submit! {
    kxed_core::WireShape {
        surface: kxed_core::WireSurface::Task,
        identity: DURABLE_EVENT_NAME,
        version: 1,
        shape: crate::task::key_of("kxed.event.durable:event:String,handler:String,payload:bytes"),
    }
}
