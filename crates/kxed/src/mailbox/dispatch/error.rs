use super::wire::{DISPATCH_TIMEOUT_PAYLOAD, SCHEMA_MISMATCH_PAYLOAD};
use crate::{AppErr, CallFailure};
use kxed_core::http::StatusCode;
use kxed_core::{FailureClass, call_failure_error_of};
use kxed_runtime::fabric::{AskError, AskHandlerError, Reject};
use serde::{Deserialize, Serialize};

/// `#[dispatch]` 调用在选路、传输、编解码或执行侧收口时的失败；函数自己的 `Err(E)` 不经过它。
/// 错误类型 `E` 需要 `From<DispatchError>`，`E = AppErr` 时按 [`From<DispatchError> for AppErr`] 得到带 code 的 HTTP 错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DispatchError {
    /// 选中的执行进程拒收（繁忙、停机、对端离开或版本不符），调用确定没有执行。
    Unavailable,
    /// 此刻集群里没有接纳新工作的执行进程（执行进程尚未加入、全部离开或在 drain），调用确定没有执行；
    /// 执行进程加入后重发即可成功，与 `Reject::NoRoute`（目标不存在，404）不是同一种结局。
    NoExecutor,
    TooLarge,
    /// 参数类型本身无法编码。
    Encode,
    /// 执行侧解不开参数，在 handler 之前拒绝。
    Decode,
    NotRegistered,
    Timeout,
    Interrupted,
    ReplyUndeliverable,
    ReplyUndecodable,
    /// handler 已返回，但应答无法编码。
    ReplyEncode,
    Panic,
    /// 执行侧在 handler 之外失败。
    Failed,
}

impl DispatchError {
    fn status(self) -> StatusCode {
        match self {
            Self::Unavailable | Self::NoExecutor => StatusCode::SERVICE_UNAVAILABLE,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Timeout => StatusCode::GATEWAY_TIMEOUT,
            Self::Interrupted | Self::ReplyUndeliverable | Self::ReplyUndecodable => {
                StatusCode::BAD_GATEWAY
            }
            Self::Encode
            | Self::Decode
            | Self::NotRegistered
            | Self::ReplyEncode
            | Self::Panic
            | Self::Failed => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl std::fmt::Display for DispatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "dispatch unavailable",
            Self::NoExecutor => "no process accepts dispatch work",
            Self::TooLarge => "dispatch payload is too large",
            Self::Encode => "dispatch argument encode",
            Self::Decode => "dispatch argument decode",
            Self::NotRegistered => "no dispatch handler",
            Self::Timeout => "dispatch timed out",
            Self::Interrupted => "dispatch was interrupted before a reply arrived",
            Self::ReplyUndeliverable => "dispatch reply undeliverable",
            Self::ReplyUndecodable => "dispatch reply undecodable",
            Self::ReplyEncode => "dispatch reply encode",
            Self::Panic => "dispatch handler panicked",
            Self::Failed => "dispatch handler failed",
        })
    }
}

impl std::error::Error for DispatchError {}

impl CallFailure for DispatchError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "dispatch_unavailable",
            Self::NoExecutor => "dispatch_no_executor",
            Self::TooLarge => "dispatch_too_large",
            Self::Encode => "dispatch_encode_failed",
            Self::Decode => "dispatch_decode_failed",
            Self::NotRegistered => "dispatch_not_registered",
            Self::Timeout => "dispatch_timeout",
            Self::Interrupted => "dispatch_interrupted",
            Self::ReplyUndeliverable => "dispatch_reply_undeliverable",
            Self::ReplyUndecodable => "dispatch_reply_undecodable",
            Self::ReplyEncode => "dispatch_reply_encode_failed",
            Self::Panic => "dispatch_panic",
            Self::Failed => "dispatch_failed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable | Self::NoExecutor => FailureClass::NotExecuted,
            Self::TooLarge | Self::Encode | Self::Decode | Self::NotRegistered => {
                FailureClass::Settled
            }
            Self::Timeout
            | Self::Interrupted
            | Self::ReplyUndeliverable
            | Self::ReplyUndecodable
            | Self::ReplyEncode
            | Self::Panic
            | Self::Failed => FailureClass::Indeterminate,
        }
    }
}

impl From<DispatchError> for AppErr {
    fn from(error: DispatchError) -> Self {
        call_failure_error_of(&error, error.status())
    }
}

#[doc(hidden)]
pub fn dispatch_error_from_reject(reject: Reject) -> DispatchError {
    match reject {
        Reject::NoRoute => DispatchError::NoExecutor,
        Reject::TooLarge => DispatchError::TooLarge,
        Reject::Encode => DispatchError::Encode,
        _ => DispatchError::Unavailable,
    }
}

pub(crate) fn dispatch_error_from_ask(error: AskError) -> DispatchError {
    match error {
        AskError::Busy | AskError::Overloaded | AskError::Closed | AskError::PeerDead => {
            DispatchError::Unavailable
        }
        AskError::NoRoute => DispatchError::NoExecutor,
        // 请求帧在发出前已按帧上限判定，Ask 返回的 TooLarge 只可能来自 handler 执行后的应答。
        AskError::TooLarge => DispatchError::ReplyUndeliverable,
        AskError::Timeout => DispatchError::Timeout,
        AskError::Interrupted => DispatchError::Interrupted,
        // 对端在 handler 之前拒绝，调用未执行，可以安全重试。
        AskError::Handler(bytes) if bytes.as_ref() == SCHEMA_MISMATCH_PAYLOAD => {
            DispatchError::Unavailable
        }
        AskError::Handler(bytes) if bytes.as_ref() == DISPATCH_TIMEOUT_PAYLOAD => {
            DispatchError::Timeout
        }
        AskError::Handler(bytes) => handler_failure(&bytes),
    }
}

/// 执行侧在 handler 之外失败（应答编码等）时回的文本；业务错误走 `DispatchReply::BusinessErr`，不经过这里。
fn handler_failure(bytes: &[u8]) -> DispatchError {
    match bytes {
        b"dispatch reply encode" => return DispatchError::ReplyEncode,
        b"decode" => return DispatchError::Decode,
        _ => {}
    }
    tracing::warn!(error = %String::from_utf8_lossy(bytes), "dispatch failed outside the handler");
    DispatchError::Failed
}

/// 与远端 `AskError::Handler` 经 `dispatch_error_from_ask` 得到的错误相同。
pub(super) fn local_handler_error(error: AskHandlerError) -> DispatchError {
    match error {
        AskHandlerError::Handler(bytes) => handler_failure(&bytes),
        AskHandlerError::TooLarge => DispatchError::ReplyUndeliverable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HTTP 状态、code 与重发分类是同一张表，任一列漂移都会让调用方误判是否可以重发。
    #[test]
    fn every_dispatch_error_maps_to_one_status_code_and_class() {
        use DispatchError::*;
        use FailureClass::*;
        let table = [
            (Unavailable, 503, "dispatch_unavailable", NotExecuted),
            (NoExecutor, 503, "dispatch_no_executor", NotExecuted),
            (TooLarge, 413, "dispatch_too_large", Settled),
            (Encode, 500, "dispatch_encode_failed", Settled),
            (Decode, 500, "dispatch_decode_failed", Settled),
            (NotRegistered, 500, "dispatch_not_registered", Settled),
            (Timeout, 504, "dispatch_timeout", Indeterminate),
            (Interrupted, 502, "dispatch_interrupted", Indeterminate),
            (
                ReplyUndeliverable,
                502,
                "dispatch_reply_undeliverable",
                Indeterminate,
            ),
            (
                ReplyUndecodable,
                502,
                "dispatch_reply_undecodable",
                Indeterminate,
            ),
            (
                ReplyEncode,
                500,
                "dispatch_reply_encode_failed",
                Indeterminate,
            ),
            (Panic, 500, "dispatch_panic", Indeterminate),
            (Failed, 500, "dispatch_failed", Indeterminate),
        ];
        for (error, status, code, class) in table {
            let app = AppErr::from(error);
            assert_eq!(app.status().as_u16(), status, "{error:?}");
            assert_eq!(app.code(), Some(code), "{error:?}");
            assert_eq!(app.to_string(), error.to_string(), "{error:?}");
            assert_eq!(error.class(), class, "{error:?}");
            assert_eq!(
                class == FailureClass::NotExecuted,
                status == 503,
                "{error:?}"
            );
            assert_eq!(
                (CallFailure::class(&app), app.may_have_executed()),
                (class, error.may_have_executed()),
                "{error:?}"
            );
            let response =
                kxed_core::http::response::IntoResponse::into_response(AppErr::from(error));
            let retry_after = response.headers().get(kxed_core::http::header::RETRY_AFTER);
            assert_eq!(
                retry_after.map(|value| value.as_bytes()),
                (status == 503).then_some(b"1".as_slice()),
                "{error:?}"
            );
        }
    }

    /// 选路层的 `NoRoute` 在 dispatch 里只表示此刻没有执行进程，执行进程加入后重发会成功，不能沿用 404 Settled。
    #[test]
    fn a_missing_executor_is_not_executed_unlike_a_missing_delivery_route() {
        for error in [
            dispatch_error_from_reject(Reject::NoRoute),
            dispatch_error_from_ask(AskError::NoRoute),
        ] {
            assert_eq!(error, DispatchError::NoExecutor);
            assert_eq!(error.class(), FailureClass::NotExecuted);
            assert_eq!(
                AppErr::from(error).status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        assert_eq!(Reject::NoRoute.class(), FailureClass::Settled);
        assert_eq!(
            AppErr::from(Reject::NoRoute).status(),
            StatusCode::NOT_FOUND
        );
    }
}
