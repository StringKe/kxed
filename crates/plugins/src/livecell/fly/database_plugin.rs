//! [`FlyDatabaseAccountPlugin`] 的 [`PluginBundle`] 实现：
//! 将 SessionPlugin、AuthPlugin 与 FlyAccountPlugin 全部展开为标准顶层插件进入依赖图、预检与生命周期，
//! 彻底淘汰黑盒 `embedded_plugins()`，消除与 SecurityPlugin / OAuthProviderPlugin / 独立 AuthPlugin 的冲突。

use super::database::FlyDatabaseAccountPlugin;
use super::seaorm::SeaOrmBootConfig;
use super::FlyAccountPlugin;
use crate::auth::AuthPlugin;
use crate::session::SessionPlugin;
use kxed_core::plugin::{PluginBundle, PluginRegistry, PluginResult};

impl FlyDatabaseAccountPlugin {
    /// 拆解为 3 个标准顶层插件 `(SessionPlugin, AuthPlugin, FlyAccountPlugin)`，便于 `App::plugins_with` 等场景显式注册。
    pub fn into_plugins(self) -> (SessionPlugin, AuthPlugin, FlyAccountPlugin) {
        let mut routes = self.routes;
        routes.seaorm = Some(SeaOrmBootConfig {
            enforce_database_session_backend: self.session_mode.is_database(),
            account_tables: self.account_tables,
            panels: self.panels,
            export_audit: self.export_audit,
            audit_log: self.audit_log,
            audit_tables: self.audit_tables,
            audit_store: self.audit_store,
            passkey_config: self.passkey_config,
            passkey_tables: self.passkey_tables,
        });
        (self.session, self.auth, routes)
    }
}

impl PluginBundle for FlyDatabaseAccountPlugin {
    fn register(self, registry: &mut PluginRegistry) -> PluginResult {
        let (session, auth, routes) = self.into_plugins();
        // 先注册 FlyAccountPlugin，使预检阶段先输出面向 Fly 入口的 SeaOrmPlugin/TOTP 诊断；
        // 启动阶段仍由插件依赖图按 Session -> Auth -> FlyAccount 拓扑排序执行。
        registry.try_register(routes)?;
        registry.try_register(session)?;
        registry.try_register(auth)?;
        Ok(())
    }
}

impl super::FlyDatabaseAccountPlugin {
    /// 同 [`super::FlyAccountPlugin::with_render_hook`]：在账户与认证页标准插槽位置注册异步渲染 Hook。
    pub fn with_render_hook<F, Fut, V>(
        self,
        slot: super::AccountHook,
        scope: kxed_livecell::hooks::HookScope,
        renderer: F,
    ) -> Self
    where
        F: Fn(super::AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Option<V>> + Send + 'static,
        V: kxed_livecell::RenderSsr + Send + 'static,
    {
        self.with_accounts(|accounts| accounts.with_render_hook(slot, scope, renderer))
    }

    /// 同 [`super::FlyAccountPlugin::with_render_hook_weighted`]：注册带权重的异步渲染 Hook。
    pub fn with_render_hook_weighted<F, Fut, V>(
        self,
        slot: super::AccountHook,
        scope: kxed_livecell::hooks::HookScope,
        weight: i32,
        renderer: F,
    ) -> Self
    where
        F: Fn(super::AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Option<V>> + Send + 'static,
        V: kxed_livecell::RenderSsr + Send + 'static,
    {
        self.with_accounts(|accounts| {
            accounts.with_render_hook_weighted(slot, scope, weight, renderer)
        })
    }

    /// 同 [`super::FlyAccountPlugin::with_sync_render_hook`]：注册同步 `RenderHookRegistration`。
    pub fn with_sync_render_hook(
        self,
        registration: kxed_livecell::hooks::RenderHookRegistration,
    ) -> Self {
        self.with_accounts(|accounts| accounts.with_sync_render_hook(registration))
    }

    /// 同 [`super::FlyAccountPlugin::with_sync_render_hooks`]：合并同步 `RenderHookRegistry`。
    pub fn with_sync_render_hooks(
        self,
        registry: &kxed_livecell::hooks::RenderHookRegistry,
    ) -> Self {
        self.with_accounts(|accounts| accounts.with_sync_render_hooks(registry))
    }

    /// 同 [`super::FlyAccountPlugin::with_page_override`]：覆写指定账户/认证页（可基于默认 `AccountPage` 扩展或返回完整 `Response`）。
    pub fn with_page_override<F, Fut>(self, kind: super::AccountPageKind, handler: F) -> Self
    where
        F: Fn(super::AccountPageCtx, kxed_livecell::fly::account::AccountPage) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: std::future::Future<Output = super::AccountPageOutcome> + Send + 'static,
    {
        self.with_accounts(|accounts| accounts.with_page_override(kind, handler))
    }

    /// 同 [`super::FlyAccountPlugin::with_page_override_with`]：覆写指定账户/认证页并指定 [`super::OverrideHookMode`]。
    pub fn with_page_override_with<F, Fut>(
        self,
        kind: super::AccountPageKind,
        mode: super::OverrideHookMode,
        handler: F,
    ) -> Self
    where
        F: Fn(super::AccountPageCtx, kxed_livecell::fly::account::AccountPage) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: std::future::Future<Output = super::AccountPageOutcome> + Send + 'static,
    {
        self.with_accounts(|accounts| accounts.with_page_override_with(kind, mode, handler))
    }
}
