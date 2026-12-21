use super::database::FlyDatabaseAccountPlugin;
use crate::auth::{AuthBackendKind, AuthCapability, AuthConfig, AuthPlugin};
use crate::livecell::fly::database_session::{
    check_database_session_backend, check_session_plugin, SessionMode,
};
use crate::livecell::fly::seaorm;
use crate::livecell::fly::{FlyAccountConfig, FlyAccountPlugin};
use crate::session::SessionPlugin;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginError, PluginId, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::ProcessLocalUse;
use std::sync::Arc;

impl Plugin for FlyDatabaseAccountPlugin {
    /// Auth 的声明要求本 plugin 自己提供的 `SessionCapability`，这里只取 Session 的声明，再补上 Auth 提供的能力与账户登录页。
    fn declare(&self, declaration: &mut PluginDeclaration) {
        self.session.declare(declaration);
        #[cfg(feature = "auth-redis")]
        declaration.after_capability::<crate::redis::RedisCapability>();
        #[cfg(feature = "auth-sync")]
        declaration.after_capability::<crate::mesh::MeshCapability>();
        declaration.provide_capability::<AuthCapability>();
        declaration.provide_capability::<super::FlyAccountCapability>();
        declaration.publish(crate::livecell::fly::public_paths::login_page(
            self.accounts(),
        ));
        self.routes.publish_sso_surface(declaration);
        FlyAccountPlugin::declare_after_security(declaration);
        #[cfg(feature = "seaorm-migration")]
        seaorm::publish_migrations(
            declaration,
            self.account_tables.as_ref(),
            // 越权提交总会写 `kind = denied`，默认 SQL 审计存储因此无条件需要审计表；只有注入了自定义存储且没开 auth/export 审计时才不建。
            (self.audit_store.is_none() || self.export_audit || self.audit_log)
                .then(|| self.audit_tables.clone().unwrap_or_default()),
        );
    }

    fn routes(
        &self,
        _config: &kxed_core::ConfigRepository,
    ) -> PluginResult<Vec<kxed_core::command::RouteInfo>> {
        Ok(self.routes.route_table())
    }

    /// 内含账户路由、Session 与 Auth：它们的 section 与运维命令都随这个类型出现。
    fn embedded_plugins() -> Vec<PluginId> {
        vec![
            PluginId::of::<FlyAccountPlugin>(),
            PluginId::of::<SessionPlugin>(),
            PluginId::of::<AuthPlugin>(),
        ]
    }

    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        self.session.build(context)?;
        self.auth.build(context)?;
        self.routes.build(context)
    }

    /// session store 由本 plugin 自带，按类型即可判定；`plugins_with` 下的预检因此与 start 同一结论。
    /// `SessionPlugin::check_type_config` 判的是按 `session.backend` 选 store 的 `SessionPlugin::new()`（含内存预算），内嵌的库 store 只需要下面 `session.backend` 与 `SeaOrmPlugin` 两条，所以不转发它。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        if !probe.has_capability::<crate::seaorm::DatabaseCapability>()
            && !probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
        {
            return Err(PluginError::message("FlyAccountPlugin::seaorm and FlyAccountPlugin::database require SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs `livecell-fly-seaorm` together with any `seaorm-*` feature, because `livecell-fly-seaorm` alone does not export kxed::plugins::seaorm"));
        }
        FlyAccountPlugin::check_type_config(probe)?;
        check_database_session_backend(probe)?;
        AuthPlugin::check_type_config(probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        if !probe.has_capability::<crate::seaorm::DatabaseCapability>()
            && !probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
        {
            return Self::check_type_config(probe);
        }
        FlyAccountPlugin::check_type_config(probe)?;
        if self.session_mode.is_database() {
            check_database_session_backend(probe)?;
        }
        AuthPlugin::check_type_config(probe)?;
        if self.account_tables.is_some() {
            seaorm::totp_vault(
                &*probe.config::<FlyAccountConfig>()?,
                &*probe.config::<kxed_core::crypto::AppConfig>()?,
            )?;
        }
        check_session_plugin(&self.session_mode, &self.session, probe)?;
        self.auth.check_config(probe)?;
        self.routes.check_config(probe)
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let mut surfaces = self.session.process_local_surfaces(probe)?;
        surfaces.extend(self.auth.process_local_surfaces(probe)?);
        surfaces.extend(self.routes.process_local_surfaces(probe)?);
        Ok(surfaces)
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        // 与预检同一个判定，在建 service 与启动内嵌 plugin 之前报出，不留下要回滚的半成品。
        self.accounts()
            .check_registration()
            .map_err(PluginError::config)?;
        if matches!(self.session_mode, SessionMode::Database)
            && context.config::<AuthConfig>()?.backend == AuthBackendKind::Redis
        {
            #[cfg(feature = "auth-redis")]
            {
                self.session_mode = SessionMode::Redis;
                self.session = SessionPlugin::new();
                self.routes.mark_shared_session_store(true);
                self.assemble();
            }
            #[cfg(not(feature = "auth-redis"))]
            return Err(PluginError::config(
                "auth.backend = \"redis\" requires the kxed feature `auth-redis` or `cluster-backends`",
            ));
        }
        self.session.start(context.clone()).await?;
        self.auth.start(context.clone()).await?;
        if let Some(tables) = self.account_tables.clone() {
            seaorm::install_service(self.accounts(), &context, tables).await?;
        }
        if let Some(passkey_config) = self.passkey_config.clone() {
            let db = context
                .require_state::<sea_orm::DatabaseConnection>()
                .map_err(|_| {
                    PluginError::config(
                        "Passkey SQL store requires SeaOrmPlugin DatabaseConnection",
                    )
                })?;
            let tables = self.passkey_tables.clone().unwrap_or_default();
            let store = crate::auth::SqlPasskeyStore::new_with_tables(db.as_ref().clone(), tables)
                .map_err(|err| PluginError::config(err.to_string()))?;
            store
                .ensure_schema()
                .await
                .map_err(|err| PluginError::message(err.to_string()))?;
            self.accounts()
                .install_passkeys(passkey_config, crate::auth::SharedPasskeyStore::new(store))
                .map_err(|err| PluginError::config(err.to_string()))?;
        }
        self.routes.start(context.clone()).await?;
        if let Some(tables) = self.audit_tables.clone() {
            tables.validate().map_err(PluginError::config)?;
            if context
                .app_state()
                .get::<crate::seaorm::audit::history::AuditTables>()
                .is_none()
            {
                context.provide(tables)?;
            }
        }
        if let Some(store) = self.audit_store.clone() {
            if context
                .app_state()
                .get::<Arc<dyn crate::seaorm::audit::history::AuditLogStore>>()
                .is_none()
            {
                context.provide(store)?;
            }
        }
        crate::livecell::fly::SeaOrmAuditLog::install_default(&context)?;
        match self.panels.take() {
            Some(panels) => {
                let (t, a, audit) = (
                    self.routes.transfer_slot(),
                    self.accounts(),
                    self.export_audit,
                );
                seaorm::register_panels(panels, a, &context, &t, audit).await
            }
            None => Ok(()),
        }
    }

    async fn ready(&mut self, context: PluginRun) -> PluginResult {
        self.session.ready(context.clone()).await?;
        self.auth.ready(context.clone()).await?;
        self.routes.ready(context).await
    }

    async fn begin_drain(&mut self, context: PluginStop) -> PluginResult {
        let routes = self.routes.begin_drain(context.clone()).await;
        let auth = self.auth.begin_drain(context.clone()).await;
        let session = self.session.begin_drain(context).await;
        routes.and(auth).and(session)
    }

    async fn drain(&mut self, context: PluginStop) -> PluginResult {
        let routes = self.routes.drain(context.clone()).await;
        let auth = self.auth.drain(context.clone()).await;
        let session = self.session.drain(context).await;
        routes.and(auth).and(session)
    }

    async fn shutdown(&mut self, context: PluginStop) -> PluginResult {
        let routes = self.routes.shutdown(context.clone()).await;
        let auth = self.auth.shutdown(context.clone()).await;
        let session = self.session.shutdown(context).await;
        routes.and(auth).and(session)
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
