//! 账户生命周期统一派发（本地会话撤销与无状态 SSO 缓存驱逐）。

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

    pub(super) fn install_auto_mesh_iam(&self, _state: &AppState) {}

    pub(super) fn lifecycle_sink(&self) -> AccountLifecycleSink {
        let accounts = self.clone();
        Arc::new(move |event| -> ComponentFuture<'static, ()> {
            let accounts = accounts.clone();
            Box::pin(async move {
                accounts.emit_lifecycle(event).await;
            })
        })
    }

    /// 派发账户生命周期事件：先完成本地会话撤销与无状态 SSO 缓存驱逐，再通知全部外部监听器。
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
                    sso.revoke_synced_roles(&uid).await;
                }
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
