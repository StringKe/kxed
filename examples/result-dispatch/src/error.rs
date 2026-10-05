use kxed::axum::http::StatusCode;
use kxed::axum::response::{IntoResponse, Response};
use kxed::prelude::*;
use kxed::{CallFailure, FailureClass};

/// 业务错误与框架错误共用一个类型：业务变体由执行进程原样送回，`Dispatch` 由调用进程从 `DispatchError` 转来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum QuoteError {
    UnknownSku(String),
    InvalidQuantity { max: u32 },
    Dispatch(DispatchError),
}

impl From<DispatchError> for QuoteError {
    fn from(error: DispatchError) -> Self {
        Self::Dispatch(error)
    }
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

/// 业务错误是函数执行后的确定结局，重发得到同一结果；框架错误按 `DispatchError` 自己的分类。
impl CallFailure for QuoteError {
    fn code(&self) -> &'static str {
        match self {
            Self::UnknownSku(_) => "unknown_sku",
            Self::InvalidQuantity { .. } => "invalid_quantity",
            Self::Dispatch(error) => error.code(),
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Dispatch(error) => error.class(),
            Self::UnknownSku(_) | Self::InvalidQuantity { .. } => FailureClass::Settled,
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Dispatch(error) => error.may_have_executed(),
            Self::UnknownSku(_) | Self::InvalidQuantity { .. } => true,
        }
    }
}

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
