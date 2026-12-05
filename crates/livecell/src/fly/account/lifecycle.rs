use crate::sdui::ComponentFuture;
use std::sync::Arc;

/// 账户与租户成员的生命周期变更事件，在写入提交成功后统一派发给会话撤销与 Mesh IAM 监听器。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccountLifecycleEvent {
    UserDisabled {
        user_id: i64,
    },
    UserEnabled {
        user_id: i64,
    },
    UserDeleted {
        user_id: i64,
    },
    PasswordChanged {
        user_id: i64,
    },
    TotpReset {
        user_id: i64,
    },
    MemberRoleChanged {
        user_id: i64,
        tenant_id: String,
        role: String,
    },
    MemberRemoved {
        user_id: i64,
        tenant_id: String,
    },
}

impl AccountLifecycleEvent {
    pub fn user_id(&self) -> i64 {
        match self {
            Self::UserDisabled { user_id }
            | Self::UserEnabled { user_id }
            | Self::UserDeleted { user_id }
            | Self::PasswordChanged { user_id }
            | Self::TotpReset { user_id }
            | Self::MemberRoleChanged { user_id, .. }
            | Self::MemberRemoved { user_id, .. } => *user_id,
        }
    }

    pub const fn reason(&self) -> &'static str {
        match self {
            Self::UserDisabled { .. } => "user_disabled",
            Self::UserEnabled { .. } => "user_enabled",
            Self::UserDeleted { .. } => "user_deleted",
            Self::PasswordChanged { .. } => "password_changed",
            Self::TotpReset { .. } => "totp_reset",
            Self::MemberRoleChanged { .. } => "member_role_changed",
            Self::MemberRemoved { .. } => "member_removed",
        }
    }
}

/// 异步账户生命周期事件消费者。
pub type AccountLifecycleSink =
    Arc<dyn Fn(AccountLifecycleEvent) -> ComponentFuture<'static, ()> + Send + Sync>;
