use kxed::axum::http::StatusCode;
use kxed::axum::response::{IntoResponse, Response};
use kxed::prelude::*;
use kxed::{CallFailure, FailureClass};

/// 业务错误与框架错误共用一个类型：业务变体由执行进程原样送回，`Dispatch` 由调用进程从 `DispatchError` 转来。
/// 业务变体缺省是 `settled` 且可能已执行（函数跑过才返回它），`Dispatch` 沿用 `DispatchError` 自己的分类。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, CallFailure)]
pub(crate) enum QuoteError {
    #[call_failure(code = "unknown_sku")]
    UnknownSku(String),
    #[call_failure(code = "invalid_quantity")]
    InvalidQuantity { max: u32 },
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}

impl std::fmt::Display for QuoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSku(sku) => write!(f, "sku {sku} is not in the catalog"),
            Self::InvalidQuantity { max } => write!(f, "quantity must be between 1 and {max}"),
            Self::Dispatch(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for QuoteError {}

impl QuoteError {
    pub(crate) fn status(&self) -> StatusCode {
        match self {
            Self::UnknownSku(_) => StatusCode::NOT_FOUND,
            Self::InvalidQuantity { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Dispatch(error) => AppErr::from(*error).status(),
        }
    }
}

/// 网关重试用完或不该重试时的最终答复。
pub(crate) struct QuoteFailure {
    pub error: QuoteError,
    pub attempts: u32,
}

#[derive(Serialize)]
struct FailureBody {
    error: &'static str,
    message: String,
    retry: FailureClass,
    attempts: u32,
}

impl IntoResponse for QuoteFailure {
    fn into_response(self) -> Response {
        let body = FailureBody {
            error: self.error.code(),
            message: self.error.to_string(),
            retry: self.error.class(),
            attempts: self.attempts,
        };
        (self.error.status(), Json(body)).into_response()
    }
}
