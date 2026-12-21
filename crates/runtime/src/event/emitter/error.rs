#[cfg(feature = "task")]
use crate::event::EmitError;
use crate::event::Reject;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

/// [`RuntimeEventEmitter`](super::RuntimeEventEmitter) 统一事件发射错误。
#[non_exhaustive]
#[derive(Debug)]
pub enum RuntimeEmitError {
    /// 处于 `#[on(E, every_process)]` 来源内，禁止放大重发。
    ForbiddenOrigin { event: &'static str },
    /// 事件级联跳数达到上限，拦截循环放大。
    MaxHopsExceeded {
        event: &'static str,
        depth: u8,
        limit: u8,
    },
    /// 事件存在 `#[on(E, durable)]` 订阅者，但未启用或未配置持久化 Task 存储。
    DurableStorageRequired { event: &'static str },
    /// 事务内发射需要 `task-sql` 与同库 SQL Task 存储。
    TransactionUnsupported { event: &'static str },
    /// 载荷编码失败或超限。
    Encode(Reject),
    /// 进程内 / 集群扇出拒收。
    Emit(Reject),
    /// 持久投递任务接纳失败（启用 `task` 特性时携带完整 [`EmitError`]）。
    #[cfg(feature = "task")]
    Durable(Box<EmitError>),
}

impl std::fmt::Display for RuntimeEmitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ForbiddenOrigin { event } => write!(
                formatter,
                "emitting {event} is refused inside an #[on(.., every_process)] handler to prevent cluster amplification"
            ),
            Self::MaxHopsExceeded {
                event,
                depth,
                limit,
            } => write!(
                formatter,
                "emitting {event} exceeded the event hop limit ({depth} >= {limit}); break the subscriber cycle or raise event.max_hops"
            ),
            Self::DurableStorageRequired { event } => write!(
                formatter,
                "event {event} has #[on(E, durable)] subscribers but persistent Task storage is unavailable"
            ),
            Self::TransactionUnsupported { event } => write!(
                formatter,
                "transactional emit of {event} requires SQL Task storage on the same database"
            ),
            Self::Encode(reject) => write!(formatter, "event could not be encoded: {reject}"),
            Self::Emit(reject) => write!(formatter, "event was not accepted: {reject}"),
            #[cfg(feature = "task")]
            Self::Durable(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for RuntimeEmitError {}

impl CallFailure for RuntimeEmitError {
    fn code(&self) -> &'static str {
        match self {
            Self::ForbiddenOrigin { .. } => "task_origin_forbidden",
            Self::MaxHopsExceeded { .. } => "event_max_hops_exceeded",
            Self::DurableStorageRequired { .. } => "event_durable_storage_required",
            Self::TransactionUnsupported { .. } => "event_transaction_unsupported",
            Self::Encode(reject) | Self::Emit(reject) => CallFailure::code(reject),
            #[allow(unreachable_patterns)]
            other => durable_failure_code(other),
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::ForbiddenOrigin { .. }
            | Self::MaxHopsExceeded { .. }
            | Self::DurableStorageRequired { .. }
            | Self::TransactionUnsupported { .. } => FailureClass::Settled,
            Self::Encode(reject) | Self::Emit(reject) => CallFailure::class(reject),
            #[cfg(feature = "task")]
            Self::Durable(error) => CallFailure::class(error.as_ref()),
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::ForbiddenOrigin { .. }
            | Self::MaxHopsExceeded { .. }
            | Self::DurableStorageRequired { .. }
            | Self::TransactionUnsupported { .. } => false,
            Self::Encode(reject) | Self::Emit(reject) => reject.may_have_executed(),
            #[cfg(feature = "task")]
            Self::Durable(error) => error.may_have_executed(),
        }
    }
}

#[cfg(feature = "task")]
fn durable_failure_code(error: &RuntimeEmitError) -> &'static str {
    match error {
        RuntimeEmitError::Durable(inner) => CallFailure::code(inner.as_ref()),
        _ => "event_unavailable",
    }
}

#[cfg(not(feature = "task"))]
fn durable_failure_code(_error: &RuntimeEmitError) -> &'static str {
    "event_unavailable"
}

impl From<RuntimeEmitError> for AppErr {
    fn from(error: RuntimeEmitError) -> Self {
        match error {
            RuntimeEmitError::Encode(reject) | RuntimeEmitError::Emit(reject) => reject.into(),
            #[cfg(feature = "task")]
            RuntimeEmitError::Durable(inner) => (*inner).into(),
            error => kxed_core::call_failure_error_of(&error, StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
}

#[cfg(feature = "task")]
impl From<EmitError> for RuntimeEmitError {
    fn from(error: EmitError) -> Self {
        match error {
            EmitError::MaxHopsExceeded {
                event,
                depth,
                limit,
            } => Self::MaxHopsExceeded {
                event,
                depth,
                limit,
            },
            EmitError::Encode(reject) => Self::Encode(reject),
            EmitError::Emit(reject) => Self::Emit(reject),
            other => Self::Durable(Box::new(other)),
        }
    }
}
