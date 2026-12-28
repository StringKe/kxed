//! Cedar 权限事件订阅器：停用/删除/注销/合并主体即时失效，恢复软删/注销主体时强制清权，防止旧角色重新生效。

use crate::identity::compat::UtcTimestamp;
use crate::identity::events::{IdentityEvent, IdentityEventBus};
use parking_lot::RwLock;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Cedar 主体状态变更脱敏载荷，交由业务或授权引擎回调处理。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CedarPrincipalChange {
    pub realm_id: String,
    pub user_id: i64,
    pub reason: String,
    pub occurred_at: UtcTimestamp,
}

type CedarChangeCallback = Arc<dyn Fn(&CedarPrincipalChange) + Send + Sync>;

/// 订阅 [`IdentityEventBus`] 的 Cedar 身份同步适配器。
#[derive(Clone, Default)]
pub struct CedarIdentitySubscriber {
    invalidated_users: Arc<RwLock<BTreeSet<i64>>>,
    cleared_on_reopen: Arc<RwLock<Vec<CedarPrincipalChange>>>,
    on_invalidate: Option<CedarChangeCallback>,
    on_clear_permissions: Option<CedarChangeCallback>,
}

impl CedarIdentitySubscriber {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册主体失效回调（在 `UserDisabled`/`UserStatusChanged(!active)`/`UserDeleted`/`UserErased`/`UserMerged` 时触发）。
    #[must_use]
    pub fn with_on_invalidate(
        mut self,
        callback: impl Fn(&CedarPrincipalChange) + Send + Sync + 'static,
    ) -> Self {
        self.on_invalidate = Some(Arc::new(callback));
        self
    }

    /// 注册主体恢复清权回调（在 `UserReopened` 时触发，用于把旧角色、直接权限与超管标记全部清零）。
    #[must_use]
    pub fn with_on_clear_permissions(
        mut self,
        callback: impl Fn(&CedarPrincipalChange) + Send + Sync + 'static,
    ) -> Self {
        self.on_clear_permissions = Some(Arc::new(callback));
        self
    }

    /// 挂载到 [`IdentityEventBus`]，实时接收身份生命周期事件。
    pub fn attach(&self, bus: &IdentityEventBus) {
        let subscriber = self.clone();
        bus.subscribe(move |event| subscriber.handle_event(event));
    }

    /// 处理单条身份事件，维护主体失效标记并派发清权回调。
    pub fn handle_event(&self, event: &IdentityEvent) {
        match event {
            IdentityEvent::UserStatusChanged {
                realm_id,
                user_id,
                current,
                reason,
                occurred_at,
                ..
            } if !current.is_active() => {
                self.mark_invalidated(CedarPrincipalChange {
                    realm_id: realm_id.clone(),
                    user_id: *user_id,
                    reason: reason
                        .clone()
                        .unwrap_or_else(|| format!("status_{}", current.as_str())),
                    occurred_at: *occurred_at,
                });
            }
            IdentityEvent::UserDeleted {
                realm_id,
                user_id,
                reason,
                occurred_at,
            } => {
                self.mark_invalidated(CedarPrincipalChange {
                    realm_id: realm_id.clone(),
                    user_id: *user_id,
                    reason: reason.clone().unwrap_or_else(|| "user_deleted".to_owned()),
                    occurred_at: *occurred_at,
                });
            }
            IdentityEvent::UserErased {
                realm_id,
                user_id,
                reason,
                occurred_at,
            } => {
                self.mark_invalidated(CedarPrincipalChange {
                    realm_id: realm_id.clone(),
                    user_id: *user_id,
                    reason: reason.clone().unwrap_or_else(|| "user_erased".to_owned()),
                    occurred_at: *occurred_at,
                });
            }
            IdentityEvent::UserMerged {
                realm_id,
                from_user_id,
                reason,
                occurred_at,
                ..
            } => {
                self.mark_invalidated(CedarPrincipalChange {
                    realm_id: realm_id.clone(),
                    user_id: *from_user_id,
                    reason: reason.clone(),
                    occurred_at: *occurred_at,
                });
            }
            IdentityEvent::UserReopened {
                realm_id,
                user_id,
                from_soft_delete,
                occurred_at,
            } => {
                let change = CedarPrincipalChange {
                    realm_id: realm_id.clone(),
                    user_id: *user_id,
                    reason: if *from_soft_delete {
                        "reopened_from_soft_delete".to_owned()
                    } else {
                        "reopened_from_erasure".to_owned()
                    },
                    occurred_at: *occurred_at,
                };
                if let Some(ref cb) = self.on_clear_permissions {
                    cb(&change);
                }
                self.cleared_on_reopen.write().push(change);
                self.invalidated_users.write().remove(user_id);
            }
            _ => {}
        }
    }

    /// 检查主体当前是否已被标记为 Cedar 失效。
    pub fn is_user_invalidated(&self, user_id: i64) -> bool {
        self.invalidated_users.read().contains(&user_id)
    }

    /// 返回触发过恢复清权的记录快照（用于审计与测试验证）。
    pub fn reopen_clear_history(&self) -> Vec<CedarPrincipalChange> {
        self.cleared_on_reopen.read().clone()
    }

    fn mark_invalidated(&self, change: CedarPrincipalChange) {
        self.invalidated_users.write().insert(change.user_id);
        if let Some(ref cb) = self.on_invalidate {
            cb(&change);
        }
    }
}
