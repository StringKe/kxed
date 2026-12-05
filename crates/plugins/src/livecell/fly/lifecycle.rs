//! 账户生命周期统一派发与 `MeshIamHub` 自动联动适配器。

use super::{FlyAccountPlugin, FlyAccounts};
use crate::auth::RevokeScope;
use kxed_core::plugin::AppState;
use kxed_livecell::fly::account::{AccountLifecycleEvent, AccountLifecycleSink};
use kxed_livecell::ComponentFuture;
use std::future::Future;
use std::sync::Arc;

impl FlyAccountPlugin {
    /// 注册账户生命周期事件监听器（停用/启用/删除/改密/重置 TOTP/改角色/移出租户）。
    pub fn with_account_lifecycle<F, Fut>(self, listener: F) -> Self
    where
        F: Fn(AccountLifecycleEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let sink: AccountLifecycleSink = Arc::new(move |event| Box::pin(listener(event)));
        self.accounts.push_lifecycle_sink(sink);
        self
    }
}

#[cfg(feature = "livecell-fly-seaorm")]
impl super::FlyDatabaseAccountPlugin {
    /// 注册账户生命周期事件监听器（停用/启用/删除/改密/重置 TOTP/改角色/移出租户）。
    pub fn with_account_lifecycle<F, Fut>(mut self, listener: F) -> Self
    where
        F: Fn(AccountLifecycleEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.routes = self.routes.with_account_lifecycle(listener);
        self
    }
}

impl FlyAccounts {
    /// 注册账户生命周期事件监听器（停用/启用/删除/改密/重置 TOTP/改角色/移出租户）。
    pub fn with_lifecycle<F, Fut>(self, listener: F) -> Self
    where
        F: Fn(AccountLifecycleEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let sink: AccountLifecycleSink = Arc::new(move |event| Box::pin(listener(event)));
        self.push_lifecycle_sink(sink);
        self
    }

    pub(super) fn install_auto_mesh_iam(&self, state: &AppState) {
        #[cfg(feature = "mesh-iam")]
        {
            if let (Some(hub), Some(mesh)) = (
                state.get::<crate::mesh::iam::MeshIamHub>(),
                state.get::<crate::mesh::MeshClient>(),
            ) {
                self.push_lifecycle_sink(mesh_iam_adapter((*hub).clone(), (*mesh).clone()));
            }
        }
        #[cfg(not(feature = "mesh-iam"))]
        let _ = state;
    }

    pub(super) fn lifecycle_sink(&self) -> AccountLifecycleSink {
        let accounts = self.clone();
        Arc::new(move |event| -> ComponentFuture<'static, ()> {
            let accounts = accounts.clone();
            Box::pin(async move {
                accounts.emit_lifecycle(event).await;
            })
        })
    }

    /// 派发账户生命周期事件：先完成本地会话撤销与无状态 SSO 缓存驱逐，再通知全部外部监听器（如 `MeshIamHub`）。
    /// 外部广播失败仅记 `tracing::warn!`，不回滚已提交的安全写入。
    pub async fn emit_lifecycle(&self, event: AccountLifecycleEvent) {
        let uid = event.user_id().to_string();
        if let Ok(installed) = self.installed() {
            if matches!(
                event,
                AccountLifecycleEvent::UserDisabled { .. }
                    | AccountLifecycleEvent::UserDeleted { .. }
                    | AccountLifecycleEvent::PasswordChanged { .. }
                    | AccountLifecycleEvent::TotpReset { .. }
            ) {
                if let Some(sso) = &installed.stateless_sso {
                    sso.evict_user(&uid);
                }
            }
            if matches!(
                event,
                AccountLifecycleEvent::UserDisabled { .. }
                    | AccountLifecycleEvent::UserDeleted { .. }
                    | AccountLifecycleEvent::PasswordChanged { .. }
                    | AccountLifecycleEvent::TotpReset { .. }
            ) {
                if let Err(error) = installed.auth.revoke(&uid, RevokeScope::All).await {
                    tracing::warn!(
                        target: "kxed::livecell",
                        reason = event.reason(),
                        user_id = event.user_id(),
                        %error,
                        "local auth revocation failed after account lifecycle mutation"
                    );
                }
            }
        }
        for sink in self.lifecycle_sinks() {
            sink(event.clone()).await;
        }
    }
}

/// 构造 `MeshIamHub` 联动适配器：停用/删除触发 `revoke_user_all`，改密/重置 TOTP/改角色/移出租户仅广播缓存失效。
#[cfg(feature = "mesh-iam")]
pub fn mesh_iam_adapter(
    hub: crate::mesh::iam::MeshIamHub,
    mesh: crate::mesh::MeshClient,
) -> AccountLifecycleSink {
    Arc::new(move |event: AccountLifecycleEvent| {
        let hub = hub.clone();
        let mesh = mesh.clone();
        Box::pin(async move {
            let uid = event.user_id().to_string();
            match &event {
                AccountLifecycleEvent::UserDisabled { .. }
                | AccountLifecycleEvent::UserDeleted { .. } => {
                    if let Err(error) = hub.revoke_user_all(&mesh, &uid).await {
                        tracing::warn!(
                            target: "kxed::livecell",
                            reason = event.reason(),
                            user_id = event.user_id(),
                            %error,
                            "mesh iam revoke_user_all failed after account lifecycle mutation"
                        );
                    }
                }
                AccountLifecycleEvent::PasswordChanged { .. }
                | AccountLifecycleEvent::TotpReset { .. } => {
                    let inv = crate::mesh::iam::IamInvalidation::for_user(&uid, event.reason());
                    broadcast_invalidation(&hub, &mesh, &inv).await;
                }
                AccountLifecycleEvent::MemberRoleChanged { tenant_id, .. }
                | AccountLifecycleEvent::MemberRemoved { tenant_id, .. } => {
                    let inv = crate::mesh::iam::IamInvalidation::for_user_tenant(
                        &uid,
                        tenant_id,
                        None,
                        event.reason(),
                    );
                    broadcast_invalidation(&hub, &mesh, &inv).await;
                }
                AccountLifecycleEvent::UserEnabled { .. } | _ => {}
            }
        })
    })
}

#[cfg(feature = "mesh-iam")]
async fn broadcast_invalidation(
    hub: &crate::mesh::iam::MeshIamHub,
    mesh: &crate::mesh::MeshClient,
    invalidation: &crate::mesh::iam::IamInvalidation,
) {
    let apps = match hub.registered_apps().await {
        Ok(apps) => apps,
        Err(error) => {
            tracing::warn!(
                target: "kxed::livecell",
                reason = %invalidation.reason,
                %error,
                "failed to list registered apps for account lifecycle invalidation"
            );
            return;
        }
    };
    let futures = apps.into_iter().map(|app| {
        let mesh = mesh.clone();
        let invalidation = invalidation.clone();
        async move {
            match mesh
                .peer(&app.app_slug)
                .broadcast_all(crate::mesh::iam::TOPIC_INVALIDATE, &invalidation)
                .await
            {
                Ok(_) => {}
                Err(
                    crate::mesh::MeshError::PeerOffline { .. }
                    | crate::mesh::MeshError::NotRegistered,
                ) => {}
                Err(error) => {
                    tracing::warn!(
                        target: "kxed::livecell",
                        target_app = %app.app_slug,
                        reason = %invalidation.reason,
                        %error,
                        "mesh iam invalidation broadcast failed"
                    );
                }
            }
        }
    });
    futures_util::future::join_all(futures).await;
}
