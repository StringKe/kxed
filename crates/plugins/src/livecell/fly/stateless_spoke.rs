//! 无数据库 Spoke 零状态 Fly 入口：内嵌客户端 AEAD Cookie 会话、无状态认证守卫与只读账户服务，
//! 无需挂载 `SeaOrmPlugin` 与占位 `database.toml`，零 `ProcessLocalSurface`。

use super::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlySsoConfig};
use crate::auth::{
    AlwaysValidSession, AuthAudit, AuthCapability, AuthError, AuthGuard, AuthPlugin, AuthStore,
    AuthzAuditSink, CedarAuthorizer, EntityStore, LoginPolicy, RevokeScope, StoredAuthSession,
};
use crate::session::SessionPlugin;
use kxed_core::auth::{Authorizer, SchemaFragment};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginError, PluginId, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::{AppCtx, GuardNameError, ProcessLocalUse};
use kxed_livecell::fly::account::{
    AccountError, AccountProfile, AccountService, AccountTenant, Tenancy,
};
use kxed_livecell::{Html, Viewer};
use std::sync::Arc;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

impl FlyAccountPlugin {
    /// 构造无数据库 Spoke 专用的零状态 Fly 账户组合插件：内嵌客户端 AEAD Cookie 会话与无状态认证守卫，
    /// 通过 `[fly.accounts.sso]`（`enabled = true`、`stateless = true`、`shared_key`、`login_url`）验签，
    /// 注册 `MeshIamSpoke` 时自动联动跨应用 RBAC 裁决与动态侧栏。
    pub fn stateless_spoke(base: &str, home: &str) -> Result<FlyStatelessSpokePlugin, PluginError> {
        let accounts =
            Arc::new(FlyAccounts::new(base, home, StatelessSpokeService)?.mark_stateless_spoke());
        let mut plugin = FlyStatelessSpokePlugin {
            routes: FlyAccountPlugin::new(accounts),
            session: SessionPlugin::embedded_cookie(),
            auth: AuthPlugin::new(),
            guards: Vec::new(),
        };
        plugin.assemble();
        Ok(plugin)
    }
}

/// [`FlyAccountPlugin::stateless_spoke`] 返回的零状态组合插件：无数据库依赖，无进程内状态。
pub struct FlyStatelessSpokePlugin {
    routes: FlyAccountPlugin,
    session: SessionPlugin,
    auth: AuthPlugin,
    guards: Vec<AuthGuard>,
}

impl FlyStatelessSpokePlugin {
    /// 显式设置租户模式（覆盖 TOML `[fly.accounts].tenancy`，默认 `Tenancy::Single`）。
    pub fn with_tenancy(mut self, tenancy: Tenancy) -> Self {
        self.routes = self.routes.with_tenancy(tenancy);
        self.assemble();
        self
    }

    /// 配置跨应用无状态 SSO（覆盖 TOML `[fly.accounts.sso]`）。
    pub fn with_sso(mut self, sso: FlySsoConfig) -> Self {
        self.routes = self.routes.with_sso(sso);
        self
    }

    /// 同 [`FlyAccountPlugin::with_accessible_apps`]：登记跨应用切换器候选应用清单。
    pub fn with_accessible_apps(
        mut self,
        apps: impl IntoIterator<Item = kxed_livecell::fly::AppLink>,
    ) -> Self {
        self.routes = self.routes.with_accessible_apps(apps);
        self
    }

    /// 同 [`FlyAccountPlugin::with_app_launcher`]：配置完整应用启动器（App Launcher）跳转地址。
    pub fn with_app_launcher(mut self, url: impl Into<String>) -> Self {
        self.routes = self.routes.with_app_launcher(url);
        self.assemble();
        self
    }

    /// 账户就绪后在 `Plugin::start()` 阶段注册 Panel 与业务 Resource，直接传入已就绪的 [`AppCtx`]。
    pub fn with_panels_ctx(
        mut self,
        register: impl FnOnce(Arc<FlyAccounts>, AppCtx) -> Result<(), BoxError> + Send + 'static,
    ) -> Self {
        self.routes = self.routes.with_panels_ctx(register);
        self
    }

    /// 设置账户页顶栏与登录页面板上的品牌标识。
    pub fn with_account_brand(mut self, brand: Html) -> Self {
        self.routes = self.routes.with_account_brand(brand);
        self
    }

    /// 指定账户所属 guard 名（缺省为 `auth.default_guard`）。
    pub fn with_account_guard(mut self, guard: impl AsRef<str>) -> Result<Self, GuardNameError> {
        let accounts = Arc::make_mut(&mut self.routes.accounts);
        *accounts = accounts.clone().with_guard(guard)?;
        self.assemble();
        Ok(self)
    }

    /// 追加 Fly 账户之外的认证 guard（例如 API JWT / PAT guard）。
    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self.assemble();
        self
    }

    /// 同 [`AuthPlugin::with_schema_fragment`]：注册 Cedar Schema 片段。
    pub fn with_schema_fragment(mut self, fragment: SchemaFragment) -> Self {
        self.auth = self.auth.with_schema_fragment(fragment);
        self
    }

    /// 同 [`AuthPlugin::with_policies`]：追加内联 Cedar 策略源码。
    pub fn with_policies(mut self, policies: impl Into<String>) -> Self {
        self.auth = self.auth.with_policies(policies);
        self
    }

    /// 同 [`AuthPlugin::with_entity_store`]：指定内嵌 Cedar 授权引擎使用的 [`EntityStore`]。
    pub fn with_entity_store(mut self, store: Arc<dyn EntityStore>) -> Self {
        self.auth = self.auth.with_entity_store(store);
        self
    }

    /// 同 [`AuthPlugin::with_authz_audit_sink`]：指定授权决策与变更审计接收器。
    pub fn with_authz_audit_sink(mut self, sink: Arc<dyn AuthzAuditSink>) -> Self {
        self.auth = self.auth.with_authz_audit_sink(sink);
        self
    }

    /// 同 [`AuthPlugin::with_cedar_authorizer`]：直接注入外部预构建的 [`CedarAuthorizer`] 实例。
    pub fn with_cedar_authorizer(mut self, authorizer: Arc<CedarAuthorizer>) -> Self {
        self.auth = self.auth.with_cedar_authorizer(authorizer);
        self
    }

    /// 同 [`AuthPlugin::with_authorizer`]：直接注入自定义 [`Authorizer`] 实现。
    pub fn with_authorizer(mut self, authorizer: Arc<dyn Authorizer>) -> Self {
        self.auth = self.auth.with_authorizer(authorizer);
        self
    }

    /// 对内嵌 [`AuthPlugin`] 施加自定义配置，后续 builder 重建时自动保留。
    pub fn with_auth(mut self, configure: impl FnOnce(AuthPlugin) -> AuthPlugin) -> Self {
        self.auth = configure(self.auth);
        self
    }

    fn accounts(&self) -> &Arc<FlyAccounts> {
        &self.routes.accounts
    }

    fn assemble(&mut self) {
        let make_guard = |guard: AuthGuard| {
            guard
                .with_store(StatelessAuthStore, AlwaysValidSession)
                .with_sessions()
        };
        let auth = match self.accounts().guard() {
            None => {
                let mut auth = AuthPlugin::new();
                auth.default = make_guard(AuthGuard::default());
                auth
            }
            Some(name) => AuthPlugin::new().guard(make_guard(AuthGuard::from(name.clone()))),
        };
        let mut next = self.guards.iter().cloned().fold(auth, AuthPlugin::guard);
        next.take_extensions_from(&mut self.auth);
        self.auth = next;
    }

    fn validate_spoke_sso(&self, config: &FlyAccountConfig) -> PluginResult {
        let sso = self.routes.sso.as_ref().unwrap_or(&config.sso);
        sso.validate().map_err(PluginError::config)?;
        if !sso.enabled || !sso.stateless {
            return Err(PluginError::config(
                "FlyAccountPlugin::stateless_spoke requires [fly.accounts.sso] with enabled = true and stateless = true",
            ));
        }
        if sso.shared_key.is_none() {
            return Err(PluginError::config(
                "FlyAccountPlugin::stateless_spoke requires sso.shared_key (base64 >= 64 bytes)",
            ));
        }
        if sso
            .login_url
            .as_deref()
            .is_none_or(|url| url.trim().is_empty())
        {
            return Err(PluginError::config(
                "FlyAccountPlugin::stateless_spoke requires sso.login_url pointing to the Hub login page",
            ));
        }
        Ok(())
    }
}

impl Plugin for FlyStatelessSpokePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        self.session.declare(declaration);
        declaration.provide_capability::<AuthCapability>();
        declaration.publish(super::public_paths::login_page(self.accounts()));
        self.routes.publish_sso_surface(declaration);
        FlyAccountPlugin::declare_after_security(declaration);
        #[cfg(feature = "auth-sync")]
        declaration.after::<crate::mesh::MeshPlugin>();
    }

    fn routes(
        &self,
        _config: &kxed_core::ConfigRepository,
    ) -> PluginResult<Vec<kxed_core::command::RouteInfo>> {
        Ok(self.routes.route_table())
    }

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

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        FlyAccountPlugin::check_type_config(probe)?;
        let config = probe.config::<FlyAccountConfig>()?;
        self.validate_spoke_sso(&config)?;
        self.session.check_config(probe)?;
        self.auth.check_config(probe)?;
        self.routes.check_config(probe)
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let mut surfaces = self.session.process_local_surfaces(probe)?;
        // 无状态 Spoke 不提供本地密码登录/2FA/近期认证，不产生进程内认证限流面。
        surfaces.extend(
            self.auth
                .process_local_surfaces(probe)?
                .into_iter()
                .filter(|item| item.surface != kxed_core::ProcessLocalSurface::RateLimit),
        );
        surfaces.extend(self.routes.process_local_surfaces(probe)?);
        Ok(surfaces)
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        let config = context.config::<FlyAccountConfig>()?;
        self.validate_spoke_sso(&config)?;
        self.session.start(context.clone()).await?;
        self.auth.start(context.clone()).await?;
        self.routes.start(context).await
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

/// 无状态 Spoke 认证存储：无进程内状态，仅承接只读探测，真实身份完全由 `StatelessSsoRuntime` AEAD Cookie 验签提供。
#[derive(Clone, Copy)]
struct StatelessAuthStore;

impl AuthStore for StatelessAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        Ok(())
    }
    async fn issue(
        &self,
        _: StoredAuthSession,
        _: LoginPolicy,
        _: usize,
        _: &AuthAudit,
    ) -> Result<(), AuthError> {
        Err(AuthError::Invalid)
    }
    async fn replace(
        &self,
        _: &str,
        _: StoredAuthSession,
        _: &AuthAudit,
    ) -> Result<bool, AuthError> {
        Ok(false)
    }
    async fn rebind(&self, _: &str, _: &str, _: &str, _: i64) -> Result<bool, AuthError> {
        Ok(false)
    }
    async fn load(&self, _: &str, _: i64, _: bool) -> Result<Option<StoredAuthSession>, AuthError> {
        Ok(None)
    }
    async fn list(&self, _: &str, _: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        Ok(Vec::new())
    }
    async fn revoke(&self, _: &str, _: RevokeScope, _: &AuthAudit) -> Result<u64, AuthError> {
        Ok(0)
    }
    async fn prune(&self, _: i64, _: usize) -> Result<u64, AuthError> {
        Ok(0)
    }
}

/// 无库 Spoke 只读账户服务：本地登录与写操作全部拒绝，资料与权限由 `StatelessSsoClaims` + `MeshIamSpoke` 提供。
#[derive(Clone, Copy)]
struct StatelessSpokeService;

impl AccountService for StatelessSpokeService {
    async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(false)
    }
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(false)
    }
    async fn profile(&self, viewer: &Viewer) -> Result<AccountProfile, AccountError> {
        let subject = viewer.subject().ok_or(AccountError::SignedOut)?;
        Ok(AccountProfile::with_identifier(subject, subject, false))
    }
    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
    async fn tenants(&self, viewer: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(viewer
            .tenant()
            .map(|id| AccountTenant {
                id: id.to_owned(),
                name: id.to_owned(),
            })
            .into_iter()
            .collect())
    }
    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Err(AccountError::Denied)
    }
}
