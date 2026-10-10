use kxed_core::{AppErr, CallFailure, FailureClass, Reject};

/// `broadcast` 的失败结局：只有本机连接与远程进程都没有接纳这一帧时返回。
/// 部分目标已接纳时 `broadcast` 返回 `Ok`，被拒的部分计入 `kxed_topic_partial_busy_total` 并写 warn，与 `emit` 同一口径。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BroadcastError {
    /// 分类、code 与状态码沿用内层 `Reject`。
    #[error(transparent)]
    Rejected(Reject),
}

impl BroadcastError {
    /// 被拒的原因。
    pub fn reject(self) -> Reject {
        match self {
            Self::Rejected(reject) => reject,
        }
    }
}

impl From<Reject> for BroadcastError {
    fn from(reject: Reject) -> Self {
        Self::Rejected(reject)
    }
}

impl CallFailure for BroadcastError {
    fn code(&self) -> &'static str {
        CallFailure::code(&self.reject())
    }

    fn class(&self) -> FailureClass {
        self.reject().class()
    }
}

impl From<BroadcastError> for AppErr {
    fn from(error: BroadcastError) -> Self {
        error.reject().into()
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
            assert_eq!(error.reject(), reject);
            assert_eq!(CallFailure::code(&error), CallFailure::code(&reject));
            assert_eq!(error.class(), reject.class());
            assert_eq!(AppErr::from(error), AppErr::from(reject));
        }
    }
}
