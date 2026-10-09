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
            Self::InvalidId(_) => "resident_invalid_id",
        }
    }

    /// `NotExecuted` 与映射为 503 的框架结局一致，比框架自动重试（只有 `Unavailable` 与 `Busy`）宽：
    /// `Superseded` 要业务决定是否重读状态，`Closed` 要换实例，`NotRegistered` 要等 owner 升级。
    /// 业务错误已执行且结局已定，是 `Settled`，`may_have_executed` 仍为 true。
    fn class(&self) -> FailureClass {
        match self {
            Self::Activate(error) => error.class(),
            Self::Unavailable
            | Self::Busy
            | Self::Superseded
            | Self::Closed
            | Self::NotRegistered => FailureClass::NotExecuted,
            Self::Timeout | Self::Interrupted | Self::ReplyUndeliverable | Self::Panic => {
                FailureClass::Indeterminate
            }
            Self::Business(_) | Self::TooLarge | Self::Codec | Self::InvalidId(_) => {
                FailureClass::Settled
            }
        }
    }

    /// `Panic` 可能来自 `activate`，但调用方无从区分，按已执行处理。
    fn may_have_executed(&self) -> bool {
        match self {
            Self::Activate(error) => error.may_have_executed(),
            Self::Business(_) => true,
            _ => self.class() == FailureClass::Indeterminate,
        }
    }
}

/// 本机未声明是装配错误（500），与滚动升级期远端不认识的 503 `resident_not_registered` 用不同 code，调用方只凭 code 就能决定是否重发。
impl CallFailure for ResidentError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed => "resident_closed",
            Self::Unavailable => "resident_unavailable",
            Self::Busy => "resident_busy",
            Self::NotRegistered => "resident_not_declared",
            Self::InvalidId(_) => "resident_invalid_id",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Closed | Self::Unavailable | Self::Busy => FailureClass::NotExecuted,
            Self::NotRegistered | Self::InvalidId(_) => FailureClass::Settled,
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
            ResidentCallError::InvalidId(_) => StatusCode::BAD_REQUEST,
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
        ResidentCallError::InvalidId(error) => ResidentCallError::InvalidId(error),
    })
}

impl From<ResidentError> for AppErr {
    fn from(error: ResidentError) -> Self {
        let permanent = match error {
            ResidentError::InvalidId(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        app_err_of(&error, permanent)
    }
}

/// 实体 id 多半来自路径参数，校验失败是请求本身的问题，转成 400。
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

    /// 滚动升级时旧 owner 不认识新类型或新消息名，handler 没有执行：
    /// 503（响应层补 `Retry-After`），`CallRetry` 会重发。
    #[test]
    fn a_remote_owner_without_the_registration_is_a_retryable_503() {
        let error = ResidentCallError::<AppErr>::NotRegistered;
        assert_eq!(error.class(), FailureClass::NotExecuted);
        assert!(!error.may_have_executed());
        let app = AppErr::from(error);
        assert_eq!(app.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(app.code(), Some("resident_not_registered"));

        let local = AppErr::from(ResidentError::NotRegistered);
        assert_eq!(local.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(local.code(), Some("resident_not_declared"));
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
        assert_eq!(internal.class(), FailureClass::Indeterminate);
        assert!(internal.may_have_executed());
    }

    /// 方法调用只有 `CallFailure` 一条解析路径，`CallRetry`、`?` 后的 HTTP 状态与直接调用得到同一结论。
    #[test]
    fn method_calls_agree_with_the_converted_app_err() {
        let activations = [
            (
                StatusCode::SERVICE_UNAVAILABLE,
                FailureClass::NotExecuted,
                false,
            ),
            (
                StatusCode::GATEWAY_TIMEOUT,
                FailureClass::Indeterminate,
                true,
            ),
            (StatusCode::NOT_FOUND, FailureClass::Settled, false),
        ];
        for (status, class, executed) in activations {
            let error = ResidentCallError::Activate(AppErr::new(status, "activate failed"));
            assert_eq!(error.class(), class, "{status}");
            assert_eq!(error.may_have_executed(), executed, "{status}");
            let app = AppErr::from(error.clone());
            assert_eq!(CallFailure::class(&app), class, "{status}");
            assert_eq!(app.may_have_executed(), executed, "{status}");
        }
        let business =
            ResidentCallError::Business(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy"));
        assert_eq!(business.class(), FailureClass::Settled);
        assert!(business.may_have_executed());
        for error in [
            ResidentError::Closed,
            ResidentError::Unavailable,
            ResidentError::Busy,
        ] {
            assert_eq!(error.class(), FailureClass::NotExecuted, "{error:?}");
            assert!(!error.may_have_executed(), "{error:?}");
        }
        assert_eq!(ResidentError::NotRegistered.class(), FailureClass::Settled);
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
            let call = AppErr::from(ResidentCallError::<AppErr>::InvalidId(error));
            assert_eq!(call.status(), StatusCode::BAD_REQUEST);
            assert_eq!(call.code(), Some("resident_invalid_id"));
            assert!(call.to_string().contains(&message));
            let local = AppErr::from(ResidentError::InvalidId(error));
            assert_eq!(local.status(), StatusCode::BAD_REQUEST);
            assert_eq!(local.code(), Some("resident_invalid_id"));
        }
    }
}
