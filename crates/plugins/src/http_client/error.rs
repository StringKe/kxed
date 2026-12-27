use crate::http_client::HttpResponse;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::time::Duration;

/// 一次出站 HTTP 调用的失败。`Display` 带方法、上游 host 与 path（不含 query），供日志定位；转成 [`AppErr`] 时响应体只用固定文案，上游地址不发给客户端。
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum HttpClientError {
    /// URL、header 或 body 无法组成请求，没有发出。
    #[error("outbound request {target} is invalid: {reason}")]
    InvalidRequest { target: String, reason: String },
    /// DNS 解析、建连或 TLS 握手失败，请求没有发出。
    #[error("outbound request {target} could not connect")]
    Connect { target: String },
    /// 这次调用经 `only_public_targets()` 发出，目标地址不是公网地址，请求没有发出。
    #[error("outbound request {target} was not sent: the target address is not public")]
    PrivateTarget { target: String },
    /// 只由 `http_client.only_public_targets` 打开过滤，目标地址不是公网地址，请求没有发出；多半是配置的上游解析到了内网。
    #[error(
        "outbound request {target} was not sent: http_client.only_public_targets is on and the target address is not public"
    )]
    PrivateUpstream { target: String },
    /// 调用方的剩余期限在发出前已经用完。
    #[error("outbound request {target} was not sent: the caller's deadline has passed")]
    DeadlineExceeded { target: String },
    /// 本进程在途的出站请求已达 `http_client.max_in_flight`，这次尝试的期限内没等到名额，请求没有发出。
    #[error(
        "outbound request {target} was not sent: http_client.max_in_flight requests are already in flight"
    )]
    Busy { target: String },
    /// 请求已发出、在期限内没有收完回包，对方可能已经执行。
    #[error("outbound request {target} timed out")]
    Timeout { target: String },
    /// 请求发出后连接中断或回包读取失败。
    #[error("outbound request {target} failed while transferring")]
    Transfer { target: String },
    /// 对方回了 4xx 或 5xx，或者要求 2xx 的 `receive_json`、`receive_text` 收到了没有跟随的 3xx；回包原样保留在 `response` 里。
    #[error("outbound request {target} answered {}", .response.status())]
    Status {
        target: String,
        response: Box<HttpResponse>,
    },
    /// 2xx 回包超过 [`MAX_RESPONSE_BYTES`](crate::http_client::MAX_RESPONSE_BYTES)；其余状态的回包截到上限，按状态码分类。
    #[error("outbound request {target} returned more than {limit} bytes")]
    TooLarge { target: String, limit: usize },
    /// 回包不是期望的 JSON 结构；`status` 是该回包的状态码，只有 2xx 表示对方已经执行，其余状态按同一状态的 [`HttpClientError::Status`] 分类。
    #[error("outbound request {target} returned an unexpected {status} body: {reason}")]
    Decode {
        target: String,
        status: StatusCode,
        reason: String,
    },
    /// `HttpFake` 没有路由匹配这次请求，且没有 `allow_stray`。
    #[error("outbound request {target} matches no HttpFake route; call allow_stray() to send it")]
    Stray { target: String },
    /// 目标级熔断器处于打开或半开饱和态，本次请求没有发出。
    #[error("outbound request {target} was not sent: target circuit breaker is open")]
    CircuitOpen {
        target: String,
        retry_after: Duration,
    },
}

impl HttpClientError {
    /// 对方回的状态码；只有 [`HttpClientError::Status`] 有。
    pub fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Status { response, .. } => Some(response.status()),
            _ => None,
        }
    }

    /// 对方的回包；只有 [`HttpClientError::Status`] 有，可以读取上游的错误体。
    pub fn response(&self) -> Option<&HttpResponse> {
        match self {
            Self::Status { response, .. } => Some(response),
            _ => None,
        }
    }

    /// 上游 `Retry-After` 或熔断打开建议的等待时长。
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Status { response, .. } => response.retry_after(),
            Self::CircuitOpen { retry_after, .. } => Some(*retry_after),
            _ => None,
        }
    }

    /// `Method host/path`，不含 query 与凭据。
    pub fn target(&self) -> &str {
        match self {
            Self::InvalidRequest { target, .. }
            | Self::Connect { target }
            | Self::PrivateTarget { target }
            | Self::PrivateUpstream { target }
            | Self::DeadlineExceeded { target }
            | Self::Busy { target }
            | Self::Timeout { target }
            | Self::Transfer { target }
            | Self::Status { target, .. }
            | Self::TooLarge { target, .. }
            | Self::Decode { target, .. }
            | Self::Stray { target }
            | Self::CircuitOpen { target, .. } => target,
        }
    }

    /// 转成 `AppErr` 时的状态码：`NotExecuted` 由 `call_failure_error_of` 固定为 503，这里给出其余结局的状态。
    /// 上游的 4xx 是本服务调用失败，不是调用方的请求有错，统一 502，原状态码转出会被前端当成自己未登录或资源不存在。
    /// 显式 `only_public_targets()` 拒绝的是调用方提交的 URL，422；只由全局开关拒绝的多半是配置的上游，按部署问题 500。
    fn http_status(&self) -> StatusCode {
        match self {
            Self::PrivateTarget { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            Self::InvalidRequest { .. } | Self::Stray { .. } | Self::PrivateUpstream { .. } => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
            Self::Timeout { .. } => StatusCode::GATEWAY_TIMEOUT,
            _ => StatusCode::BAD_GATEWAY,
        }
    }

    fn public_message(&self) -> &'static str {
        match self {
            Self::Connect { .. }
            | Self::DeadlineExceeded { .. }
            | Self::Busy { .. }
            | Self::CircuitOpen { .. } => "upstream service is unavailable",
            Self::Timeout { .. } | Self::Transfer { .. } => "upstream request did not complete",
            Self::Status { response, .. } => match status_class(response.status()) {
                Some(FailureClass::NotExecuted) => "upstream service is unavailable",
                Some(_) => "upstream service failed",
                None => "upstream service rejected the request",
            },
            Self::TooLarge { .. } | Self::Decode { .. } => {
                "upstream service returned an invalid response"
            }
            Self::InvalidRequest { .. } | Self::Stray { .. } | Self::PrivateUpstream { .. } => {
                "internal error"
            }
            Self::PrivateTarget { .. } => "the target address is not allowed",
        }
    }
}

/// 建连阶段（含 DNS、TLS）失败时请求确定没有发出；之后的失败都可能已被对方执行。
pub(crate) fn sent_failure(target: &str, error: &reqwest::Error) -> HttpClientError {
    let target = target.to_owned();
    if error.is_connect() {
        HttpClientError::Connect { target }
    } else if error.is_timeout() {
        HttpClientError::Timeout { target }
    } else {
        HttpClientError::Transfer { target }
    }
}

/// 上游状态码的分类，`send` 的重试与 `HttpClientError` 共用：503、429、408 表示请求没有被处理，其余 5xx 结果未知，2xx、3xx 与其余 4xx 不重试（返回 `None`）。
pub(crate) fn status_class(status: StatusCode) -> Option<FailureClass> {
    match status {
        StatusCode::SERVICE_UNAVAILABLE
        | StatusCode::TOO_MANY_REQUESTS
        | StatusCode::REQUEST_TIMEOUT => Some(FailureClass::NotExecuted),
        status if status.is_server_error() => Some(FailureClass::of_status(status)),
        _ => None,
    }
}

impl CallFailure for HttpClientError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest { .. } => "http_client_invalid_request",
            Self::Connect { .. } => "http_client_unavailable",
            Self::PrivateTarget { .. } => "http_client_private_target_denied",
            Self::PrivateUpstream { .. } => "http_client_private_upstream_denied",
            Self::DeadlineExceeded { .. } => "http_client_deadline_exceeded",
            Self::Busy { .. } => "http_client_busy",
            Self::Timeout { .. } => "http_client_timeout",
            Self::Transfer { .. } => "http_client_transfer_failed",
            Self::Status { response, .. } => match response.status() {
                StatusCode::TOO_MANY_REQUESTS => "http_client_rate_limited",
                status => match status_class(status) {
                    Some(FailureClass::NotExecuted) => "http_client_unavailable",
                    Some(_) => "http_client_server_error",
                    None => "http_client_rejected",
                },
            },
            Self::TooLarge { .. } => "http_client_response_too_large",
            Self::Decode { .. } => "http_client_invalid_response",
            Self::Stray { .. } => "http_client_fake_route_not_found",
            Self::CircuitOpen { .. } => "http_client_circuit_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Connect { .. }
            | Self::DeadlineExceeded { .. }
            | Self::Busy { .. }
            | Self::CircuitOpen { .. } => FailureClass::NotExecuted,
            Self::Timeout { .. } | Self::Transfer { .. } => FailureClass::Indeterminate,
            Self::Status { response, .. } => {
                status_class(response.status()).unwrap_or(FailureClass::Settled)
            }
            Self::Decode { status, .. } => status_class(*status).unwrap_or(FailureClass::Settled),
            Self::InvalidRequest { .. }
            | Self::PrivateTarget { .. }
            | Self::PrivateUpstream { .. }
            | Self::TooLarge { .. }
            | Self::Stray { .. } => FailureClass::Settled,
        }
    }

    /// 2xx 回包过大或解不开时对方已经执行完；4xx 是对方拒绝，按没有执行处理。
    fn may_have_executed(&self) -> bool {
        match self {
            Self::TooLarge { .. } => true,
            Self::Decode { status, .. } if status.is_success() => true,
            _ => self.class() == FailureClass::Indeterminate,
        }
    }
}

/// 状态码按 `docs/reference/SPEC.md` 出站 HTTP 一行：未发出与上游 503、429、408 转 503（带上游的 `Retry-After`），超时转 504，上游其余 5xx、4xx 与坏回包转 502。
impl From<HttpClientError> for AppErr {
    fn from(error: HttpClientError) -> Self {
        tracing::warn!(error = %error, code = error.code(), "outbound HTTP call failed");
        let status = kxed_core::call_failure_status(&error, error.http_status());
        let retry_after = error.retry_after();
        let converted = AppErr::new(status, error.public_message())
            .with_code(error.code())
            .with_failure(&error);
        match retry_after {
            Some(after) if status == StatusCode::SERVICE_UNAVAILABLE => {
                converted.with_retry_after(after)
            }
            _ => converted,
        }
    }
}
