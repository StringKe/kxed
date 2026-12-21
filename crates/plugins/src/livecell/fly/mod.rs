mod account_error;
mod admin;
mod api_tokens;
mod audit;
#[cfg(feature = "livecell-fly-seaorm")]
mod audit_log;
mod call_failure;
mod commands;
mod compliance;
mod config;
mod customize;
#[cfg(feature = "livecell-fly-seaorm")]
mod database;
#[cfg(feature = "livecell-fly-seaorm")]
mod database_plugin;
#[cfg(feature = "livecell-fly-seaorm")]
mod database_session;
mod dev_login;
#[cfg(feature = "livecell-fly-seaorm")]
mod export;
mod frontend;
pub(crate) mod http;
mod lifecycle;
mod panels;
mod plugin;
mod proxy_notice;
mod public_paths;
mod record_access;
mod resources;
#[cfg(feature = "livecell-fly-seaorm")]
mod seaorm;
mod session;
mod sso;
mod sso_csp;
mod sso_revocation;
mod sso_stateless;
mod sso_validate;
mod stateless_spoke;
mod switcher_sync;
#[cfg(test)]
mod tests;
#[cfg(feature = "livecell-fly-seaorm")]
mod totp_vault;
mod two_factor;

pub use crate::livecell::procedures::register_submit_rejection_hook;
pub(crate) use account_error::account_error_of;
pub use account_error::USERNAME_TAKEN_CODE;
pub use admin::FlyAdmin;
pub use audit::{register_audit_log_presenter, FlyRecordAudit};
#[cfg(feature = "livecell-fly-seaorm")]
pub use audit_log::SeaOrmAuditLog;
pub use call_failure::into_resource_error;
pub use config::{FlyAccountConfig, FlyConfig, RequireTotpPolicy};
pub use customize::{
    AccountHook, AccountPageCtx, AccountPageKind, AccountPageOutcome, AsyncAccountHookRegistry,
    OverrideHookMode,
};
#[cfg(feature = "livecell-fly-seaorm")]
pub use database::FlyDatabaseAccountPlugin;
pub use dev_login::FlyDevLoginConfig;
pub use http::launcher::{
    app_launcher_router, render_app_launcher_html, AppLauncherCard, AppLauncherConfig,
};
pub use kxed_livecell::fly::account::{
    AccountIdentifier, LoginFieldConfig, PasswordHasher, PasswordParams, RecoveryCodeEntry,
    SecurityStamp, Tenancy, TotpEngine, TotpSealer,
};
pub use kxed_livecell::fly::ops::{AuditExtraColumnKind, AuditLogExtraColumn, AuditLogPresenter};
#[cfg(feature = "livecell-fly-seaorm")]
pub use kxed_livecell::fly::seaorm::{AccountTables, AccountTablesError};
pub use plugin::FlyAccountCapability;
pub use resources::FlyAccountResourceError;
#[cfg(feature = "livecell-fly-seaorm")]
pub use seaorm::FlyPanels;
pub use session::{
    fly_access_schema_fragment, FlyAccounts, FlyActor, FLY_APP_ACCESS_ACTION,
    FLY_PANEL_ACCESS_ACTION,
};
pub use sso::{FlySsoConfig, SsoStrictOriginCheck};
pub use sso_revocation::{FlySsoRevocationConfig, SsoRevocationMode, SsoUnavailablePolicy};
pub use sso_stateless::{SsoRevocationCheck, StatelessSsoClaims};
pub use stateless_spoke::FlyStatelessSpokePlugin;
pub use switcher_sync::{
    apply_switcher_entries, filter_switcher_entries, is_loopback_url, is_public_https_url,
    is_safe_switcher_url, is_strict_production_app, SwitcherAppEntry, SwitcherAppsRequest,
    SwitcherAppsSnapshot, SwitcherPublishFailure, SwitcherPublishReport,
};
#[cfg(feature = "mesh")]
pub use switcher_sync::{
    FlySwitcherHub, FlySwitcherSpoke, MESH_METHOD_SWITCHER_APPS, MESH_TOPIC_SWITCHER_UPDATED,
};
#[cfg(feature = "livecell-fly-seaorm")]
pub use totp_vault::TotpVault;
pub use two_factor::FlyTwoFactor;

use kxed_core::command::RouteInfo;
use kxed_core::plugin::{PluginDeclaration, PluginError};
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

    /// 显式指定 SSO 与 Cedar 授权裁决使用的主体实体类型（如 `"Employee"`）。
    pub fn with_principal_type(self, principal_type: impl Into<String>) -> Self {
        let principal_type = principal_type.into();
        self.map_accounts(|a| a.with_principal_type(principal_type))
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
        FlyDatabaseAccountPlugin::new(Self::new(accounts), None)
    }

    pub(super) fn map_accounts(mut self, f: impl FnOnce(FlyAccounts) -> FlyAccounts) -> Self {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = f(accounts.clone());
        self
    }

    /// 打开 `{base}/register` 自助注册页，缺省关闭（没有这条路由）：用户名、密码与确认密码，提交经 [`FlyAccounts::register`] 占登录同一份来源额度、开户并登录，新账户不加入任何租户。
    /// 开户经 `AccountService::register`，没有覆写它的 service 上注册一律 403 `fly_account_denied`。
    pub fn with_registration(self) -> Self {
        self.map_accounts(FlyAccounts::open_registration)
    }

    /// 启用账户中心 `{base}/tokens` 个人 API Token 自助管理页与服务端能力目录白名单，默认关闭。
    pub fn with_api_tokens(
        self,
        abilities: impl IntoIterator<Item = kxed_livecell::fly::account::AbilityOption>,
    ) -> Self {
        self.map_accounts(|a| a.with_api_tokens(abilities))
    }

    /// 显式开启个人 API Token「暂停签发」模式：拒绝所有新签发并隐藏表单与接入指南，保留已有令牌查看与吊销。
    pub fn with_token_issuance_paused(self, reason: impl Into<String>) -> Self {
        let reason = reason.into();
        self.map_accounts(|a| a.with_token_issuance_paused(reason))
    }

    /// 查询当前是否开启个人 API Token「暂停签发」模式及其原因。
    pub fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.accounts.token_issuance_paused_reason()
    }

    /// 在 `{base}/tokens` 个人令牌页底部追加「AI / MCP 接入指南与提示词」卡片。
    pub fn with_mcp_guide(self, guide: kxed_livecell::fly::account::McpGuideConfig) -> Self {
        self.map_accounts(|a| a.with_mcp_guide(guide))
    }

    /// 在账户与认证页标准插槽位置注册异步渲染 Hook（按 `(weight, seq)` 渲染）。
    pub fn with_render_hook<F, Fut, V>(
        self,
        slot: AccountHook,
        scope: kxed_livecell::hooks::HookScope,
        renderer: F,
    ) -> Self
    where
        F: Fn(AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Option<V>> + Send + 'static,
        V: kxed_livecell::RenderSsr + Send + 'static,
    {
        self.map_accounts(|a| a.with_render_hook(slot, scope, renderer))
    }

    /// 在账户与认证页标准插槽位置注册带权重的异步渲染 Hook。
    pub fn with_render_hook_weighted<F, Fut, V>(
        self,
        slot: AccountHook,
        scope: kxed_livecell::hooks::HookScope,
        weight: i32,
        renderer: F,
    ) -> Self
    where
        F: Fn(AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Option<V>> + Send + 'static,
        V: kxed_livecell::RenderSsr + Send + 'static,
    {
        self.map_accounts(|a| a.with_render_hook_weighted(slot, scope, weight, renderer))
    }

    /// 注册同步 `RenderHookRegistration`（与异步账户钩子按 `(weight, seq)` 归并）。
    pub fn with_sync_render_hook(
        self,
        registration: kxed_livecell::hooks::RenderHookRegistration,
    ) -> Self {
        self.map_accounts(|a| a.with_sync_render_hook(registration))
    }

    /// 合并同步 `RenderHookRegistry` 到账户页渲染管线。
    pub fn with_sync_render_hooks(
        self,
        registry: &kxed_livecell::hooks::RenderHookRegistry,
    ) -> Self {
        self.map_accounts(|a| a.with_sync_render_hooks(registry))
    }

    /// 覆写指定账户/认证页：回调收到框架拼好的默认 `AccountPage`，可基于其扩展或返回完整 `Response` 接管。
    pub fn with_page_override<F, Fut>(self, kind: AccountPageKind, handler: F) -> Self
    where
        F: Fn(AccountPageCtx, kxed_livecell::fly::account::AccountPage) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: std::future::Future<Output = AccountPageOutcome> + Send + 'static,
    {
        self.map_accounts(|a| a.with_page_override(kind, handler))
    }

    /// 覆写指定账户/认证页并显式声明 [`OverrideHookMode`]。
    pub fn with_page_override_with<F, Fut>(
        self,
        kind: AccountPageKind,
        mode: OverrideHookMode,
        handler: F,
    ) -> Self
    where
        F: Fn(AccountPageCtx, kxed_livecell::fly::account::AccountPage) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: std::future::Future<Output = AccountPageOutcome> + Send + 'static,
    {
        self.map_accounts(|a| a.with_page_override_with(kind, mode, handler))
    }

    /// 启用 Passkey（WebAuthn / FIDO2）登录与账户中心 `{base}/passkeys` 通行密钥管理页；默认关闭。
    pub fn with_passkeys(
        mut self,
        config: crate::auth::PasskeyConfig,
        store: impl crate::auth::PasskeyStore,
    ) -> Result<Self, crate::auth::PasskeyConfigError> {
        let accounts = Arc::make_mut(&mut self.accounts);
        *accounts = accounts.clone().with_passkeys(config, store)?;
        Ok(self)
    }

    /// 自定义登录页主标识输入框的标签、占位提示、HTML `type` 与 `autocomplete`。
    pub fn with_login_field(self, config: LoginFieldConfig) -> Self {
        self.map_accounts(|a| a.with_login_field(config))
    }

    /// 登录页标题下的一段说明，例如演示账号或「忘记密码请联系管理员」；`Text::msg` 按登录页协商出的语言取应用目录。
    pub fn with_login_subheading(self, text: impl Into<kxed_livecell::Text>) -> Self {
        self.map_accounts(|a| a.with_login_subheading(text.into()))
    }

    /// 账户页与登录页的品牌标识：账户页写在顶栏左侧，登录页写在面板顶部。应用的品牌位用的什么，这里给同一份。
    pub fn with_account_brand(self, brand: impl kxed_livecell::RenderSsr) -> Self {
        self.map_accounts(|a| a.with_account_brand(brand))
    }

    /// 显式设置租户模式（覆盖 TOML `[fly.accounts].tenancy`，默认 `Tenancy::Single`）。
    pub fn with_tenancy(self, tenancy: Tenancy) -> Self {
        self.map_accounts(|a| a.with_tenancy(tenancy))
    }

    /// 登记账户菜单中的角色名称。未登记的角色显示原值。
    pub fn with_role_labels(
        self,
        labels: impl IntoIterator<Item = (impl Into<String>, kxed_livecell::Text)>,
    ) -> Self {
        self.map_accounts(|accounts| accounts.with_role_labels(labels))
    }

    /// 设置登录、切换租户和从账户页返回时的默认首页。路径须为站内固定地址，且在 `home` 的 `{tenant}` 段写明同一租户。
    pub fn with_tenant_login_home(mut self, tenant: &str, path: &str) -> Result<Self, PluginError> {
        Arc::make_mut(&mut self.accounts).set_tenant_login_home(tenant, path)?;
        Ok(self)
    }

    /// 启用外部登录模式：校验 `login_url` 为合法站内路径，不挂载内置用户名+密码表单路由，未登录拦截与登出重定向到 `login_url`。
    pub fn with_external_login(self, login_url: impl Into<String>) -> Self {
        self.map_accounts(|a| a.with_external_login(login_url))
    }

    /// 登记跨应用切换器候选应用清单（运行期按真实 `Authorizer` 对 `Fly::App.Access` 过滤）。
    pub fn with_accessible_apps(
        self,
        apps: impl IntoIterator<Item = kxed_livecell::fly::AppLink>,
    ) -> Self {
        let apps: Vec<_> = apps.into_iter().collect();
        self.map_accounts(|a| a.with_accessible_apps(apps))
    }

    /// 配置完整应用启动器（App Launcher）跳转地址，经 `PanelAccess::app_launcher_url()` 下发到挂载的 Panel。
    pub fn with_app_launcher(self, url: impl Into<String>) -> Self {
        let url = url.into();
        self.map_accounts(|a| a.with_app_launcher(url))
    }

    /// start 时合入主路由的账户路由；前缀来自构造参数 `FlyAccounts`，供 `routes` 命令列出。
    pub(crate) fn route_table(&self) -> Vec<RouteInfo> {
        http::route_table(&self.accounts)
    }

    /// 账户路由自身的声明；数据库入口自己提供 Session 与 Auth，不经这里。
    fn declare_after_security(_dependencies: &mut PluginDeclaration) {
        #[cfg(any(
            feature = "livecell-security",
            all(feature = "livecell", feature = "security")
        ))]
        _dependencies.after_capability::<crate::security::SecurityCapability>();
    }
}
