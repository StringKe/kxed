//! 身份生命周期标准脱敏事件、`PendingEvents`（事务后派发防假触发）与多订阅者总线。

use crate::identity::compat::UtcTimestamp;
use crate::identity::model::{CredentialType, IdentityType, SessionKind, UserKind, UserStatus};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 全部身份域脱敏事件枚举；不能包含密码、OTP、令牌明文或凭据哈希。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum IdentityEvent {
    UserCreated {
        realm_id: String,
        user_id: i64,
        public_id: String,
        kind: UserKind,
        occurred_at: UtcTimestamp,
    },
    GuestUpgraded {
        realm_id: String,
        user_id: i64,
        identity_type: IdentityType,
        occurred_at: UtcTimestamp,
    },
    UserStatusChanged {
        realm_id: String,
        user_id: i64,
        previous: UserStatus,
        current: UserStatus,
        reason: Option<String>,
        occurred_at: UtcTimestamp,
    },
    UserDeleted {
        realm_id: String,
        user_id: i64,
        reason: Option<String>,
        occurred_at: UtcTimestamp,
    },
    UserErased {
        realm_id: String,
        user_id: i64,
        reason: Option<String>,
        occurred_at: UtcTimestamp,
    },
    UserReopened {
        realm_id: String,
        user_id: i64,
        from_soft_delete: bool,
        occurred_at: UtcTimestamp,
    },
    UserMerged {
        realm_id: String,
        from_user_id: i64,
        to_user_id: i64,
        reason: String,
        occurred_at: UtcTimestamp,
    },
    IdentityBound {
        realm_id: String,
        user_id: i64,
        identity_type: IdentityType,
        scope_key: String,
        occurred_at: UtcTimestamp,
    },
    IdentityUnbound {
        realm_id: String,
        user_id: i64,
        identity_type: IdentityType,
        scope_key: String,
        occurred_at: UtcTimestamp,
    },
    CredentialChanged {
        realm_id: String,
        user_id: i64,
        credential_type: CredentialType,
        action: String,
        occurred_at: UtcTimestamp,
    },
    SessionIssued {
        realm_id: String,
        user_id: i64,
        session_id: i64,
        session_kind: SessionKind,
        impersonator_user_id: Option<i64>,
        occurred_at: UtcTimestamp,
    },
    SessionRevoked {
        realm_id: String,
        user_id: i64,
        session_id: Option<i64>,
        reason: String,
        occurred_at: UtcTimestamp,
    },
    RealmRevokedAll {
        realm_id: String,
        revoked_before: UtcTimestamp,
        reason: String,
        occurred_at: UtcTimestamp,
    },
    LoginFailed {
        realm_id: String,
        user_id: Option<i64>,
        identity_type: Option<IdentityType>,
        reason: String,
        client_ip: Option<String>,
        occurred_at: UtcTimestamp,
    },
    LoginRateLimited {
        realm_id: String,
        dimension: String,
        client_ip: Option<String>,
        occurred_at: UtcTimestamp,
    },
    TenantStatusChanged {
        realm_id: String,
        tenant_id: String,
        active: bool,
        reason: Option<String>,
        occurred_at: UtcTimestamp,
    },
    MembershipChanged {
        realm_id: String,
        tenant_id: String,
        user_id: i64,
        role: String,
        action: String,
        occurred_at: UtcTimestamp,
    },
}

impl IdentityEvent {
    /// 返回标准点分事件名称（`<plugin>.<entity>.<verb>`），便于桥接 `EventEmitter` 与 `DomainEvents`。
    pub fn event_name(&self) -> &'static str {
        match self {
            Self::UserCreated { .. } => "identity.user.created",
            Self::GuestUpgraded { .. } => "identity.guest.upgraded",
            Self::UserStatusChanged { .. } => "identity.user.status_changed",
            Self::UserDeleted { .. } => "identity.user.deleted",
            Self::UserErased { .. } => "identity.user.erased",
            Self::UserReopened { .. } => "identity.user.reopened",
            Self::UserMerged { .. } => "identity.user.merged",
            Self::IdentityBound { .. } => "identity.identity.bound",
            Self::IdentityUnbound { .. } => "identity.identity.unbound",
            Self::CredentialChanged { .. } => "identity.credential.changed",
            Self::SessionIssued { .. } => "identity.session.issued",
            Self::SessionRevoked { .. } => "identity.session.revoked",
            Self::RealmRevokedAll { .. } => "identity.realm.revoked_all",
            Self::LoginFailed { .. } => "identity.login.failed",
            Self::LoginRateLimited { .. } => "identity.login.rate_limited",
            Self::TenantStatusChanged { .. } => "identity.tenant.status_changed",
            Self::MembershipChanged { .. } => "identity.membership.changed",
        }
    }
}

/// 进程内事件订阅回调（用于 Cedar 清权、OIDC 强退、推送清理、会话缓存失效与测试断言）。
pub type IdentityEventSubscriber = Arc<dyn Fn(&IdentityEvent) + Send + Sync>;

/// 轻量身份事件总线（可用 `attach_plugin_event_bus` 转发到全框架 `every_process`/`durable`）。
#[derive(Clone, Default)]
pub struct IdentityEventBus {
    subscribers: Arc<RwLock<Vec<IdentityEventSubscriber>>>,
}

impl IdentityEventBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册同步事件监听器。
    pub fn subscribe(&self, subscriber: impl Fn(&IdentityEvent) + Send + Sync + 'static) {
        self.subscribers.write().push(Arc::new(subscriber));
    }

    /// 桥接框架级 [`kxed_core::event_bus::PluginEventBus`]，将身份脱敏事件异步转发至统一事件总线。
    pub fn attach_plugin_event_bus(&self, bus: kxed_core::event_bus::PluginEventBus) {
        // shortcut: 提交后在后台任务投递，失败只记日志，进程退出时仍可能丢；要保证不丢须改事务内 outbox。
        self.subscribe(move |event| {
            let bus = bus.clone();
            let name = event.event_name();
            let payload = match serde_json::to_value(event) {
                Ok(value) => value,
                Err(error) => return log_forward_failure(name, &error),
            };
            match tokio::runtime::Handle::try_current() {
                Ok(handle) => {
                    handle.spawn(async move {
                        if let Err(error) = bus.emit_json(name, payload).await {
                            log_forward_failure(name, &error);
                        }
                    });
                }
                Err(error) => log_forward_failure(name, &error),
            }
        });
    }

    /// 立即向所有已注册监听器广播单条事件。
    pub fn emit(&self, event: &IdentityEvent) {
        crate::auth::invalidate_turn_auth_caches();
        let snapshot = self.subscribers.read().clone();
        for sub in snapshot {
            sub(event);
        }
    }

    /// 批量派发外部事务提交后的待发事件。
    pub fn dispatch_pending(&self, pending: PendingEvents) {
        for event in pending.into_vec() {
            self.emit(&event);
        }
    }
}

fn log_forward_failure(event_type: &str, error: &dyn std::fmt::Display) {
    tracing::error!(event_type, %error, "failed to forward identity event");
}

/// 外部事务写方法（`*_in_tx`）返回的待派发事件集合；调用方须在 `tx.commit().await?` 成功后调用 `dispatch`，杜绝回滚假触发。
#[derive(Clone, Debug, Default)]
pub struct PendingEvents {
    events: Vec<IdentityEvent>,
}

impl PendingEvents {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, event: IdentityEvent) {
        self.events.push(event);
    }

    pub fn extend(&mut self, other: PendingEvents) {
        self.events.extend(other.events);
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn events(&self) -> &[IdentityEvent] {
        &self.events
    }

    pub fn into_vec(self) -> Vec<IdentityEvent> {
        self.events
    }

    /// 事务提交成功后通过指定总线派发全部事件。
    pub fn dispatch(self, bus: &IdentityEventBus) {
        bus.dispatch_pending(self);
    }
}
