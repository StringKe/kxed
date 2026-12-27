use super::task::DurableEventDelivery;
use crate::fabric::Reject;
use crate::task::{TaskSpec, TaskSubmitError};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

/// `ctx.emit(event).await` 的失败。`Emit` 与 `Encode` 带出 Event 自身的拒收；`Submit` 原样带出 durable 投递的 Task 接纳错误；
/// `CommitUnknown` 与 `PartiallyAdmitted` 只有带上 `.key(..)` 用同一个 key 重发才不会让已接纳的订阅者再执行一次。
#[non_exhaustive]
#[derive(Debug)]
pub enum EmitError {
    /// 事件有 durable 订阅者，但 `TaskPlugin` 没有配置存储（不经 `kxed::App` 自行注册时）。
    DurableStorageRequired,
    /// `.within(..)` 需要 SQL Task 存储；Redis 存储、显式内存模式与没有打开存储的 TaskPlugin 都不能加入调用方事务。
    /// 没有 Task 声明与 durable 订阅者时，`kxed::App` 不打开沿用的业务库，也不打开缺省文件与内存库；显式写的其他 SQL 库照常打开。
    TransactionUnsupported,
    Encode(Reject),
    /// 不带 `.within` 且事件没有 durable 订阅者时，缺省与 `every_process` 订阅者没有一方接纳；code 与分类沿用内层 `Reject`。
    Emit(Reject),
    /// durable 投递的 Task 接纳错误；在 `every_process` 订阅里发布时是 `ForbiddenOrigin`（500 `task_origin_forbidden`）。
    Submit(TaskSubmitError),
    /// `admitted` 里的订阅者已明确接纳、会执行，其余订阅者可能未接纳、结果未知或尚未提交；
    /// 带同一个 `.key(..)` 重发会对已接纳者去重并补投未接纳者，不带 key 的重发会让已接纳的再执行一次。
    PartiallyAdmitted {
        admitted: Vec<String>,
        error: TaskSubmitError,
    },
    /// 事件级联跳数达到上限，阻止订阅者相互发射导致的循环放大。
    MaxHopsExceeded {
        event: &'static str,
        depth: u8,
        limit: u8,
    },
}

impl EmitError {
    /// Event 自身的拒收（编码失败、超限、满载、关闭），durable 投递的失败返回 `None`。
    pub fn reject(&self) -> Option<Reject> {
        match self {
            Self::Encode(reject) | Self::Emit(reject) => Some(*reject),
            _ => None,
        }
    }
}

impl std::fmt::Display for EmitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DurableStorageRequired => formatter.write_str(
                "this event has #[on(E, durable)] subscribers but the TaskPlugin has no storage; register it with with_sql_storage, with_redis_storage or with_storage, or start through kxed::App, which opens tasks.storage.url once the task-sqlite, task-postgres, task-mysql or task-redis feature is enabled",
            ),
            Self::TransactionUnsupported => formatter.write_str(
                "emit(..).within(..) needs SQL Task storage on the same database as the transaction, and none is open: kxed::App reuses database.url as Task storage only when the binary has a #[task] or an #[on(E, durable)] subscriber and database.url is not an in-memory SQLite, and Redis storage or the explicit in-memory mode cannot join a transaction; set tasks.storage.url to the same database as database.url (a file or server database, not sqlite::memory:), inject the store with App::task_store, or drop .within(..)",
            ),
            Self::Encode(Reject::TooLarge) => write!(
                formatter,
                "event is too large: the payload must fit the event frame, and with durable subscribers or .within(..) each delivery record (payload, event name and subscriber name) must also fit the Task input limit, the smaller of {} bytes and tasks.ready.bytes",
                DurableEventDelivery::MAX_ENCODED_INPUT_BYTES
            ),
            Self::Encode(reject) => {
                write!(formatter, "event could not be encoded: {reject:?}")
            }
            Self::Emit(reject) => write!(formatter, "event was not accepted: {reject}"),
            Self::Submit(TaskSubmitError::ForbiddenOrigin) => formatter.write_str(
                "ctx.emit(..) is refused inside an #[on(E, every_process)] subscriber, whatever subscribers the event has: every process runs that subscriber, so each emit would publish once per process; emit it from the code that emits the original event, change that subscriber to #[on(E)] or #[on(E, durable)], or reach connections with ctx.broadcast(..)",
            ),
            Self::Submit(error) => write!(
                formatter,
                "durable event delivery was not admitted: {error}"
            ),
            Self::PartiallyAdmitted { admitted, error } => write!(
                formatter,
                "durable event was confirmed admitted for {} while another subscriber did not confirm admission ({error}); other subscribers may still have been admitted or left unsubmitted; resend with the same .key(..) to deduplicate admitted deliveries and submit the rest",
                admitted.join(", ")
            ),
            Self::MaxHopsExceeded {
                event,
                depth,
                limit,
            } => write!(
                formatter,
                "event {event} exceeded the event hop limit ({depth} >= {limit}); break the subscriber cycle or raise event.max_hops"
            ),
        }
    }
}

impl std::error::Error for EmitError {}

impl CallFailure for EmitError {
    fn code(&self) -> &'static str {
        match self {
            Self::DurableStorageRequired => "event_durable_storage_required",
            Self::TransactionUnsupported => "event_transaction_unsupported",
            Self::Encode(reject) | Self::Emit(reject) => CallFailure::code(reject),
            Self::Submit(error) => CallFailure::code(error),
            Self::PartiallyAdmitted { .. } => "event_partially_admitted",
            Self::MaxHopsExceeded { .. } => "event_max_hops_exceeded",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Encode(reject) | Self::Emit(reject) => CallFailure::class(reject),
            Self::Submit(error) => CallFailure::class(error),
            Self::PartiallyAdmitted { .. } => FailureClass::Indeterminate,
            Self::DurableStorageRequired
            | Self::TransactionUnsupported
            | Self::MaxHopsExceeded { .. } => FailureClass::Settled,
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Encode(reject) | Self::Emit(reject) => reject.may_have_executed(),
            Self::Submit(error) => error.may_have_executed(),
            Self::PartiallyAdmitted { .. } => true,
            Self::DurableStorageRequired
            | Self::TransactionUnsupported
            | Self::MaxHopsExceeded { .. } => false,
        }
    }
}

impl From<EmitError> for AppErr {
    fn from(error: EmitError) -> Self {
        match error {
            EmitError::Submit(TaskSubmitError::ForbiddenOrigin) => {
                kxed_core::call_failure_error_of(&error, StatusCode::INTERNAL_SERVER_ERROR)
            }
            EmitError::Submit(error) => error.into(),
            EmitError::Encode(reject) | EmitError::Emit(reject) => reject.into(),
            EmitError::PartiallyAdmitted { ref admitted, .. } => {
                let admitted = admitted.join(",");
                kxed_core::call_failure_error_of(&error, StatusCode::GATEWAY_TIMEOUT)
                    .with_detail("admitted", admitted)
            }
            error => kxed_core::call_failure_error_of(&error, StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
}

pub(super) fn submit_error(error: TaskSubmitError) -> EmitError {
    match error {
        TaskSubmitError::TransactionUnsupported => EmitError::TransactionUnsupported,
        error => EmitError::Submit(error),
    }
}
