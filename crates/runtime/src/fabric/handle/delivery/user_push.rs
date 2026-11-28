use crate::fabric::handle::FabricHandle;
use crate::fabric::types::{allows_tell_tag, AckError, Dest, Reject, Uid, TRACE_LEN};
use bytes::Bytes;
use std::fmt;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// 没有 canonical route 时收敛扇出等 ack 的上限：超时说明有候选可能已经收下，只能报 `Unconfirmed`。
pub(crate) const CONVERGENCE_ACK_DEADLINE: Duration = Duration::from_secs(1);

/// `push_user` 的失败结局。`Rejected` 表示帧确定没有被任何 owner 收下，重试不会重复投递；
/// `Unconfirmed` 表示可能已经送达，调用方不能按未送达重发。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserPushError {
    Rejected(Reject),
    Unconfirmed,
}

impl fmt::Display for UserPushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(reject) => write!(f, "user push rejected: {reject:?}"),
            Self::Unconfirmed => f.write_str("user push delivery is unconfirmed"),
        }
    }
}

impl std::error::Error for UserPushError {}

impl FabricHandle {
    /// 向 uid 的 owner 推送。已知 canonical owner 时只入队、不等 ack；没有 route 时向全部候选扇出并等 ack：任一候选收下即 Ok，全部 NoRoute 才是 `Rejected(NoRoute)`，候选暂不可用（Busy、Closed、PeerDead、在途额度满）是 `Rejected(Busy)`，超时或断连且无成功是 `Unconfirmed`。
    pub async fn push_user(
        &self,
        uid: Uid,
        kind: u16,
        tag: [u8; 16],
        payload: Bytes,
    ) -> Result<(), UserPushError> {
        self.push_user_traced(uid, kind, tag, payload, None).await
    }

    pub(in crate::fabric::handle) async fn push_user_traced(
        &self,
        uid: Uid,
        kind: u16,
        tag: [u8; 16],
        payload: Bytes,
        trace: Option<[u8; TRACE_LEN]>,
    ) -> Result<(), UserPushError> {
        let dest = Dest::User(uid.clone());
        if tag != [0; 16] && !allows_tell_tag(kind) {
            let _ = self.record_tell_result(&dest, Err(Reject::NoRoute));
            return Err(UserPushError::Rejected(Reject::NoRoute));
        }
        let envelope = self.new_envelope(dest, kind, u128::from_le_bytes(tag), payload, trace);
        if self.inner.presence.get(&uid).is_some() {
            return self
                .tell_env(envelope)
                .map_err(|error| self.user_push_rejected(error));
        }
        match self
            .tell_env_acked(envelope, CONVERGENCE_ACK_DEADLINE)
            .await
        {
            Ok(()) => Ok(()),
            Err(AckError::Timeout | AckError::Interrupted) => Err(UserPushError::Unconfirmed),
            Err(AckError::NoRoute) => Err(UserPushError::Rejected(Reject::NoRoute)),
            Err(AckError::TooLarge) => Err(UserPushError::Rejected(Reject::TooLarge)),
            Err(AckError::Closed) => Err(self.user_push_rejected(Reject::Closed)),
            Err(
                AckError::Busy | AckError::PeerBusy | AckError::Overloaded | AckError::PeerDead,
            ) => Err(UserPushError::Rejected(Reject::Busy)),
        }
    }

    /// 候选暂时不可用都归为 Busy：调用方只需区分「用户不在」「帧过大」「本机已关闭」与「稍后重试」。
    fn user_push_rejected(&self, error: Reject) -> UserPushError {
        UserPushError::Rejected(match error {
            Reject::NoRoute | Reject::TooLarge => error,
            Reject::Closed if self.inner.closed.load(Ordering::Acquire) => Reject::Closed,
            _ => Reject::Busy,
        })
    }
}
