use super::task::DurableEventDelivery;
use crate::CallFailure;
use axum::http::StatusCode;
use kxed_core::FailureClass;
use kxed_fabric::Reject;
use kxed_task::{TaskSpec, TaskSubmitError};

/// `emit_durable` 的失败。`Submit` 原样带出 Task 接纳的错误；`CommitUnknown` 与 `PartiallyAdmitted` 只有带上
/// `.key(..)` 用同一个 key 重发才不会让已接纳的订阅者再执行一次。
#[non_exhaustive]
#[derive(Debug)]
pub enum EmitDurableError {
    /// Task 运行在没有持久存储的显式内存模式。
    DurableStorageRequired,
    /// `.within(..)` 需要 SQL Task 存储；Redis 存储或应用自带的 store 不能加入调用方事务。
    TransactionUnsupported,
    Encode(Reject),
    Submit(TaskSubmitError),
    /// `admitted` 里的订阅者已接纳、会执行，之后的订阅者接纳失败；带同一个 `.key(..)` 重发只补投其余订阅者，
    /// 不带 key 的重发会让已接纳的再执行一次。
    PartiallyAdmitted {
        admitted: Vec<String>,
        error: TaskSubmitError,
    },
}

impl std::fmt::Display for EmitDurableError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DurableStorageRequired => formatter
                .write_str("durable events need persistent Task storage; set tasks.storage.url"),
            Self::TransactionUnsupported => formatter.write_str(
                "emit_durable(..).within(..) needs SQL Task storage on the same database as the transaction; drop .within(..) or set tasks.storage.url to that database",
            ),
            Self::Encode(Reject::TooLarge) => write!(
                formatter,
                "durable event is too large: each delivery record (payload, event name and subscriber name) must fit the Task input limit, the smaller of {} bytes and tasks.ready.bytes, which is below the plain emit limit",
                DurableEventDelivery::MAX_ENCODED_INPUT_BYTES
            ),
            Self::Encode(reject) => {
                write!(formatter, "durable event could not be encoded: {reject:?}")
            }
            Self::Submit(error) => write!(
                formatter,
                "durable event delivery was not admitted: {error}"
            ),
            Self::PartiallyAdmitted { admitted, error } => write!(
                formatter,
                "durable event was admitted for {} before a later subscriber failed: {error}; resend with the same .key(..) to deliver only the rest",
                admitted.join(", ")
            ),
        }
    }
}

impl std::error::Error for EmitDurableError {}

impl CallFailure for EmitDurableError {
    fn code(&self) -> &'static str {
        match self {
            Self::DurableStorageRequired => "event_durable_storage_required",
            Self::TransactionUnsupported => "event_transaction_unsupported",
            Self::Encode(reject) => CallFailure::code(reject),
            Self::Submit(error) => CallFailure::code(error),
            Self::PartiallyAdmitted { .. } => "event_partially_admitted",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Encode(reject) => CallFailure::class(reject),
            Self::Submit(error) => CallFailure::class(error),
            Self::PartiallyAdmitted { .. } => FailureClass::Indeterminate,
            Self::DurableStorageRequired | Self::TransactionUnsupported => FailureClass::Settled,
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Encode(reject) => reject.may_have_executed(),
            Self::Submit(error) => error.may_have_executed(),
            Self::PartiallyAdmitted { .. } => true,
            Self::DurableStorageRequired | Self::TransactionUnsupported => false,
        }
    }
}

impl From<EmitDurableError> for crate::AppErr {
    fn from(error: EmitDurableError) -> Self {
        match error {
            EmitDurableError::Submit(error) => error.into(),
            EmitDurableError::Encode(reject) => reject.into(),
            EmitDurableError::PartiallyAdmitted { ref admitted, .. } => {
                let admitted = admitted.join(",");
                kxed_core::app_err_of(&error, StatusCode::GATEWAY_TIMEOUT)
                    .with_detail("admitted", admitted)
            }
            error => kxed_core::app_err_of(&error, StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
}

pub(super) fn submit_error(error: TaskSubmitError) -> EmitDurableError {
    match error {
        TaskSubmitError::TransactionUnsupported => EmitDurableError::TransactionUnsupported,
        error => EmitDurableError::Submit(error),
    }
}
