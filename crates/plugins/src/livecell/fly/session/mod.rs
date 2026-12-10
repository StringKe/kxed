use super::{FlyAccountConfig, FlyAdmin, FlyConfig, FlySsoConfig};
use crate::auth::{
    AuthError, AuthKind, AuthSessionValidator, AuthSessions, PasskeyConfig, PasskeyConfigError,
    PasskeyStore, SharedPasskeyStore, StoredAuthSession, UnavailableCause,
};
use crate::session::Session;
use kxed_core::auth::Authorizer;
use kxed_core::plugin::PluginError;
use kxed_core::{AppErr, GuardName, GuardNameError};
use kxed_livecell::fly::account::{
    AbilityOption, AccountError, AccountLifecycleSink, AccountProfile, AccountService,
    LoginFieldConfig, McpGuideConfig, SharedAccountService, Tenancy,
};
use kxed_livecell::fly::{AppLink, PanelShellHandle};
use kxed_livecell::sdui::{Brand, SchemaRender};
use kxed_livecell::{Html, Language, RenderCtx, Text, Viewer};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

mod access;
mod login;
mod paths;
mod register;
mod roles;
mod sso;

pub use access::{fly_access_schema_fragment, FLY_APP_ACCESS_ACTION, FLY_PANEL_ACCESS_ACTION};
pub(in crate::livecell::fly) use access::expand_admin_url;
pub use kxed_livecell::fly::account::FlyActor;
pub(in crate::livecell::fly) use login::PendingChallenge;
use paths::checked_account_paths;
pub(in crate::livecell::fly) use sso::{install_sso, publish_sso_surface};

pub(super) const PENDING_KEY: &str = "fly.challenge";
pub(super) const PENDING_TOTP_KEY: &str = "fly.totp_enrollment";
pub(super) const NOTICE_KEY: &str = "fly.notice";
pub(in crate::livecell::fly) const SSO_NEXT_KEY: &str = "fly.sso.next";
pub(in crate::livecell::fly) const PASSKEY_REG_KEY: &str = "fly.passkey.reg";
pub(in crate::livecell::fly) const PASSKEY_AUTH_KEY: &str = "fly.passkey.auth";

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
    external_login: Option<Arc<str>>,
    guard: Option<GuardName>,
    tenancy_override: Option<Tenancy>,
    self_signup: bool,
    stateless_spoke: bool,
    pub(in crate::livecell::fly) api_token_abilities: Option<Arc<[AbilityOption]>>,
    pub(in crate::livecell::fly) mcp_guide: Option<Arc<McpGuideConfig>>,
    pub(in crate::livecell::fly) tokens_extra_cards: Vec<(String, Html)>,
    passkeys_configured: bool,
    passkeys: Arc<RwLock<Option<Arc<PasskeyRuntime>>>>,
    login_field: LoginFieldConfig,
    login_subheading: Option<Text>,
    /// 账户页顶栏与登录页面板上的品牌标识，应用不给时账户页不带品牌。
    account_brand: Option<Html>,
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
            external_login: None,
            guard: None,
            tenancy_override: None,
            self_signup: false,
            stateless_spoke: false,
            api_token_abilities: None,
            mcp_guide: None,
            tokens_extra_cards: Vec::new(),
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

    pub(in crate::livecell::fly) fn mark_stateless_spoke(mut self) -> Self {
        self.stateless_spoke = true;
        self
    }

    /// 启用 Passkey（WebAuthn / FIDO2）登录与账户中心通行密钥管理，使用指定的 [`PasskeyStore`]。
    pub fn with_passkeys(
        mut self,
        config: PasskeyConfig,
        store: impl PasskeyStore,
    ) -> Result<Self, PasskeyConfigError> {
        let webauthn = config.build_webauthn()?;
        let runtime = Arc::new(PasskeyRuntime {
            webauthn,
            store: SharedPasskeyStore::new(store),
        });
        if let Ok(mut guard) = self.passkeys.write() {
            *guard = Some(runtime);
        }
        self.passkeys_configured = true;
        Ok(self)
    }

    /// 在 `start()` 之前预先声明已启用 Passkey（供数据库入口在启动前即暴露完整路由清单）。
    #[cfg(feature = "livecell-fly-seaorm")]
    pub(in crate::livecell::fly) fn mark_passkeys_enabled(mut self) -> Self {
        self.passkeys_configured = true;
        self
    }

    /// 在 `start()` 时装配 Passkey 运行期上下文（如 `SqlPasskeyStore` 建表完成后注入）。
    #[cfg(feature = "livecell-fly-seaorm")]
    pub(in crate::livecell::fly) fn install_passkeys(
        &self,
        config: PasskeyConfig,
        store: SharedPasskeyStore,
    ) -> Result<(), PasskeyConfigError> {
        let webauthn = config.build_webauthn()?;
        let runtime = Arc::new(PasskeyRuntime { webauthn, store });
        if let Ok(mut guard) = self.passkeys.write() {
            *guard = Some(runtime);
        }
        Ok(())
    }

    /// 当前是否已启用 Passkey。
    pub fn passkeys_enabled(&self) -> bool {
        self.passkeys_configured
            || self
                .passkeys
                .read()
                .ok()
                .is_some_and(|guard| guard.is_some())
    }

    pub(in crate::livecell::fly) fn passkey_runtime(&self) -> Option<Arc<PasskeyRuntime>> {
        self.passkeys
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// 无状态 Spoke 场景下按当前请求头动态解析 `sso.login_url` 中的 `{host}` / `{scheme}`，
    /// 推导 Hub 账户中心目标地址（`{hub_base}/{action}`），并将相对 `return_to` 展开为完整子站地址（经 `allowed_redirect_hosts` 校验），
    /// 供 Hub 账户中心「返回后台」直接回到原业务子站。
    pub(in crate::livecell::fly) fn hub_account_redirect(
        &self,
        headers: &axum::http::HeaderMap,
        action: &str,
        return_to: Option<&str>,
    ) -> Option<String> {
        if !self.stateless_spoke {
            return None;
        }
        let installed = self.installed().ok()?;
        let resolved_login = installed.sso.resolve_login_url(headers, None)?;
        let hub_base = derive_hub_account_base(&resolved_login)?;
        let mut target = format!("{hub_base}/{action}");
        if let Some(back) = return_to.and_then(|raw| self.return_path(raw)) {
            let expanded = installed.sso.expand_next(&back, headers, None);
            let encoded = kxed_utils::codec::encode_url_component(&expanded);
            target.push_str(&format!("?return_to={encoded}"));
        }
        Some(target)
    }

    /// 账户工作区页面统一解析当前用户资料：无状态 SSO 场景优先使用 SSO 载荷里的 `display_name` / `email`，
    /// 避免在头像旁退化成裸雪花 ID。
    pub(in crate::livecell::fly) async fn resolve_account_profile(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountProfile, AccountError> {
        if self.stateless_spoke || viewer.auth_session().is_none() {
            if let Some(claims) = self.stateless_claims(viewer) {
                return Ok(AccountProfile::with_identifier(
                    claims.display_name(),
                    claims.email.as_deref().unwrap_or(claims.user_id.as_str()),
                    false,
                ));
            }
        }
        match self.service()?.profile(viewer).await {
            Ok(profile) => Ok(profile),
            Err(AccountError::SignedOut | AccountError::NotFound) => {
                if let Some(claims) = self.stateless_claims(viewer) {
                    Ok(AccountProfile::with_identifier(
                        claims.display_name(),
                        claims.email.as_deref().unwrap_or(claims.user_id.as_str()),
                        false,
                    ))
                } else {
                    Err(AccountError::SignedOut)
                }
            }
            Err(error) => Err(error),
        }
    }

    pub(in crate::livecell::fly) fn register_panel_shells(&self, shells: Vec<PanelShellHandle>) {
        if shells.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.panel_shells.write() {
            for shell in shells {
                if let Some(existing) = guard.iter_mut().find(|item| item.id == shell.id) {
                    *existing = shell;
                } else {
                    guard.push(shell);
                }
            }
        }
    }

    /// 按 `return_to` 前缀 -> `home` 路径 -> 首个已注册 Panel 的顺序解析宿主 Panel 壳层句柄。
    pub(in crate::livecell::fly) fn resolve_panel_shell(
        &self,
        return_to: Option<&str>,
    ) -> Option<PanelShellHandle> {
        let guard = self.panel_shells.read().ok()?;
        if guard.is_empty() {
            return None;
        }
        if let Some(target) = return_to.and_then(|raw| self.return_path(raw)) {
            if let Some(matched) = guard.iter().find(|shell| shell.matches_path(&target)) {
                return Some(matched.clone());
            }
        }
        if let Some(matched) = guard.iter().find(|shell| shell.matches_path(&self.home)) {
            return Some(matched.clone());
        }
        guard.first().cloned()
    }

    /// 账户页/认证页/错误页最终生效的品牌 HTML：显式调用 `with_account_brand` 时优先用覆盖值，
    /// 否则自动继承宿主 `Panel::brand(...)`（Logo + 产品名 + 链接），不再要求应用重复配置。
    pub(crate) fn effective_brand_html(
        &self,
        return_to: Option<&str>,
        language: &Language,
    ) -> Option<Html> {
        if let Some(explicit) = self.account_brand.as_ref() {
            return Some(explicit.clone());
        }
        let shell = self.resolve_panel_shell(return_to)?;
        let ctx = RenderCtx::new("kxed-account-brand", 0)
            .with_locale(language.locale(), language.catalog());
        Some(ctx.render(shell.brand))
    }

    /// 降级 `PanelLayout` 用的 `Brand`：未显式覆盖时直接继承宿主 Panel 的 `Brand`。
    pub(in crate::livecell::fly) fn effective_panel_brand(
        &self,
        return_to: Option<&str>,
    ) -> Option<Brand> {
        if self.account_brand.is_some() {
            return None;
        }
        self.resolve_panel_shell(return_to)
            .map(|shell| shell.brand)
    }

    /// 登记跨应用切换器候选应用清单（运行期按真实 `Authorizer` 对 `Fly::App.Access` 过滤后返回）。
    #[must_use]
    pub fn with_accessible_apps(self, apps: impl IntoIterator<Item = AppLink>) -> Self {
        self.set_registered_apps(apps);
        self
    }

    /// 配置完整应用启动器（App Launcher）跳转地址；为空或仅空白时清除。
    #[must_use]
    pub fn with_app_launcher(mut self, url: impl Into<String>) -> Self {
        let url = url.into();
        let trimmed = url.trim();
        self.app_launcher_url = (!trimmed.is_empty()).then(|| Arc::from(trimmed));
        self
    }

    /// 当前生效的应用启动器地址：启动后读取 `Installed.app_launcher_url`（跨克隆共享），启动前读当前句柄配置。
    pub fn app_launcher_url(&self) -> Option<String> {
        if let Ok(state) = self.installed() {
            if let Some(url) = state.app_launcher_url.as_ref() {
                return Some(url.to_string());
            }
        }
        self.app_launcher_url.as_deref().map(str::to_owned)
    }

    /// 替换当前已登记的跨应用切换器候选清单（供 Hub / Spoke 清单同步后热更新）。
    pub fn set_registered_apps(&self, apps: impl IntoIterator<Item = AppLink>) {
        if let Ok(mut guard) = self.registered_apps.write() {
            *guard = apps.into_iter().collect();
        }
    }

    /// 追加单个候选应用入口到跨应用切换器清单。
    pub fn register_app(&self, app: AppLink) {
        if let Ok(mut guard) = self.registered_apps.write() {
            guard.push(app);
        }
    }

    pub(super) fn registered_apps(&self) -> Vec<AppLink> {
        self.registered_apps
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub(in crate::livecell::fly) fn push_lifecycle_sink(&self, sink: AccountLifecycleSink) {
        if let Ok(mut guard) = self.lifecycle.write() {
            guard.push(sink);
        }
    }

    pub(in crate::livecell::fly) fn lifecycle_sinks(&self) -> Vec<AccountLifecycleSink> {
        self.lifecycle
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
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
    /// start 时把同一个 guard 交给账户 service（`AccountService::set_guard`），service 一侧不再另写。
    pub fn with_guard(mut self, guard: impl AsRef<str>) -> Result<Self, GuardNameError> {
        self.guard = Some(GuardName::new(guard.as_ref())?);
        Ok(self)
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

    pub(super) fn installed(&self) -> Result<Arc<Installed>, AccountError> {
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

    /// 不带调用者的管理面句柄，给命令、Seeder 与没有登录者的 handler（自助注册另有 `register`）；代登录者写入用 [`Self::admin_for`]，否则不按他的上限判定。
    /// 角色按本句柄上的 `with_roles` 登记核对。没有管理面的 service 是应用接线错误，500 `fly_admin_unsupported`，文案指向带管理面的参考实现。
    pub fn admin(&self) -> Result<FlyAdmin<'_>, AppErr> {
        let service = self.service().map_err(super::account_error_of)?;
        let admin = service.admin_ref();
        admin.map(|admin| FlyAdmin::registered(admin, self)).ok_or_else(|| {
            AppErr::wiring("the AccountService in use has no admin operations; FlyAccountPlugin::seaorm(..) provides them")
                .with_code(super::admin::ADMIN_UNSUPPORTED_CODE)
        })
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

    /// 为 `FlyAccounts` 认证产出的 `Viewer` 挂载 `Authorizer`、`PrincipalUid` 与 `AuthContext`，
    /// 使 `/account/*` 原生路由挂载宿主 `PanelFrame` 时，侧栏 Resource 权限判定（`viewer.can_action`）与 Livecell `/admin/*` 路由完全一致。
    pub(super) fn enrich_viewer(
        &self,
        mut viewer: Viewer,
        identity: Option<&kxed_core::Identity>,
    ) -> Viewer {
        if !viewer.is_authenticated() {
            return viewer;
        }
        if let Ok(installed) = self.installed() {
            if let Some(authorizer) = installed.authorizer.as_ref() {
                viewer = viewer.with_authorizer(Arc::clone(authorizer));
            }
        }
        if let Some(identity) = identity {
            if let Ok(uid) =
                kxed_core::auth::PrincipalUid::new(identity.guard().as_str(), identity.subject())
            {
                viewer = viewer.with_principal(uid);
            }
            viewer = viewer.with_auth_context(kxed_core::auth::AuthContext::from_identity(identity));
        } else if viewer.principal().is_none() {
            if let (Some(guard), Some(subject)) = (viewer.guard(), viewer.subject()) {
                if let Ok(uid) = kxed_core::auth::PrincipalUid::new(guard, subject) {
                    viewer = viewer.with_principal(uid);
                }
            }
            let mut auth_ctx = viewer.auth_context().clone();
            if auth_ctx.tenant.is_none() {
                auth_ctx.tenant = viewer.tenant().map(str::to_owned);
            }
            viewer = viewer.with_auth_context(auth_ctx);
        }
        viewer
    }

    pub(super) async fn current(&self, session: &Session) -> Result<Option<Viewer>, AccountError> {
        Ok(self
            .installed()?
            .auth
            .authenticate_session(session)
            .await
            .map_err(auth_error)?
            .as_ref()
            .map(|identity| {
                self.enrich_viewer(
                    crate::livecell::assembly::viewer(Some(identity)),
                    Some(identity),
                )
            }))
    }

    pub(in crate::livecell::fly) fn effective_sso(&self) -> FlySsoConfig {
        self.installed()
            .map(|state| state.sso.clone())
            .unwrap_or_default()
    }

    pub async fn is_session_valid(&self, viewer: &Viewer) -> Result<bool, AppErr> {
        self.session_matches(viewer)
            .await
            .map_err(super::account_error_of)
    }

    async fn session_matches(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let installed = self.installed()?;
        if let Some(session) = viewer.auth_session() {
            let auth = &installed.auth;
            if viewer.guard() != Some(auth.guard().as_str()) {
                return Ok(false);
            }
            let record = if installed.cookie_session_backend {
                auth.session_in_store(session).await.map_err(auth_error)?
            } else {
                auth.session(session).await.map_err(auth_error)?
            };
            let Some(record) = record else {
                return Ok(false);
            };
            // Viewer 不带 token 的 abilities 上限，Panel 只认浏览器 session 记录；`actor_of` 与 `member_role_of` 另读记录核对。
            return Ok(record.kind == AuthKind::Session
                && viewer.subject() == Some(record.subject.as_str())
                && viewer.tenant() == record.tenant.as_deref());
        }
        let Some(rt) = installed.stateless_sso.as_ref() else {
            return Ok(false);
        };
        if viewer.guard() != Some(rt.guard().as_str()) {
            return Ok(false);
        }
        let Some(subject) = viewer.subject() else {
            return Ok(false);
        };
        Ok(rt.is_claims_valid(subject, viewer.tenant()).await)
    }
}

impl AuthSessionValidator for FlyAccounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let Some(stamp) = &session.principal.security_stamp else {
            return Ok(false);
        };
        if self
            .installed()
            .ok()
            .is_some_and(|installed| installed.spoke_shared_store)
        {
            return Ok(true);
        }
        let viewer = crate::livecell::assembly::viewer(Some(&session.identity()?));
        let unavailable = |error: AccountError| {
            AuthError::unavailable_detailed(UnavailableCause::ValidatorFailed, error)
        };
        self.service()
            .map_err(unavailable)?
            .is_session_valid(&viewer, stamp)
            .await
            .map_err(unavailable)
    }
}

/// 认证层的 `Unauthorized` 是已签发的记录或身份不再成立；登录与挑战页签发记录时的 `Unauthorized` 由 `establish` 映射成凭据错误。
pub(super) fn auth_error(error: AuthError) -> AccountError {
    match error {
        AuthError::Unauthorized => AccountError::SignedOut,
        AuthError::Invalid => AccountError::Denied,
        AuthError::Capacity => AccountError::RateLimited,
        AuthError::Unavailable => AccountError::Unavailable,
    }
}

fn derive_hub_account_base(login_url: &str) -> Option<String> {
    let trimmed = login_url
        .trim()
        .split(['?', '#'])
        .next()?
        .trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.strip_suffix("/login").unwrap_or(trimmed);
    if let Some(scheme_pos) = stripped.find("://") {
        let rest = &stripped[scheme_pos + 3..];
        if !rest.contains('/') {
            return Some(format!("{stripped}/account"));
        }
    } else if stripped.is_empty() {
        return Some("/account".to_owned());
    }
    Some(stripped.to_owned())
}

#[cfg(test)]
mod hub_base_tests {
    use super::derive_hub_account_base;
    use crate::livecell::fly::FlySsoConfig;
    use axum::http::{header::HOST, HeaderMap, HeaderValue};

    #[test]
    fn derives_hub_account_base_from_login_url() {
        assert_eq!(
            derive_hub_account_base("https://hub.example.com/account/login").as_deref(),
            Some("https://hub.example.com/account")
        );
        assert_eq!(
            derive_hub_account_base("http://127.0.0.1:18000/account/login?next=%2Fadmin")
                .as_deref(),
            Some("http://127.0.0.1:18000/account")
        );
        assert_eq!(
            derive_hub_account_base("https://hub.example.com/auth/login/").as_deref(),
            Some("https://hub.example.com/auth")
        );
        assert_eq!(
            derive_hub_account_base("https://hub.example.com/login").as_deref(),
            Some("https://hub.example.com/account")
        );
        assert_eq!(derive_hub_account_base("   "), None);
    }

    #[test]
    fn resolves_host_placeholder_and_expands_cross_site_return_to() {
        let sso = FlySsoConfig::enabled()
            .with_login_url("http://{host}:18000/account/login")
            .with_allowed_redirect_hosts(["127.0.0.1", "192.168.22.206"]);
        let mut headers = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_static("127.0.0.1:18040"));

        let resolved = sso
            .resolve_login_url(&headers, None)
            .expect("host placeholder resolves");
        assert_eq!(resolved, "http://127.0.0.1:18000/account/login");
        let hub_base = derive_hub_account_base(&resolved).expect("hub base derived");
        assert_eq!(hub_base, "http://127.0.0.1:18000/account");

        let expanded = sso.expand_next("/admin", &headers, None);
        assert_eq!(expanded, "http://127.0.0.1:18040/admin");
        assert_eq!(
            sso.validate_next(&expanded, &["/account"]).as_deref(),
            Some("http://127.0.0.1:18040/admin")
        );
        assert_eq!(
            sso.validate_next("https://evil.example/steal", &["/account"]),
            None
        );
    }
}
