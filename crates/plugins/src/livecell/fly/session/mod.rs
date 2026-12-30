use super::http::status::RenderedFragment;
use super::{FlyAccountConfig, FlyAdmin, FlyConfig, FlySsoConfig};
use crate::auth::{AuthSessions, SharedPasskeyStore};
use kxed_core::auth::Authorizer;
use kxed_core::plugin::PluginError;
use kxed_core::{AppErr, GuardName, GuardNameError};
use kxed_livecell::Text;
use kxed_livecell::fly::account::{
    AbilityOption, AccountError, AccountLifecycleSink, AccountService, LoginFieldConfig,
    McpGuideConfig, SharedAccountService, Tenancy,
};
use kxed_livecell::fly::{AppLink, PanelShellHandle};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

mod access;
mod login;
mod paths;
mod reauth;
mod register;
mod roles;
mod shell;
mod sso;
mod sso_mesh;
#[cfg(feature = "testing")]
mod testing;
#[cfg(test)]
mod tests;
mod validate;

pub(in crate::livecell::fly) use access::expand_admin_url;
pub use access::{
    AppAccessPolicyConfig, FLY_APP_ACCESS_ACTION, FLY_PANEL_ACCESS_ACTION, app_access_policies,
    assert_no_wildcard_app_access, fly_access_schema_fragment, scoped_app_admin_policies,
};
pub use kxed_livecell::fly::account::FlyActor;
pub(in crate::livecell::fly) use login::{EstablishContext, PendingChallenge};
use paths::checked_account_paths;
pub(in crate::livecell::fly) use sso::{install_sso, publish_sso_surface};
pub(super) use validate::auth_error;

pub(super) const PENDING_KEY: &str = "fly.challenge";
pub(super) const PENDING_TOTP_KEY: &str = "fly.totp_enrollment";
pub(super) const RECOVERY_CODES_FLASH_KEY: &str = "fly.recovery_codes_flash";
pub(super) const NOTICE_KEY: &str = "fly.notice";
pub(in crate::livecell::fly) const SSO_NEXT_KEY: &str = "fly.sso.next";
pub(in crate::livecell::fly) const COMPLIANCE_NEXT_KEY: &str = "fly.compliance.next";
pub(in crate::livecell::fly) const PASSKEY_REG_KEY: &str = "fly.passkey.reg";
pub(in crate::livecell::fly) const PASSKEY_AUTH_KEY: &str = "fly.passkey.auth";
pub(in crate::livecell::fly) const REAUTH_PENDING_KEY: &str = "fly.reauth.pending";
pub(in crate::livecell::fly) const REAUTH_COMPLETED_KEY: &str = "fly.reauth.completed";

/// Passkey 运行期上下文（已校验的 `Webauthn` 引擎与持久化存储）。
pub(in crate::livecell::fly) struct PasskeyRuntime {
    pub webauthn: webauthn_rs::Webauthn,
    pub store: SharedPasskeyStore,
}

pub(in crate::livecell::fly) struct Installed {
    pub auth: Arc<AuthSessions>,
    pub config: Arc<FlyAccountConfig>,
    pub dev_login: Option<super::FlyDevLoginConfig>,
    pub fly_config: Arc<FlyConfig>,
    pub tenancy: Tenancy,
    pub sso: FlySsoConfig,
    pub stateless_sso: Option<Arc<super::sso_stateless::StatelessSsoRuntime>>,
    pub spoke_shared_store: bool,
    pub cookie_session_backend: bool,
    pub token_lifetime: Duration,
    /// 账户页的语言协商、文案目录与完整静态文档 Layout；没有注册 `LivecellPlugin` 时为 None，配色跟随操作系统。
    pub runtime: Option<Arc<crate::livecell::LivecellRuntime>>,
    pub layout: Option<kxed_livecell::Layout>,
    /// 已注册的统一 `Authorizer`（未注册时 Spoke 访问与跨应用入口判定一律 fail-closed）。
    pub authorizer: Option<Arc<dyn Authorizer>>,
    /// 当前应用的 `app.slug`（用于在跨应用切换菜单中标记当前激活应用）。
    pub app_slug: Option<String>,
    /// 解析后的 SSO / Cedar 主体实体类型（如 `"Employee"`）；`None` 表示沿用 guard 名。
    pub principal_type: Option<String>,
    /// 审计操作者类型覆盖（如 `"employee"`）；`None` 表示沿用 `viewer.guard()`。
    pub audit_actor_type: Option<Arc<str>>,
    /// 插件是否启用了 `{base}/tokens` 个人 API Token 账户页（供跨克隆 `FlyAccounts` 的顶栏菜单感知）。
    pub api_tokens_enabled: bool,
    /// 完整应用启动器（App Launcher）跳转地址（跨克隆共享）。
    pub app_launcher_url: Option<Arc<str>>,
    /// 应用已注册统一 `Authorizer`：用户管理页据此提供「以此用户身份」模拟入口。
    #[cfg(feature = "livecell-fly-seaorm")]
    pub impersonation: bool,
}

/// 账户句柄：账户路由的前缀与登录后的落点、所属 guard 与账户 service。克隆共享同一份状态。
#[derive(Clone)]
pub struct FlyAccounts {
    base: Arc<str>,
    home: Arc<str>,
    tenant_login_homes: BTreeMap<String, String>,
    role_labels: BTreeMap<String, Text>,
    external_login: Option<Arc<str>>,
    guard: Option<GuardName>,
    principal_type: Option<Arc<str>>,
    pub(in crate::livecell::fly) audit_actor_type: Option<Arc<str>>,
    tenancy_override: Option<Tenancy>,
    self_signup: bool,
    stateless_spoke: bool,
    pub(in crate::livecell::fly) api_token_abilities: Option<Arc<[AbilityOption]>>,
    pub(in crate::livecell::fly) token_issuance_paused: Option<Arc<str>>,
    pub(in crate::livecell::fly) installed_token_pause: Arc<OnceLock<Arc<str>>>,
    pub(in crate::livecell::fly) mcp_guide: Option<Arc<McpGuideConfig>>,
    pub(in crate::livecell::fly) customizations: super::customize::AccountCustomizations,
    passkeys_configured: bool,
    passkeys: Arc<RwLock<Option<Arc<PasskeyRuntime>>>>,
    login_field: LoginFieldConfig,
    login_subheading: Option<Text>,
    /// 账户页顶栏与登录页面板上的品牌标识，应用不给时账户页不带品牌。
    account_brand: Option<Arc<RenderedFragment>>,
    /// 完整应用启动器（App Launcher）跳转地址，启动后写入 `Installed` 实现跨克隆共享。
    pub(in crate::livecell::fly) app_launcher_url: Option<Arc<str>>,
    /// `FlyAccountPlugin::seaorm` 到 start 才有连接，service 在那时填入；`new` 构造时立即填入。
    service: Arc<OnceLock<SharedAccountService>>,
    installed: Arc<RwLock<Option<Arc<Installed>>>>,
    lifecycle: Arc<RwLock<Vec<AccountLifecycleSink>>>,
    registered_apps: Arc<RwLock<Vec<AppLink>>>,
    panel_shells: Arc<RwLock<Vec<PanelShellHandle>>>,
}

impl FlyAccounts {
    /// `base` 是站内账户路由前缀，`home` 是登录后的站内路径，可以含一个完整的 `{tenant}` 路径段；不合规则时是 `PluginError::Config`，装配代码直接 `?`。
    pub fn new(base: &str, home: &str, service: impl AccountService) -> Result<Self, PluginError> {
        let accounts = Self::deferred(base, home)?;
        accounts
            .provide_service(service)
            .map_err(PluginError::config)?;
        Ok(accounts)
    }

    pub(super) fn deferred(base: &str, home: &str) -> Result<Self, PluginError> {
        Self::checked_paths(base, home).map_err(PluginError::config)
    }

    fn checked_paths(base: &str, home: &str) -> Result<Self, String> {
        let base = checked_account_paths(base, home)?;
        Ok(Self {
            base: Arc::from(base),
            home: Arc::from(home),
            tenant_login_homes: BTreeMap::new(),
            role_labels: BTreeMap::new(),
            external_login: None,
            guard: None,
            principal_type: None,
            audit_actor_type: None,
            tenancy_override: None,
            self_signup: false,
            stateless_spoke: false,
            api_token_abilities: None,
            token_issuance_paused: None,
            installed_token_pause: Arc::new(OnceLock::new()),
            mcp_guide: None,
            customizations: super::customize::AccountCustomizations::default(),
            passkeys_configured: false,
            passkeys: Arc::new(RwLock::new(None)),
            login_field: LoginFieldConfig::default(),
            login_subheading: None,
            account_brand: None,
            app_launcher_url: None,
            service: Arc::new(OnceLock::new()),
            installed: Arc::new(RwLock::new(None)),
            lifecycle: Arc::new(RwLock::new(Vec::new())),
            registered_apps: Arc::new(RwLock::new(Vec::new())),
            panel_shells: Arc::new(RwLock::new(Vec::new())),
        })
    }

    pub(in crate::livecell::fly) fn base_arc(&self) -> Arc<str> {
        self.base.clone()
    }

    pub(in crate::livecell::fly) fn mark_stateless_spoke(mut self) -> Self {
        self.stateless_spoke = true;
        self
    }

    pub(in crate::livecell::fly) fn is_stateless_spoke(&self) -> bool {
        self.stateless_spoke
    }

    pub(in crate::livecell::fly) fn tokens_forwarded_to_hub(&self) -> bool {
        self.stateless_spoke
            && self
                .installed()
                .ok()
                .is_some_and(|installed| installed.sso.enabled && installed.sso.login_url.is_some())
    }

    pub(super) fn provide_service(&self, service: impl AccountService) -> Result<(), String> {
        self.service
            .set(SharedAccountService::new(service))
            .map_err(|_| {
                "the Fly account service is already set; a FlyAccountPlugin starts once per process"
                    .to_string()
            })
    }

    /// service 未填入只发生在 start 之前，按存储不可用处理。
    pub(super) fn service(&self) -> Result<&SharedAccountService, AccountError> {
        self.service.get().ok_or(AccountError::Unavailable)
    }

    /// 账户属于哪套用户体系；省略时为 `auth.default_guard`。名字与 `AuthGuard::new` 同一规则，不合规则时返回 `GuardNameError`。
    /// start 时把同一个 guard 交给账户 service（`AccountService::set_guard`），service 一侧无需另写。
    pub fn with_guard(mut self, guard: impl AsRef<str>) -> Result<Self, GuardNameError> {
        self.guard = Some(GuardName::new(guard.as_ref())?);
        Ok(self)
    }

    /// 显式指定 SSO 与 Cedar 授权裁决使用的主体实体类型（如 `"Employee"`）。
    #[must_use]
    pub fn with_principal_type(mut self, principal_type: impl Into<String>) -> Self {
        self.principal_type = Some(Arc::from(principal_type.into()));
        self
    }

    pub(in crate::livecell::fly) fn configured_principal_type(&self) -> Option<&str> {
        self.principal_type.as_deref()
    }

    pub(crate) fn resolved_principal_type(&self, guard: Option<&str>) -> Option<String> {
        if let Ok(installed) = self.installed() {
            if guard.is_none_or(|g| g == installed.auth.guard().as_str()) {
                return installed.principal_type.clone();
            }
            return None;
        }
        if guard.is_none_or(|g| self.guard.as_ref().is_none_or(|cfg| cfg.as_str() == g)) {
            return self.principal_type.as_deref().map(str::to_owned);
        }
        None
    }

    /// 显式设置租户模式（覆盖 TOML `[fly.accounts].tenancy`，默认 `Tenancy::Single`）。
    #[must_use]
    pub fn with_tenancy(mut self, tenancy: Tenancy) -> Self {
        self.tenancy_override = Some(tenancy);
        self
    }

    /// 当前生效的租户模式：启动后读取 `Installed.tenancy`（保证所有克隆句柄一致），启动前读显式覆盖或默认 `Tenancy::Single`。
    pub fn tenancy(&self) -> Tenancy {
        self.installed()
            .map(|state| state.tenancy)
            .unwrap_or_else(|_| self.tenancy_override.unwrap_or_default())
    }

    pub(in crate::livecell::fly) fn resolve_tenancy(&self, config: Tenancy) -> Tenancy {
        self.tenancy_override.unwrap_or(config)
    }

    /// 单组织模式启动自动调用：幂等确保默认组织（`"default"`）存在；无管理面或只读 service 静默跳过。
    pub(in crate::livecell::fly) async fn ensure_default_tenant_on_start(&self) {
        if !self.tenancy().is_single() {
            return;
        }
        let Some(admin) = self.service().ok().and_then(|s| s.admin_ref()) else {
            return;
        };
        match admin.ensure_default_tenant().await {
            Ok(_) | Err(AccountError::Denied) => {}
            Err(error) => {
                tracing::warn!(target: "kxed::livecell", %error, "failed to ensure default tenant in single-tenancy mode");
            }
        }
    }

    pub(super) fn guard(&self) -> Option<&GuardName> {
        self.guard.as_ref()
    }

    pub(super) fn install(&self, state: Installed) -> Result<(), String> {
        let mut installed = self
            .installed
            .write()
            .map_err(|_| "Fly account state is unavailable")?;
        if installed.is_some() {
            return Err("Fly accounts are already installed".to_string());
        }
        *installed = Some(Arc::new(state));
        Ok(())
    }

    pub(in crate::livecell::fly) fn installed(&self) -> Result<Arc<Installed>, AccountError> {
        self.installed
            .read()
            .map_err(|_| AccountError::Unavailable)?
            .clone()
            .ok_or(AccountError::Unavailable)
    }

    pub(super) fn uninstall(&self) -> Result<(), AccountError> {
        *self
            .installed
            .write()
            .map_err(|_| AccountError::Unavailable)? = None;
        Ok(())
    }

    /// 用于命令和 Seeder 的管理句柄。应用须在授权后调用，代登录者操作可用 [`Self::admin_for`] 记录操作者。
    /// 没有管理面的 service 是应用接线错误，500 `fly_admin_unsupported`，文案指向带管理面的参考实现。
    pub fn admin(&self) -> Result<FlyAdmin<'_>, AppErr> {
        let service = self.service().map_err(super::account_error_of)?;
        let admin = service.admin_ref();
        admin.map(|admin| FlyAdmin::registered(admin, self)).ok_or_else(|| {
            AppErr::wiring("the AccountService in use has no admin operations; FlyAccountPlugin::seaorm(..) provides them")
                .with_code(super::admin::ADMIN_UNSUPPORTED_CODE)
        })
    }

    /// 只读展示用：不构造接线错误，免得无状态 Spoke 每次刷新都记 ERROR。
    pub(crate) fn admin_if_supported(&self) -> Option<FlyAdmin<'_>> {
        let admin = self.service().ok()?.admin_ref()?;
        Some(FlyAdmin::registered(admin, self))
    }

    /// `fly` 运维命令开户与管理成员用的管理面，审计日志的 `source` 是 `command`。
    pub(in crate::livecell::fly) fn command_admin(&self) -> Result<FlyAdmin<'_>, AppErr> {
        Ok(self.admin()?.in_command())
    }

    /// `GuardAccess` 按 guard 挂载，传进来的身份已是账户所属 guard 的。
    pub(super) async fn role_of_subject(
        &self,
        subject: Option<&str>,
        tenant: Option<&str>,
    ) -> Result<Option<String>, AccountError> {
        let user = subject.and_then(kxed_livecell::fly::account::account_id);
        self.role_in(user, tenant).await
    }

    async fn role_in(
        &self,
        user: Option<i64>,
        tenant: Option<&str>,
    ) -> Result<Option<String>, AccountError> {
        let (Some(user), Some(tenant)) = (user, tenant) else {
            return Ok(None);
        };
        match self.service()?.admin_ref() {
            Some(admin) => admin.find_role_in_tenant(user, tenant).await,
            None => Ok(None),
        }
    }
}
