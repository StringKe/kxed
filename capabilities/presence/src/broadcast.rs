use kxed_core::{AppErr, CallFailure, FailureClass, Reject, StatusCode};

/// `broadcast` 的失败结局。本机 fan-out 与跨进程 fan-out 各自接纳、不回滚，
/// 所以要区分「没有任何目标接纳」与「部分目标已接纳」：后者原样重发会让已收到的连接再收一次。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BroadcastError {
    /// 没有任何目标接纳这一帧；分类、code 与状态码沿用内层 `Reject`。
    #[error(transparent)]
    Rejected(Reject),
    /// 至少一个目标已接纳，其余被拒；内层是被拒路径的原因。
    #[error("broadcast was partially delivered: {0}")]
    PartiallyDelivered(Reject),
}

impl BroadcastError {
    /// 被拒路径的原因。
    pub fn reject(self) -> Reject {
        match self {
            Self::Rejected(reject) | Self::PartiallyDelivered(reject) => reject,
        }
    }

    pub fn is_partial(self) -> bool {
        matches!(self, Self::PartiallyDelivered(_))
    }
}

impl From<Reject> for BroadcastError {
    fn from(reject: Reject) -> Self {
        Self::Rejected(reject)
    }
}

impl CallFailure for BroadcastError {
    fn code(&self) -> &'static str {
        match self {
            Self::Rejected(reject) => CallFailure::code(reject),
            Self::PartiallyDelivered(_) => "broadcast_partially_delivered",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Rejected(reject) => reject.class(),
            Self::PartiallyDelivered(_) => FailureClass::Indeterminate,
        }
    }
}

/// 部分投递与 `emit_durable` 的 `PartiallyAdmitted` 同一口径：504，detail `reason` 是被拒路径的 code。
impl From<BroadcastError> for AppErr {
    fn from(error: BroadcastError) -> Self {
        match error {
            BroadcastError::Rejected(reject) => reject.into(),
            BroadcastError::PartiallyDelivered(reject) => {
                AppErr::new(StatusCode::GATEWAY_TIMEOUT, error.to_string())
                    .with_code(CallFailure::code(&error))
                    .with_detail("reason", CallFailure::code(&reject))
                    .with_failure(&error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_broadcasts_keep_the_reject_outcome() {
        for reject in [
            Reject::Busy,
            Reject::Closed,
            Reject::PeerDead,
            Reject::TooLarge,
            Reject::Encode,
        ] {
            let error = BroadcastError::from(reject);
            assert!(!error.is_partial());
            assert_eq!(error.reject(), reject);
            assert_eq!(CallFailure::code(&error), CallFailure::code(&reject));
            assert_eq!(error.class(), reject.class());
            assert_eq!(AppErr::from(error), AppErr::from(reject));
        }
    }

    #[test]
    fn partial_delivery_is_indeterminate_and_never_a_503() {
        for reject in [Reject::Busy, Reject::Closed, Reject::PeerDead] {
            let error = BroadcastError::PartiallyDelivered(reject);
            assert!(error.is_partial());
            assert_eq!(error.class(), FailureClass::Indeterminate);
            assert!(!error.class().can_retry(false) && error.may_have_executed());
            let response = AppErr::from(error);
            assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
            assert_eq!(response.code(), Some("broadcast_partially_delivered"));
            assert_eq!(response.detail("reason"), Some(CallFailure::code(&reject)));
            assert!(response.retry_after().is_none());
        }
    }
}
