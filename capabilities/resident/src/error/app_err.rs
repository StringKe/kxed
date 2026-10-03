use super::{ResidentCallError, ResidentError};
use kxed_core::{AppErr, StatusCode};
use std::convert::Infallible;

/// 503 只给确定没进 handler 的结局；owner 可能已执行的结局是 504 或 502，
/// 调用方不能凭状态码盲目重发。业务与激活错误按业务自己的转换透传。
impl<E: Into<AppErr>> From<ResidentCallError<E>> for AppErr {
    fn from(error: ResidentCallError<E>) -> Self {
        let fault = match framework_fault(error) {
            Ok(fault) => fault,
            Err(business) => return business.into(),
        };
        let message = fault.to_string();
        let (status, code) = match fault {
            ResidentCallError::Unavailable => {
                (StatusCode::SERVICE_UNAVAILABLE, "resident_unavailable")
            }
            ResidentCallError::Busy => (StatusCode::SERVICE_UNAVAILABLE, "resident_busy"),
            ResidentCallError::Superseded => {
                (StatusCode::SERVICE_UNAVAILABLE, "resident_superseded")
            }
            ResidentCallError::Closed => (StatusCode::SERVICE_UNAVAILABLE, "resident_closed"),
            ResidentCallError::Timeout => (StatusCode::GATEWAY_TIMEOUT, "resident_timeout"),
            ResidentCallError::Interrupted => (StatusCode::BAD_GATEWAY, "resident_interrupted"),
            ResidentCallError::ReplyUndeliverable => {
                (StatusCode::BAD_GATEWAY, "resident_reply_undeliverable")
            }
            ResidentCallError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "resident_too_large"),
            ResidentCallError::Codec => (StatusCode::INTERNAL_SERVER_ERROR, "resident_codec"),
            ResidentCallError::NotRegistered => {
                (StatusCode::INTERNAL_SERVER_ERROR, "resident_not_registered")
            }
            ResidentCallError::Panic => (StatusCode::INTERNAL_SERVER_ERROR, "resident_panic"),
            ResidentCallError::Business(never) | ResidentCallError::Activate(never) => {
                match never {}
            }
        };
        AppErr::new(status, message).with_code(code)
    }
}

/// 剥出框架结局，使其 `Display` 不再要求业务错误类型实现 `Display`。
fn framework_fault<E>(error: ResidentCallError<E>) -> Result<ResidentCallError<Infallible>, E> {
    Ok(match error {
        ResidentCallError::Business(error) | ResidentCallError::Activate(error) => {
            return Err(error)
        }
        ResidentCallError::Unavailable => ResidentCallError::Unavailable,
        ResidentCallError::Busy => ResidentCallError::Busy,
        ResidentCallError::Superseded => ResidentCallError::Superseded,
        ResidentCallError::Timeout => ResidentCallError::Timeout,
        ResidentCallError::Interrupted => ResidentCallError::Interrupted,
        ResidentCallError::TooLarge => ResidentCallError::TooLarge,
        ResidentCallError::Codec => ResidentCallError::Codec,
        ResidentCallError::ReplyUndeliverable => ResidentCallError::ReplyUndeliverable,
        ResidentCallError::NotRegistered => ResidentCallError::NotRegistered,
        ResidentCallError::Closed => ResidentCallError::Closed,
        ResidentCallError::Panic => ResidentCallError::Panic,
    })
}

impl From<ResidentError> for AppErr {
    fn from(error: ResidentError) -> Self {
        let (status, code) = match error {
            ResidentError::Closed => (StatusCode::SERVICE_UNAVAILABLE, "resident_closed"),
            ResidentError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "resident_unavailable"),
            ResidentError::Busy => (StatusCode::SERVICE_UNAVAILABLE, "resident_busy"),
            ResidentError::NotRegistered => {
                (StatusCode::INTERNAL_SERVER_ERROR, "resident_not_registered")
            }
        };
        AppErr::new(status, error.to_string()).with_code(code)
    }
}
