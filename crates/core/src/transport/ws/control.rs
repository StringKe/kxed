use crate::{Reject, Uid};
use std::sync::Arc;

/// 本进程内一条连接的标识，只在发起广播的进程上有意义，不发给客户端。
/// `ctx.broadcast(topic, event).except(ws.connection_id())` 用它把发送者排除在本机扇出之外。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnectionId(u64);

impl ConnectionId {
    #[doc(hidden)]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[doc(hidden)]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// 服务端主动断开连接的原因，决定写给客户端的 close code；客户端遇到 4001、4002 与 1008 不自动重连，遇到 1012 退避后重连到其他进程。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CloseReason {
    /// 凭据已撤销或失效，close code 4001：客户端重新登录后再连。
    Unauthorized,
    /// 同一用户在另一端或新连接上线触发顶号，close code 4002：客户端提示被顶号并停止自动重连。
    Replaced,
    /// 业务策略要求断开（封禁、踢下线），close code 1008。
    PolicyViolation,
    /// 进程正在停机或滚动发布，close code 1012：客户端退避后重连。
    ServiceRestart,
}

impl CloseReason {
    pub const fn code(self) -> u16 {
        match self {
            Self::Unauthorized => 4001,
            Self::Replaced => 4002,
            Self::PolicyViolation => 1008,
            Self::ServiceRestart => 1012,
        }
    }

    pub const fn reason(self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::Replaced => "session_replaced",
            Self::PolicyViolation => "policy_violation",
            Self::ServiceRestart => "service_restart",
        }
    }

    pub const fn from_code(code: u16) -> Option<Self> {
        match code {
            4001 => Some(Self::Unauthorized),
            4002 => Some(Self::Replaced),
            1008 => Some(Self::PolicyViolation),
            1012 => Some(Self::ServiceRestart),
            _ => None,
        }
    }
}

/// 按 uid 断开全部连接的能力。kernel 只描述合同，实现由 Presence 提供并注入 `AppState`，认证 plugin 撤销凭据后经 [`SharedConnectionControl`] 调用它，不必依赖 facade。
pub trait ConnectionControl: Send + Sync + 'static {
    /// 关闭本进程上绑定到 `uid` 的连接并通知其余进程关闭各自的连接，返回本进程关闭的条数。
    /// Presence 已停止返回 `Closed`；有存活进程没收到通知返回 `Busy`，本进程的连接此时已关闭，重试是幂等的。
    fn disconnect_user(&self, uid: &Uid, reason: CloseReason) -> Result<usize, Reject>;
}

/// `AppState` 里的连接控制入口；没有 Presence 的上下文（离线命令、单元测试）里不存在。
#[derive(Clone)]
pub struct SharedConnectionControl(Arc<dyn ConnectionControl>);

impl SharedConnectionControl {
    pub fn new(control: Arc<dyn ConnectionControl>) -> Self {
        Self(control)
    }

    /// 行为与错误同 [`ConnectionControl::disconnect_user`]。
    pub fn disconnect_user(
        &self,
        uid: impl Into<Uid>,
        reason: CloseReason,
    ) -> Result<usize, Reject> {
        self.0.disconnect_user(&uid.into(), reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_reasons_round_trip_through_their_codes() {
        for reason in [
            CloseReason::Unauthorized,
            CloseReason::Replaced,
            CloseReason::PolicyViolation,
            CloseReason::ServiceRestart,
        ] {
            assert_eq!(CloseReason::from_code(reason.code()), Some(reason));
        }
        assert_eq!(CloseReason::Unauthorized.code(), 4001);
        assert_eq!(CloseReason::Unauthorized.reason(), "unauthorized");
        assert_eq!(CloseReason::Replaced.code(), 4002);
        assert_eq!(CloseReason::Replaced.reason(), "session_replaced");
        assert_eq!(CloseReason::PolicyViolation.code(), 1008);
        assert_eq!(CloseReason::PolicyViolation.reason(), "policy_violation");
        assert_eq!(CloseReason::ServiceRestart.code(), 1012);
        assert_eq!(CloseReason::ServiceRestart.reason(), "service_restart");
        assert_eq!(CloseReason::from_code(1000), None);
        assert_eq!(CloseReason::from_code(4003), None);
    }
}
