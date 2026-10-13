use crate::HttpResponse;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

/// 一次出站 HTTP 调用的失败。`Display` 带方法、上游 host 与 path（不含 query），供日志定位；
/// 转成 [`AppErr`] 时响应体只用固定文案，上游地址不发给客户端。
#[derive(Debug, thiserror::Error)]
pub enum OutboundErr {
    /// URL、header 或 body 无法组成请求，没有发出。
    #[error("outbound request {target} is invalid: {reason}")]
    InvalidRequest { target: String, reason: String },
    /// DNS 解析、建连或 TLS 握手失败，请求没有发出。
    #[error("outbound request {target} could not connect")]
    Connect { target: String },
    /// 调用方的剩余期限在发出前已经用完。
    #[error("outbound request {target} was not sent: the caller's deadline has passed")]
    DeadlineExceeded { target: String },
    /// 请求已发出、在期限内没有收完回包，对方可能已经执行。
    #[error("outbound request {target} timed out")]
    Timeout { target: String },
    /// 请求发出后连接中断或回包读取失败。
    #[error("outbound request {target} failed while transferring")]
    Transfer { target: String },
    /// 对方回了 4xx 或 5xx；回包原样保留在 `response` 里。
    #[error("outbound request {target} answered {}", .response.status())]
    Status {
        target: String,
        response: Box<HttpResponse>,
    },
    /// 回包超过 [`MAX_RESPONSE_BYTES`](crate::MAX_RESPONSE_BYTES)。
    #[error("outbound request {target} returned more than {limit} bytes")]
    TooLarge { target: String, limit: usize },
    /// 回包不是期望的 JSON 结构。
    #[error("outbound request {target} returned an unexpected body: {reason}")]
    Decode { target: String, reason: String },
    /// `HttpFake::prevent_stray` 之后没有路由匹配这次请求。
    #[error(
        "outbound request {target} matches no HttpFake route and stray requests are prevented"
    )]
    Stray { target: String },
}

impl OutboundErr {
    /// 对方回的状态码；只有 [`OutboundErr::Status`] 有。
    pub fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Status { response, .. } => Some(response.status()),
            _ => None,
        }
    }

    /// 对方的回包；只有 [`OutboundErr::Status`] 有，可以读取上游的错误体。
    pub fn response(&self) -> Option<&HttpResponse> {
        match self {
            Self::Status { response, .. } => Some(response),
            _ => None,
        }
    }

    /// `Method host/path`，不含 query 与凭据。
    pub fn target(&self) -> &str {
        match self {
            Self::InvalidRequest { target, .. }
            | Self::Connect { target }
            | Self::DeadlineExceeded { target }
            | Self::Timeout { target }
            | Self::Transfer { target }
            | Self::Status { target, .. }
            | Self::TooLarge { target, .. }
            | Self::Decode { target, .. }
            | Self::Stray { target } => target,
        }
    }

    /// 转成 `AppErr` 时的状态码：`NotExecuted` 由 `app_err_of` 固定为 503，这里给出其余结局的状态。
    fn http_status(&self) -> StatusCode {
        match self {
            Self::InvalidRequest { .. } | Self::Stray { .. } => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Timeout { .. } => StatusCode::GATEWAY_TIMEOUT,
            Self::Status { response, .. } if response.status().is_client_error() => {
                response.status()
            }
            _ => StatusCode::BAD_GATEWAY,
        }
    }

    fn public_message(&self) -> &'static str {
        match self {
            Self::Connect { .. } | Self::DeadlineExceeded { .. } => {
                "upstream service is unavailable"
            }
            Self::Timeout { .. } | Self::Transfer { .. } => "upstream request did not complete",
            Self::Status { response, .. }
                if response.status() == StatusCode::SERVICE_UNAVAILABLE =>
            {
                "upstream service is unavailable"
            }
            Self::Status { response, .. } if response.status().is_server_error() => {
                "upstream service failed"
            }
            Self::Status { .. } => "upstream service rejected the request",
            Self::TooLarge { .. } | Self::Decode { .. } => {
                "upstream service returned an invalid response"
            }
            Self::InvalidRequest { .. } | Self::Stray { .. } => "internal error",
        }
    }
}

impl CallFailure for OutboundErr {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest { .. } => "outbound_invalid_request",
            Self::Connect { .. } => "outbound_unavailable",
            Self::DeadlineExceeded { .. } => "outbound_deadline_exceeded",
            Self::Timeout { .. } => "outbound_timeout",
            Self::Transfer { .. } => "outbound_transfer_failed",
            Self::Status { response, .. }
                if response.status() == StatusCode::SERVICE_UNAVAILABLE =>
            {
                "outbound_unavailable"
            }
            Self::Status { response, .. } if response.status().is_server_error() => {
                "outbound_server_error"
            }
            Self::Status { .. } => "outbound_rejected",
            Self::TooLarge { .. } => "outbound_response_too_large",
            Self::Decode { .. } => "outbound_invalid_response",
            Self::Stray { .. } => "outbound_stray_request",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Connect { .. } | Self::DeadlineExceeded { .. } => FailureClass::NotExecuted,
            Self::Timeout { .. } | Self::Transfer { .. } => FailureClass::Indeterminate,
            Self::Status { response, .. } if response.status().is_server_error() => {
                FailureClass::of_status(response.status())
            }
            Self::InvalidRequest { .. }
            | Self::Status { .. }
            | Self::TooLarge { .. }
            | Self::Decode { .. }
            | Self::Stray { .. } => FailureClass::Settled,
        }
    }

    /// 2xx 回包过大或解不开时对方已经执行完；4xx 是对方拒绝，按没有执行处理。
    fn may_have_executed(&self) -> bool {
        match self {
            Self::TooLarge { .. } | Self::Decode { .. } => true,
            _ => self.class() == FailureClass::Indeterminate,
        }
    }
}

/// 状态码按 `docs/SPEC.md` 出站 HTTP 一行：未发出与上游 503 转 503，超时转 504，上游其余 5xx 与坏回包转 502，上游 4xx 原样转出。
impl From<OutboundErr> for AppErr {
    fn from(error: OutboundErr) -> Self {
        tracing::warn!(error = %error, code = error.code(), "outbound HTTP call failed");
        let status = kxed_core::call_failure_status(&error, error.http_status());
        AppErr::new(status, error.public_message())
            .with_code(error.code())
            .with_failure(&error)
    }
}
