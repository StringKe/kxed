use super::{ResidentCallError, ResidentError};
use crate::ResidentIdError;
use kxed_core::{app_err_of, AppErr, CallFailure, FailureClass, StatusCode};

/// `activate` 失败时 `handle` 没有运行，能否重发只有业务知道：分类取业务错误自己的 `CallFailure`，
/// 与经 `?` 透传成 `AppErr` 的状态码同一结论（业务 503 即 `NotExecuted`，`CallRetry` 会重发）。
impl<E: CallFailure> CallFailure for ResidentCallError<E> {
    fn code(&self) -> &'static str {
        match self {
            Self::Business(_) => "resident_business",
            Self::Activate(_) => "resident_activate",
            Self::Unavailable => "resident_unavailable",
            Self::Busy => "resident_busy",
            Self::Superseded => "resident_superseded",
            Self::Closed => "resident_closed",
            Self::Timeout => "resident_timeout",
            Self::Interrupted => "resident_interrupted",
            Self::ReplyUndeliverable => "resident_reply_undeliverable",
            Self::TooLarge => "resident_too_large",
            Self::Codec => "resident_codec",
            Self::NotRegistered => "resident_not_registered",
            Self::Panic => "resident_panic",
        }
    }

    /// 业务错误已执行且结局已定，是 `Settled`；`may_have_executed` 仍为 true。
    fn class(&self) -> FailureClass {
        match self {
            Self::Business(_) => FailureClass::Settled,
            Self::Activate(error) => error.class(),
            _ if ResidentCallError::is_retryable(self) => FailureClass::NotExecuted,
            _ if ResidentCallError::may_have_executed(self) => FailureClass::Indeterminate,
            _ => FailureClass::Settled,
        }
    }

    fn retry_class(&self) -> FailureClass {
        match self {
            Self::Activate(error) => error.retry_class(),
            _ => self.class(),
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Activate(error) => error.may_have_executed(),
            _ => ResidentCallError::may_have_executed(self),
        }
    }
}

impl CallFailure for ResidentError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed => "resident_closed",
            Self::Unavailable => "resident_unavailable",
            Self::Busy => "resident_busy",
            Self::NotRegistered => "resident_not_registered",
        }
    }

    fn class(&self) -> FailureClass {
        if ResidentError::is_retryable(self) {
            FailureClass::NotExecuted
        } else {
            FailureClass::Settled
        }
    }
}

/// 503 只给确定没进 handler 的结局；owner 可能已执行的结局是 504、502 或 500，
/// 调用方不能凭状态码盲目重发。业务与激活错误按业务自己的转换透传，状态码不改写：
/// handler 提交副作用后再 `?` 到可重试错误时，要自己改成非 503。
impl<E: Into<AppErr>> From<ResidentCallError<E>> for AppErr {
    fn from(error: ResidentCallError<E>) -> Self {
        let fault = match framework_fault(error) {
            Ok(fault) => fault,
            Err(business) => return business.into(),
        };
        let permanent = match fault {
            ResidentCallError::Timeout => StatusCode::GATEWAY_TIMEOUT,
            ResidentCallError::Interrupted | ResidentCallError::ReplyUndeliverable => {
                StatusCode::BAD_GATEWAY
            }
            ResidentCallError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        app_err_of(&fault, permanent)
    }
}

/// 剥出框架结局，换成 `AppErr` 参数后分类与 `Display` 不再依赖业务错误类型。
fn framework_fault<E>(error: ResidentCallError<E>) -> Result<ResidentCallError<AppErr>, E> {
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
        app_err_of(&error, StatusCode::INTERNAL_SERVER_ERROR)
    }
}

/// 实体 id 多半来自路径参数，校验失败是请求本身的问题，handler 里 `ResidentId::new(id)?` 直接得到 400。
impl CallFailure for ResidentIdError {
    fn code(&self) -> &'static str {
        match self {
            Self::Empty | Self::TooLong { .. } => "resident_invalid_id",
        }
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

impl From<ResidentIdError> for AppErr {
    fn from(error: ResidentIdError) -> Self {
        app_err_of(&error, StatusCode::BAD_REQUEST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 滚动升级时旧 owner 不认识新类型、新版本或新消息名，handler 没有执行，
    /// 与 dispatch 的版本不符同口径：503（响应层补 `Retry-After`），`CallRetry` 会重发。
    #[test]
    fn a_remote_owner_without_the_registration_is_a_retryable_503() {
        let error = ResidentCallError::<AppErr>::NotRegistered;
        assert_eq!(error.class(), FailureClass::NotExecuted);
        assert!(ResidentCallError::is_retryable(&error));
        assert!(!ResidentCallError::may_have_executed(&error));
        let app = AppErr::from(error);
        assert_eq!(app.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(app.code(), Some("resident_not_registered"));
    }

    #[test]
    fn an_activation_failure_takes_the_class_of_the_business_error() {
        let cases = [
            (StatusCode::SERVICE_UNAVAILABLE, FailureClass::NotExecuted),
            (StatusCode::GATEWAY_TIMEOUT, FailureClass::Indeterminate),
            (StatusCode::NOT_FOUND, FailureClass::Settled),
        ];
        for (status, class) in cases {
            let error = ResidentCallError::Activate(AppErr::new(status, "activate failed"));
            assert_eq!(error.class(), class, "{status}");
            assert_eq!(CallFailure::code(&error), "resident_activate");
            assert_eq!(
                CallFailure::may_have_executed(&error),
                class == FailureClass::Indeterminate
            );
            assert_eq!(AppErr::from(error).status(), status);
        }
        let business =
            ResidentCallError::Business(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy"));
        assert_eq!(business.class(), FailureClass::Settled);
        assert!(CallFailure::may_have_executed(&business));
        let internal = ResidentCallError::Activate(AppErr::internal("database timed out"));
        assert_eq!(internal.class(), FailureClass::Settled);
        assert_eq!(internal.retry_class(), FailureClass::Indeterminate);
    }

    #[tokio::test]
    async fn call_retry_resends_an_activation_that_did_not_reach_the_handler() {
        let attempts = std::cell::Cell::new(0);
        let retried = kxed_core::CallRetry::new(3)
            .run(|| {
                attempts.set(attempts.get() + 1);
                let result = match attempts.get() {
                    1 => Err(ResidentCallError::Activate(AppErr::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "database unavailable",
                    ))),
                    _ => Ok(7),
                };
                std::future::ready(result)
            })
            .await
            .expect("the second activation succeeds");
        assert_eq!((retried.value, retried.attempts), (7, 2));
        let settled = kxed_core::CallRetry::new(3)
            .run(|| {
                std::future::ready(Err::<(), _>(ResidentCallError::Activate(AppErr::new(
                    StatusCode::NOT_FOUND,
                    "no such room",
                ))))
            })
            .await
            .expect_err("a settled activation failure is not resent");
        assert_eq!(settled.attempts, 1);
    }

    #[test]
    fn an_invalid_resident_id_is_a_settled_400() {
        let too_long = "r".repeat(crate::MAX_RESIDENT_ID_BYTES + 1);
        for error in [
            crate::ResidentId::new("").unwrap_err(),
            crate::ResidentId::new(too_long).unwrap_err(),
        ] {
            assert_eq!(error.class(), FailureClass::Settled);
            let message = error.to_string();
            let app = AppErr::from(error);
            assert_eq!(app.status(), StatusCode::BAD_REQUEST);
            assert_eq!(app.code(), Some("resident_invalid_id"));
            assert_eq!(app.to_string(), message);
        }
    }
}
