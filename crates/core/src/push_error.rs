use crate::{AppErr, CallFailure, FailureClass, Reject, StatusCode};

/// 按 uid 推送的结局。`Unconfirmed` 表示帧可能已经送达 owner，调用方不能自动重发，否则同一帧可能到达两次。
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PushError {
    /// 帧没有被接纳，目标连接没有收到。
    #[error(transparent)]
    Rejected(Reject),
    /// 收敛期内候选 owner 没有在期限内确认，帧可能已经送达。
    #[error("push was not confirmed and may have been delivered")]
    Unconfirmed,
    /// uid 形如 `<guard>:<subject>` 而 guard 段不合 guard 规则，多半是 `Uid::of` 的 guard 名写错；没有发出任何帧。
    /// `disconnect_user` 遇到同样的 uid 也返回它，没有关闭任何连接。
    #[error(
        "the text before ':' in the uid is not a valid guard name; check the guard passed to Uid::of, or keep self-bound uids free of an uppercase or reserved prefix before ':'"
    )]
    InvalidGuard,
}

impl From<Reject> for PushError {
    fn from(value: Reject) -> Self {
        Self::Rejected(value)
    }
}

impl CallFailure for PushError {
    fn code(&self) -> &'static str {
        match self {
            Self::Rejected(reject) => reject.code(),
            Self::Unconfirmed => "push_unconfirmed",
            Self::InvalidGuard => "push_invalid_guard",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Rejected(reject) => CallFailure::class(reject),
            Self::Unconfirmed => FailureClass::Indeterminate,
            Self::InvalidGuard => FailureClass::Settled,
        }
    }
}

/// guard 名写错是服务端代码缺陷，不是请求方的问题，所以是 500 而不是 400。
impl From<PushError> for AppErr {
    fn from(value: PushError) -> Self {
        match value {
            PushError::Rejected(reject) => AppErr::from(reject),
            PushError::Unconfirmed => {
                crate::call_failure_error_of(&value, StatusCode::GATEWAY_TIMEOUT)
            }
            PushError::InvalidGuard => {
                crate::call_failure_error_of(&value, StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfirmed_is_indeterminate_and_maps_to_gateway_timeout() {
        let error = PushError::Unconfirmed;
        assert_eq!(error.class(), FailureClass::Indeterminate);
        assert!(error.may_have_executed());
        assert!(!error.class().can_retry(false));
        let app = AppErr::from(error);
        assert_eq!(app.status(), StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(app.code(), Some("push_unconfirmed"));
    }

    #[test]
    fn rejected_keeps_the_reject_mapping() {
        for reject in [Reject::Busy, Reject::NoRoute, Reject::TooLarge] {
            let app = AppErr::from(PushError::Rejected(reject));
            assert_eq!(app.status(), AppErr::from(reject).status());
            assert_eq!(app.code(), Some(reject.code()));
        }
    }

    #[test]
    fn an_invalid_guard_is_settled_and_maps_to_internal_error() {
        let error = PushError::InvalidGuard;
        assert_eq!(error.class(), FailureClass::Settled);
        assert!(!error.may_have_executed());
        let app = AppErr::from(error);
        assert_eq!(app.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(app.code(), Some("push_invalid_guard"));
    }
}
