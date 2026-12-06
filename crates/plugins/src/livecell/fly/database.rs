//! `FlyAccountPlugin::seaorm` 与 `database` 在同一个 plugin 里接好 Session 与 Auth：认证记录与 session 存进 `SeaOrmPlugin` 的库，start 时建表，各 hook 按 Session、Auth、Fly 账户、`with_panels` 回调的顺序转发，停机与回滚反序。

use super::database_session::{check_database_session_backend, check_session_plugin, SessionMode};
use super::seaorm::{self, FlyPanels, Panels};
use super::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlySsoConfig};
use crate::auth::{
    AuthBackendKind, AuthCapability, AuthConfig, AuthGuard, AuthPlugin, AuthStore, SharedAuthStore,
};
use crate::session::SessionPlugin;
use kxed_core::access::{GuardAccess, SharedGuardAccess};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginError, PluginId, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::ProcessLocalUse;
use kxed_livecell::fly::account::{Operators, Tenancy, TenantRoles};
use std::sync::Arc;

/// [`FlyAccountPlugin::seaorm`] 与 [`FlyAccountPlugin::database`] 返回的组合 plugin：账户路由加内嵌的 `SessionPlugin` 与 `AuthPlugin`。
/// 内嵌 `AuthPlugin` 的 builder 只在这个类型上，写在 `FlyAccountPlugin::new` 上编译失败。
pub struct FlyDatabaseAccountPlugin {
    pub(super) routes: FlyAccountPlugin,
    session: SessionPlugin,
    session_mode: SessionMode,
    access: Option<SharedGuardAccess>,
    guards: Vec<AuthGuard>,
    auth: AuthPlugin,
    /// `seaorm` 入口在 start 时自建账户 service；`database` 入口的 service 由应用构造时给出。
    builds_service: bool,
    panels: Option<Panels>,
    export_audit: bool,
    audit_log: bool,
}

impl FlyDatabaseAccountPlugin {
    pub(super) fn new(routes: FlyAccountPlugin, builds_service: bool) -> Self {
        let mut plugin = Self {
            routes,
            session: SessionPlugin::embedded_database(),
            session_mode: SessionMode::Database,
            access: None,
            guards: Vec::new(),
            auth: AuthPlugin::new(),
            builds_service,
            panels: None,
            export_audit: false,
            audit_log: false,
        };
        plugin.assemble();
        plugin
    }

    /// 切换内嵌认证会话至共享 Redis / Valkey（`RedisAuthStore`），使多应用业务库完全独立并支持即时全网撤销。
    #[cfg(feature = "auth-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
    pub fn with_redis_sessions(mut self) -> Self {
        self.session_mode = SessionMode::Redis;
        self.session = SessionPlugin::new();
        self.routes.mark_shared_session_store(true);
        self.assemble();
        self
    }

    /// 注入自定义共享 `AuthStore`（如共享 Redis/Valkey 或测试共享存储），HTTP 会话按 `session.backend` 装配。
    pub fn with_auth_store(mut self, store: impl AuthStore) -> Self {
        self.session_mode = SessionMode::CustomStore(SharedAuthStore::new(store));
        self.session = SessionPlugin::new();
        self.routes.mark_shared_session_store(true);
        self.assemble();
        self
    }

    /// 账户就绪后注册 Panel 与业务 Resource：回调在服务进程与启动档命令的 start 里执行一次，拿到账户句柄与 `SeaOrmPlugin` 的连接；返回错误时启动失败并回滚。
    pub fn with_panels(
        mut self,
        register: impl FnOnce(FlyPanels) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
            + Send
            + 'static,
    ) -> Self {
        self.panels = Some(Box::new(move |panels, _ctx| register(panels)));
        self
    }

    /// 账户就绪后注册 Panel 与业务 Resource，同时传入已就绪的 [`kxed_core::AppCtx`]，便于面板直接 `ctx.db()?`、`ctx.state::<T>()`，消除 `OnceLock` 偷渡状态。
    pub fn with_panels_ctx(
        mut self,
        register: impl FnOnce(
                FlyPanels,
                kxed_core::AppCtx,
            ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
            + Send
            + 'static,
    ) -> Self {
        self.panels = Some(Box::new(register));
        self
    }

    /// `with_panels` 注册的导出路由在下载完整发出后写一条 `audit::record`（entity `fly_export`，action `export`），记 Resource、租户与查询串；写不进时下载以错误结尾。表由 `audit::history_migrations()` 建，服务进程启动时读不到就启动失败。
    pub fn with_export_audit(mut self) -> Self {
        self.export_audit = true;
        self
    }

    /// 同 [`FlyAccounts::with_roles`]：登记应用的租户角色，`fly member` 命令缺省保住其中的管理员并只收其中的角色。
    pub fn with_roles<R: TenantRoles>(self) -> Self {
        self.with_accounts(FlyAccounts::with_roles::<R>)
    }

    /// 同 [`FlyAccounts::with_operators`]：登记用户管理页的开放范围，`config check` 与 start 用同一个判定核对。
    pub fn with_operators(self, operators: Operators) -> Self {
        self.with_accounts(|accounts| accounts.with_operators(operators))
    }

    /// 同 [`FlyAccountPlugin::with_registration`]：打开 `{base}/register` 自助注册页。
    pub fn with_registration(self) -> Self {
        self.with_accounts(FlyAccounts::open_registration)
    }

    /// 同 [`FlyAccountPlugin::with_api_tokens`]：启用账户中心 `{base}/tokens` 个人 API Token 自助管理页与能力白名单。
    pub fn with_api_tokens(
        self,
        abilities: impl IntoIterator<Item = kxed_livecell::fly::account::AbilityOption>,
    ) -> Self {
        let abilities: Vec<_> = abilities.into_iter().collect();
        self.with_accounts(|accounts| accounts.with_api_tokens(abilities))
    }

    /// 同 `AuthPlugin::with_audit_log`：将登录、登出、个人 API Token 签发与吊销等认证事件写入 `kxed_audit_log` 表（`kind = "auth"`）。
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self.assemble();
        self
    }

    /// 同 [`FlyAccountPlugin::with_login_subheading`]：登录页标题下的一段说明。
    pub fn with_login_subheading(self, text: impl Into<kxed_livecell::Text>) -> Self {
        let text = text.into();
        self.with_accounts(|accounts| accounts.with_login_subheading(text))
    }

    /// 同 [`FlyAccountPlugin::with_account_brand`]：账户页顶栏与登录页面板上的品牌标识。
    pub fn with_account_brand(self, brand: kxed_livecell::Html) -> Self {
        self.with_accounts(|accounts| accounts.with_account_brand(brand))
    }

    /// 同 [`FlyAccountPlugin::with_external_login`]：启用外部登录模式并停用内置用户名+密码表单路由。
    pub fn with_external_login(self, login_url: impl Into<String>) -> Self {
        let login_url = login_url.into();
        self.with_accounts(|accounts| accounts.with_external_login(login_url))
    }

    /// 同 [`FlyAccountPlugin::with_tenancy`]：显式设置租户模式（覆盖 TOML `[fly.accounts].tenancy`，默认 `Tenancy::Single`）。
    pub fn with_tenancy(self, tenancy: Tenancy) -> Self {
        self.with_accounts(|accounts| accounts.with_tenancy(tenancy))
    }

    /// 同 [`FlyAccountPlugin::with_sso`]：配置跨应用统一登录态（SSO），覆盖 TOML `[fly.accounts.sso]`。
    pub fn with_sso(mut self, sso: FlySsoConfig) -> Self {
        self.routes = self.routes.with_sso(sso);
        self
    }

    /// 账户句柄已交给内嵌的 `AuthPlugin` 作 validator，改动后按 `assemble` 重建，两边拿到同一份。
    fn with_accounts(mut self, change: impl FnOnce(FlyAccounts) -> FlyAccounts) -> Self {
        let accounts = Arc::make_mut(&mut self.routes.accounts);
        *accounts = change(accounts.clone());
        self.assemble();
        self
    }

    /// 覆盖账户 guard 的角色与权限来源；缺省是当前租户的成员角色（`FlyAccounts` 自己的 `GuardAccess`）。
    pub fn with_access(mut self, access: impl GuardAccess) -> Self {
        self.access = Some(SharedGuardAccess::new(access));
        self.assemble();
        self
    }

    /// 同 `AuthPlugin::guard`，追加 Fly 账户之外的用户体系，例如 `auth.jwt.guard` 指向的 API guard。
    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self.assemble();
        self
    }

    fn accounts(&self) -> &Arc<FlyAccounts> {
        &self.routes.accounts
    }

    /// 账户 guard 已推进 `AuthPlugin` 后无法再改，builder 每次从零件重建，调用顺序因此不影响结果。
    fn assemble(&mut self) {
        self.auth = self.session_mode.assemble_auth(
            self.accounts(),
            self.access.as_ref(),
            &self.guards,
            self.audit_log,
        );
    }
}

impl Plugin for FlyDatabaseAccountPlugin {
    /// Auth 的声明要求本 plugin 自己提供的 `SessionCapability`，这里只取 Session 的声明，再补上 Auth 提供的能力与账户登录页。
    fn declare(&self, declaration: &mut PluginDeclaration) {
        self.session.declare(declaration);
        #[cfg(feature = "auth-redis")]
        declaration.after::<crate::redis::RedisPlugin>();
        declaration.provide_capability::<AuthCapability>();
        declaration.publish(super::public_paths::login_page(self.accounts()));
        self.routes.publish_sso_surface(declaration);
        FlyAccountPlugin::declare_after_security(declaration);
        #[cfg(feature = "seaorm-migration")]
        seaorm::publish_migrations(declaration, self.builds_service, self.export_audit || self.audit_log);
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
        if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Err(PluginError::message("FlyAccountPlugin::seaorm and FlyAccountPlugin::database require SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs `livecell-fly-seaorm` together with any `seaorm-*` feature, because `livecell-fly-seaorm` alone does not export kxed::plugins::seaorm"));
        }
        FlyAccountPlugin::check_type_config(probe)?;
        check_database_session_backend(probe)?;
        AuthPlugin::check_type_config(probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Self::check_type_config(probe);
        }
        FlyAccountPlugin::check_type_config(probe)?;
        if self.session_mode.is_database() {
            check_database_session_backend(probe)?;
        }
        AuthPlugin::check_type_config(probe)?;
        if self.builds_service {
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
        if self.builds_service {
            seaorm::install_service(self.accounts(), &context).await?;
        }
        self.session.start(context.clone()).await?;
        self.auth.start(context.clone()).await?;
        self.routes.start(context.clone()).await?;
        if context.app_state().get::<Arc<dyn kxed_livecell::fly::ops::AuditLogSource>>().is_none() {
            if let Ok(conn) = context.require_state::<crate::seaorm::sea_orm::DatabaseConnection>() {
                let source: Arc<dyn kxed_livecell::fly::ops::AuditLogSource> =
                    Arc::new(super::SeaOrmAuditLog::new((*conn).clone()));
                context.provide(source)?;
            }
        }
        match self.panels.take() {
            Some(panels) => {
                let transfers = self.routes.transfer_slot();
                let (accounts, audit) = (self.accounts(), self.export_audit);
                seaorm::register_panels(panels, accounts, &context, &transfers, audit).await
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
