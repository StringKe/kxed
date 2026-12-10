use crate::auth::{EntityStore, StoredEdge};
use kxed_core::audit::Actor;
use kxed_core::auth::EntityUid;
use kxed_livecell::fly::account::{MembershipChange, MembershipSyncHook, Tenancy};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 将 `SeaOrmAccountService` 的成员增删改实时同步到 Cedar [`EntityStore`]：
/// 单租户写 `Role::"<role>"`，多租户按租户隔离写 `Role::"<tenant_id>::<role>"`，防止跨租户提权。
pub(super) struct EntityStoreMembershipHook {
    guard: String,
    tenancy: Tenancy,
    store: Arc<dyn EntityStore>,
}

impl EntityStoreMembershipHook {
    pub(super) fn new(
        guard: impl Into<String>,
        tenancy: Tenancy,
        store: Arc<dyn EntityStore>,
    ) -> Self {
        Self {
            guard: guard.into(),
            tenancy,
            store,
        }
    }

    fn role_uid(
        &self,
        tenant_id: &str,
        role: &str,
    ) -> Result<EntityUid, kxed_core::auth::AuthzError> {
        if self.tenancy.is_multi() {
            EntityUid::new("Role", format!("{tenant_id}::{role}"))
        } else {
            EntityUid::new("Role", role)
        }
    }

    pub(super) async fn grant_role(&self, user_id: i64, tenant_id: &str, role: &str, reason: &str) {
        let Ok(child) = EntityUid::new(self.guard.as_str(), user_id.to_string()) else {
            return;
        };
        let Ok(parent) = self.role_uid(tenant_id, role) else {
            return;
        };
        let actor = Actor::system();
        let full_reason = format!("{reason}:{tenant_id}");
        let edge = StoredEdge::new(child, parent, &actor, &full_reason);
        if let Err(error) = self.store.grant_edge(edge, &actor, &full_reason).await {
            tracing::warn!(
                target: "kxed::livecell",
                user_id,
                tenant_id,
                role,
                %error,
                "failed to sync Fly member role grant into Cedar EntityStore"
            );
        }
    }

    async fn revoke_role(&self, user_id: i64, tenant_id: &str, role: &str, reason: &str) {
        let Ok(child) = EntityUid::new(self.guard.as_str(), user_id.to_string()) else {
            return;
        };
        let Ok(parent) = self.role_uid(tenant_id, role) else {
            return;
        };
        let actor = Actor::system();
        let full_reason = format!("{reason}:{tenant_id}");
        if let Err(error) = self
            .store
            .revoke_edge(&child, &parent, &actor, &full_reason)
            .await
        {
            tracing::warn!(
                target: "kxed::livecell",
                user_id,
                tenant_id,
                role,
                %error,
                "failed to sync Fly member role revocation into Cedar EntityStore"
            );
        }
    }

    async fn apply(&self, change: MembershipChange) {
        match change {
            MembershipChange::Added {
                user_id,
                tenant_id,
                role,
            } => {
                self.grant_role(user_id, &tenant_id, &role, "fly.member.add")
                    .await;
            }
            MembershipChange::Updated {
                user_id,
                tenant_id,
                previous_role,
                role,
                previous_role_still_held,
            } => {
                if previous_role != role && (self.tenancy.is_multi() || !previous_role_still_held) {
                    self.revoke_role(user_id, &tenant_id, &previous_role, "fly.member.update")
                        .await;
                }
                self.grant_role(user_id, &tenant_id, &role, "fly.member.update")
                    .await;
            }
            MembershipChange::Removed {
                user_id,
                tenant_id,
                previous_role,
                previous_role_still_held,
            } => {
                if self.tenancy.is_multi() || !previous_role_still_held {
                    self.revoke_role(user_id, &tenant_id, &previous_role, "fly.member.remove")
                        .await;
                }
            }
        }
    }
}

impl MembershipSyncHook for EntityStoreMembershipHook {
    fn on_change<'a>(
        &'a self,
        change: MembershipChange,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(self.apply(change))
    }
}
