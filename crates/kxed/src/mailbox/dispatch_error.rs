use super::dispatch_wire::{DISPATCH_TIMEOUT_PAYLOAD, SCHEMA_MISMATCH_PAYLOAD};
use crate::{AppErr, AskErr, AskHandlerError, Reject};
use axum::http::StatusCode;

/// 框架产生的 dispatch 错误一律带 code，业务 `AppErr` 不带 code 或自带 code，调用方据此区分两者。
pub(super) fn dispatch_failure(
    status: StatusCode,
    message: impl Into<String>,
    code: &'static str,
) -> AppErr {
    AppErr::new(status, message).with_code(code)
}

#[doc(hidden)]
pub fn dispatch_error_from_reject(reject: Reject) -> AppErr {
    let unavailable = |message: &'static str| {
        dispatch_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            message,
            "dispatch_unavailable",
        )
    };
    match reject {
        Reject::Busy => unavailable("dispatch busy"),
        Reject::Closed => unavailable("dispatch closed"),
        Reject::PeerDead => unavailable("dispatch peer is unavailable"),
        Reject::NoRoute => dispatch_failure(
            StatusCode::NOT_FOUND,
            "dispatch route was not found",
            "dispatch_no_route",
        ),
        Reject::TooLarge => dispatch_failure(
            StatusCode::PAYLOAD_TOO_LARGE,
            "dispatch payload is too large",
            "dispatch_too_large",
        ),
        Reject::Encode => dispatch_failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch payload cannot be encoded",
            "dispatch_encode",
        ),
        _ => unavailable("dispatch rejected"),
    }
}

pub(crate) fn app_error_from_ask(error: AskErr) -> AppErr {
    match error {
        AskErr::Busy => dispatch_error_from_reject(Reject::Busy),
        AskErr::Overloaded => dispatch_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "dispatch overloaded",
            "dispatch_unavailable",
        ),
        AskErr::Closed => dispatch_error_from_reject(Reject::Closed),
        AskErr::PeerDead => dispatch_error_from_reject(Reject::PeerDead),
        AskErr::NoRoute => dispatch_error_from_reject(Reject::NoRoute),
        // 请求帧在发出前已按帧上限判定，Ask 返回的 TooLarge 只可能来自 handler 执行后的应答。
        AskErr::TooLarge => dispatch_reply_undeliverable(),
        AskErr::Timeout => dispatch_timeout_error(),
        // 与超时同级：请求可能已被对端执行，HTTP 语义上同样是网关层无法确认结果。
        AskErr::Interrupted => dispatch_failure(
            StatusCode::BAD_GATEWAY,
            "dispatch was interrupted before a reply arrived",
            "dispatch_interrupted",
        ),
        // 对端在 handler 之前拒绝，调用未执行，可以安全重试。
        AskErr::Handler(bytes) if bytes.as_ref() == SCHEMA_MISMATCH_PAYLOAD => dispatch_failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "dispatch schema mismatch",
            "dispatch_unavailable",
        ),
        AskErr::Handler(bytes) if bytes.as_ref() == DISPATCH_TIMEOUT_PAYLOAD => {
            dispatch_timeout_error()
        }
        AskErr::Handler(bytes) => handler_failure(&bytes),
    }
}

/// 执行侧在 handler 之外失败（应答编码等）时回的文本；业务错误走 `DispatchReply::BusinessErr`，不经过这里。
fn handler_failure(bytes: &[u8]) -> AppErr {
    let code = if bytes == b"dispatch reply encode" {
        "dispatch_encode"
    } else {
        "dispatch_failed"
    };
    dispatch_failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        String::from_utf8_lossy(bytes),
        code,
    )
}

pub(super) fn dispatch_timeout_error() -> AppErr {
    dispatch_failure(
        StatusCode::GATEWAY_TIMEOUT,
        "dispatch timed out",
        "dispatch_timeout",
    )
}

pub(super) fn dispatch_panic_error() -> AppErr {
    dispatch_failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        "dispatch handler panicked",
        "dispatch_panic",
    )
}

/// handler 已执行、应答超出帧上限：与请求侧的 413 分开，调用方不会把它当成未执行而缩小参数重发。
fn dispatch_reply_undeliverable() -> AppErr {
    dispatch_failure(
        StatusCode::BAD_GATEWAY,
        "dispatch reply undeliverable",
        "dispatch_reply_undeliverable",
    )
}

/// 应答已从对端返回但解不开：handler 已经执行，与应答送不回同为网关错误，调用方不应盲目重试。
#[doc(hidden)]
pub fn dispatch_reply_undecodable() -> AppErr {
    dispatch_failure(
        StatusCode::BAD_GATEWAY,
        "dispatch reply undecodable",
        "dispatch_reply_undecodable",
    )
}

/// 与远端 `AskErr::Handler` 经 `app_error_from_ask` 得到的错误相同。
pub(super) fn local_handler_error(error: AskHandlerError) -> AppErr {
    match error {
        AskHandlerError::Handler(bytes) => handler_failure(&bytes),
        AskHandlerError::TooLarge => dispatch_reply_undeliverable(),
    }
}
