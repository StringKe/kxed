mod account_error;
mod admin;
mod api_tokens;
#[allow(dead_code)]
mod async_export;
mod audit;
#[cfg(feature = "livecell-fly-seaorm")]
mod audit_log;
mod call_failure;
mod commands;
mod compliance;
mod config;
#[cfg(feature = "livecell-fly-seaorm")]
mod database;
#[cfg(feature = "livecell-fly-seaorm")]
mod database_session;
#[cfg(feature = "livecell-fly-seaorm")]
mod export;
mod grants;
pub(crate) mod http;
mod lifecycle;
mod panels;
mod proxy_notice;
mod public_paths;
mod record_access;
mod resources;
#[cfg(feature = "livecell-fly-seaorm")]
mod seaorm;
mod session;
mod sso;
mod sso_csp;
mod sso_stateless;
mod sso_validate;
mod stateless_spoke;
#[cfg(test)]
mod tests;
#[cfg(feature = "livecell-fly-seaorm")]
mod totp_vault;
mod two_factor;

pub(crate) use account_error::account_error_of;
pub use account_error::USERNAME_TAKEN_CODE;
pub use admin::FlyAdmin;
#[allow(unused_imports)]
pub use async_export::{
    AsyncExportAction, AsyncExportAuditEvent, AsyncExportHandle, AsyncExportJob,
    AsyncExportNotifier, AsyncExportRunner, AsyncExportSink, AsyncExportStatus, FlyExportInbox,
    MemoryExportSink, StoredExport,
};
pub use audit::FlyRecordAudit;
#[cfg(feature = "livecell-fly-seaorm")]
pub use audit_log::SeaOrmAuditLog;
pub use call_failure::into_resource_error;
pub use config::{FlyAccountConfig, RequireTotpPolicy};
#[cfg(feature = "livecell-fly-seaorm")]
pub use database::FlyDatabaseAccountPlugin;
/// `LivecellPlugin` 在 build 期按生效的 Layout 算出的 head 元素，导入页与账户中心页面据此加载 runtime 与 Alpine。
pub(crate) struct LayoutHead(pub(crate) Vec<kxed_livecell::HeadTag>);
pub use kxed_livecell::fly::account::Tenancy;
pub use resources::FlyAccountResourceError;
#[cfg(feature = "livecell-fly-seaorm")]
pub use seaorm::FlyPanels;
pub use session::{FlyAccounts, FlyActor};
pub use sso::{FlySsoConfig, SsoStrictOriginCheck};
pub use sso_stateless::{SsoRevocationCheck, StatelessSsoClaims};
pub use stateless_spoke::FlyStatelessSpokePlugin;
#[cfg(feature = "livecell-fly-seaorm")]
pub use totp_vault::TotpVault;
pub use two_factor::FlyTwoFactor;

#[cfg(feature = "livecell-fly-seaorm")]
use crate::auth::AuthPrincipal;
use crate::auth::{AnonymousPaths, AuthCapability, AuthGuards};
use crate::session::SessionCapability;
#[cfg(feature = "livecell-fly-seaorm")]
use kxed_core::access::PolicyRegistry;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use std::sync::Arc;

/// Fly 账户路由。常用入口是 [`FlyAccountPlugin::seaorm`]；`new` 只注册账户路由，`SessionPlugin` 与带 session 的 `AuthPlugin` 由应用另行注册，用于自选认证存储或 session 后端。
pub struct FlyAccountPlugin {
    pub(super) accounts: Arc<FlyAccounts>,
    bound_guard: Option<String>,
    pub(super) sso: Option<FlySsoConfig>,
    shared_session_store: bool,
    cookie_fallback: Option<Arc<crate::auth::StatelessCookieFallback>>,
    /// `with_panels` 回调交出的导出与导入路由，随账户路由的 transform 一起并入主 router。
    transfers: Arc<std::sync::Mutex<Option<axum::Router>>>,
    panels_ctx: Option<panels::PanelsCtx>,
}

impl FlyAccountPlugin {
    pub fn new(accounts: Arc<FlyAccounts>) -> Self {
        Self {
            accounts,
            bound_guard: None,
            sso: None,
            shared_session_store: false,
            cookie_fallback: None,
            transfers: Arc::default(),
            panels_ctx: None,
        }
    }

    #[cfg(feature = "livecell-fly-seaorm")]
    pub(super) fn mark_shared_session_store(&mut self, shared: bool) {
        self.shared_session_store = shared;
    }

    /// 配置跨应用统一登录态（SSO），覆盖 TOML `[fly.accounts.sso]`。
    pub fn with_sso(mut self, sso: FlySsoConfig) -> Self {
        self.sso = Some(sso);
        self
    }

    pub(super) fn publish_sso_surface(&self, declaration: &mut PluginDeclaration) {
        session::publish_sso_surface(&self.accounts, self.sso.as_ref(), declaration);
    }

    #[cfg(feature = "livecell-fly-seaorm")]
    pub(super) fn transfer_slot(&self) -> Arc<std::sync::Mutex<Option<axum::Router>>> {
        self.transfers.clone()
    }

    /// 应用自己构造 `AccountService` 时的入口，其余与 [`FlyAccountPlugin::seaorm`] 相同：认证记录与 session 存进 `SeaOrmPlugin` 连接的库，start 时建表，审计 id 列按 `audit.actor_id_type`，认证记录的 namespace 是账户所属 guard 的名字。
    #[cfg(feature = "livecell-fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
    pub fn database(accounts: Arc<FlyAccounts>) -> FlyDatabaseAccountPlugin {
        FlyDatabaseAccountPlugin::new(Self::new(accounts), false)
    }

    /// 打开 `{base}/register` 自助注册页，缺省关闭（没有这条路由）：用户名、密码与确认密码，提交经 [`FlyAccounts::register`] 占登录同一份来源额度、开户并登录，新账户不加入任何租户。
    /// 开户经 `AccountService::register`，没有覆写它的 service 上注册一律 403 `fly_account_denied`。
    pub fn with_registration(mut self) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().open_registration();
        self
    }

    /// 启用账户中心 `{base}/tokens` 个人 API Token 自助管理页与服务端能力目录白名单，默认关闭。
    pub fn with_api_tokens(
        mut self,
        abilities: impl IntoIterator<Item = kxed_livecell::fly::account::AbilityOption>,
    ) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().with_api_tokens(abilities);
        self
    }

    /// 登录页标题下的一段说明，例如演示账号或「忘记密码请联系管理员」；`Text::msg` 按登录页协商出的语言取应用目录。
    pub fn with_login_subheading(mut self, text: impl Into<kxed_livecell::Text>) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().with_login_subheading(text.into());
        self
    }

    /// 账户页与登录页的品牌标识：账户页写在顶栏左侧，登录页写在面板顶部。应用的品牌位用的什么，这里给同一份。
    pub fn with_account_brand(mut self, brand: kxed_livecell::Html) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().with_account_brand(brand);
        self
    }

    /// 显式设置租户模式（覆盖 TOML `[fly.accounts].tenancy`，默认 `Tenancy::Single`）。
    pub fn with_tenancy(mut self, tenancy: Tenancy) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().with_tenancy(tenancy);
        self
    }

    /// 启用外部登录模式：校验 `login_url` 为合法站内路径，不挂载内置用户名+密码表单路由，未登录拦截与登出重定向到 `login_url`。
    pub fn with_external_login(mut self, login_url: impl Into<String>) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().with_external_login(login_url);
        self
    }

    /// start 时合入主路由的账户路由；前缀来自构造参数 `FlyAccounts`，供 `routes` 命令列出。
    pub(crate) fn route_table(&self) -> Vec<RouteInfo> {
        http::route_table(&self.accounts)
    }

    /// 账户路由自身的声明；数据库入口自己提供 Session 与 Auth，不经这里。
    fn declare_after_security(dependencies: &mut PluginDeclaration) {
        #[cfg(any(feature = "livecell-security", all(feature = "livecell", feature = "security")))]
        dependencies.after::<crate::security::SecurityPlugin>();
        #[cfg(not(any(feature = "livecell-security", all(feature = "livecell", feature = "security"))))]
        let _ = dependencies;
    }
}

impl Plugin for FlyAccountPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<SessionCapability>();
        dependencies.require_capability::<AuthCapability>();
        dependencies.publish(public_paths::login_page(&self.accounts));
        self.publish_sso_surface(dependencies);
        Self::declare_after_security(dependencies);
    }

    fn routes(&self, _config: &kxed_core::ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(self.route_table())
    }

    /// 按精确路径登记 Fly 自己挂载的账户路由（它们自行校验 session），账户路由之下与前缀下应用的路由仍按 `auth.default_policy` 判定；登录页另在 `declare` 里发布为账户所属 guard 的登录页，这个 guard 下要求身份的 Panel 地址据此带着 `return_to` 302 到登录页。
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        let paths = context
            .require_state::<AnonymousPaths>()
            .map_err(|_| "Fly accounts require AuthPlugin to provide AuthCapability")?;
        self.accounts
            .route_paths()
            .try_for_each(|path| paths.register_exact(&path))
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        config::check_session_cookie(probe)
    }

    /// `with_roles` 与 `with_operators` 的核对不读配置，与 start 同一个判定，`config check` 不必执行 `with_panels` 回调就能报出。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        public_paths::check(&self.accounts, probe)?;
        if let Some(sso) = &self.sso {
            sso.validate().map_err(PluginError::config)?;
        }
        self.accounts
            .check_registration()
            .map_err(PluginError::config)
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        self.accounts
            .check_registration()
            .map_err(PluginError::config)?;
        let config = context.config::<FlyAccountConfig>()?;
        let guards = context.require_state::<AuthGuards>()?;
        let guard = self
            .accounts
            .guard()
            .unwrap_or_else(|| guards.default_guard());
        let sessions = guards
            .get(guard.as_str())
            .cloned()
            .filter(|sessions| sessions.supports_sessions());
        let Some(sessions) = sessions else {
            return Err(PluginError::config(format!(
                "Fly accounts require AuthPlugin session authentication on guard `{guard}`"
            )));
        };
        let service = self.accounts.service().map_err(|error| error.to_string())?;
        proxy_notice::warn_if_login_source_is_undeclared(&context.app_state());
        let livecell = context.config::<crate::livecell::LivecellConfig>()?;
        let sso = self.sso.clone().unwrap_or_else(|| config.sso.clone());
        sso.validate().map_err(PluginError::config)?;
        let csp = sso_csp::csp_layer(&livecell, &sso)?;
        let form_action_origins = sso.form_action_origins();
        // runtime 在 LivecellPlugin 的 build 里装进 app state，全部 build 先于任何 start。
        let runtime = context
            .app_state()
            .get::<crate::livecell::LivecellRuntime>();
        let token_lifetime = context
            .config::<crate::auth::AuthConfig>()?
            .stateful_of(guard.as_str())
            .token_lifetime;
        let (stateless_sso, spoke_shared_store, cookie_session_backend) = session::install_sso(
            &context,
            &sso,
            guard,
            self.shared_session_store,
            &mut self.cookie_fallback,
        )?;
        self.accounts.install(session::Installed {
            auth: sessions,
            tenancy: self.accounts.resolve_tenancy(config.tenancy),
            config: config.clone(),
            sso,
            stateless_sso,
            spoke_shared_store,
            cookie_session_backend,
            token_lifetime,
            runtime,
            theme: context
                .app_state()
                .get::<crate::livecell::assets::ThemeScript>()
                .and_then(|theme| theme.0.clone()),
            layout_head: context
                .app_state()
                .get::<LayoutHead>()
                .map(|head| head.0.clone())
                .unwrap_or_default(),
            #[cfg(feature = "livecell-fly-seaorm")]
            impersonation: context
                .app_state()
                .get::<PolicyRegistry>()
                .is_some_and(|policies| policies.contains::<AuthPrincipal>()),
            #[cfg(feature = "mesh-iam")]
            mesh_iam: session::resolve_mesh_iam(&context),
        })?;
        if let Err(error) = context.provide(self.accounts.as_ref().clone()) {
            self.accounts.uninstall().map_err(|e| e.to_string())?;
            return Err(error);
        }
        let router = http::router(self.accounts.clone(), config.max_form_bytes).layer(csp);
        let transfers = self.transfers.clone();
        let result = context
            .http_transform(HttpStage::ApplicationHooks, move |graphs| {
                let merged = match transfers.lock().ok().and_then(|mut slot| slot.take()) {
                    Some(extra) => router.merge(extra),
                    None => router,
                };
                graphs
                    .merge_main(merged)
                    .map_main(|main| sso_csp::apply_form_action_middleware(main, form_action_origins))
            })
            .and_then(|()| {
                // 绑定放在最后，失败时这里不必撤回；只撤回自己成立的绑定，别的 FlyAccounts 占着的不动。
                service.set_guard(guard.as_str()).then_some(()).ok_or_else(|| {
                    PluginError::config(format!("the Fly account service is already bound to another guard than `{guard}`; FlyAccounts binds it at start, so give each FlyAccounts its own service"))
                })
            });
        if let Err(error) = result {
            self.accounts.uninstall().map_err(|e| e.to_string())?;
            return Err(error);
        }
        self.accounts.ensure_default_tenant_on_start().await;
        self.accounts.install_auto_mesh_iam(&context.app_state());
        self.bound_guard = Some(guard.to_string());
        if let Some(register) = self.panels_ctx.take() {
            panels::run_panels_ctx(self, register, &context).await?;
        }
        Ok(())
    }

    async fn shutdown(&mut self, _context: PluginStop) -> PluginResult {
        if let Some(fallback) = self.cookie_fallback.take() {
            fallback.clear();
        }
        let uninstalled = self.accounts.uninstall();
        let released = match self.bound_guard.take() {
            Some(guard) => self.accounts.service().map(|s| s.clear_guard(&guard)),
            None => Ok(()),
        };
        uninstalled.and(released).map_err(|e| e.to_string().into())
    }
}
