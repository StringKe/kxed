use kxed::axum::http::StatusCode;
use kxed::axum::response::{IntoResponse, Response};
use kxed::prelude::*;

/// 业务错误与框架错误共用一个类型：业务变体由执行进程原样送回，`Dispatch` 由调用进程从 `AppErr` 转来。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) enum QuoteError {
    UnknownSku(String),
    InvalidQuantity {
        max: u32,
    },
    Dispatch {
        status: u16,
        code: Option<String>,
        message: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(crate = "kxed::serde", rename_all = "snake_case")]
pub(crate) enum Retry {
    /// 函数没有执行，原样重发不会重复副作用。
    Safe,
    /// 函数可能已经执行，只有幂等调用可以重发。
    IfIdempotent,
    Never,
}

impl From<AppErr> for QuoteError {
    fn from(error: AppErr) -> Self {
        Self::Dispatch {
            status: error.status().as_u16(),
            code: error.code().map(str::to_owned),
            message: error.to_string(),
        }
    }
}

impl QuoteError {
    pub(crate) fn code(&self) -> &str {
        match self {
            Self::UnknownSku(_) => "unknown_sku",
            Self::InvalidQuantity { .. } => "invalid_quantity",
            Self::Dispatch { code, .. } => code.as_deref().unwrap_or("dispatch_failed"),
        }
    }

    pub(crate) fn status(&self) -> StatusCode {
        match self {
            Self::UnknownSku(_) => StatusCode::NOT_FOUND,
            Self::InvalidQuantity { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Dispatch { status, .. } => {
                StatusCode::from_u16(*status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }

    pub(crate) fn retry(&self) -> Retry {
        match self.code() {
            "dispatch_unavailable" => Retry::Safe,
            "dispatch_timeout" | "dispatch_interrupted" => Retry::IfIdempotent,
            _ => Retry::Never,
        }
    }

    fn message(&self) -> String {
        match self {
            Self::UnknownSku(sku) => format!("sku {sku} is not in the catalog"),
            Self::InvalidQuantity { max } => format!("quantity must be between 1 and {max}"),
            Self::Dispatch { message, .. } => message.clone(),
        }
    }
}

/// 网关重试用完或不该重试时的最终答复。
pub(crate) struct QuoteFailure {
    pub error: QuoteError,
    pub attempts: u32,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
struct FailureBody<'a> {
    error: &'a str,
    message: String,
    retry: Retry,
    attempts: u32,
}

impl IntoResponse for QuoteFailure {
    fn into_response(self) -> Response {
        let body = FailureBody {
            error: self.error.code(),
            message: self.error.message(),
            retry: self.error.retry(),
            attempts: self.attempts,
        };
        (self.error.status(), Json(body)).into_response()
    }
}
