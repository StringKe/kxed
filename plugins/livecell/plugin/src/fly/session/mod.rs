use super::{FlyAccountConfig, FlyAdmin};
use kxed_core::plugin::PluginError;
use kxed_core::{AppErr, GuardName, GuardNameError};
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};
use kxed_livecell_fly::{
    account::{AccountError, AccountService, SharedAccountService},
    authorize_bounded,
    panel::MENU_TENANT_LIMIT,
    AccountLinks, PanelAccess,
};
use kxed_plugin_auth::{
    AuthError, AuthKind, AuthSessionValidator, AuthSessions, StoredAuthSession, UnavailableCause,
};
use kxed_plugin_session::Session;
use std::sync::{Arc, OnceLock, RwLock};

mod login;
mod paths;
mod register;
mod roles;

pub use kxed_livecell_fly::account::FlyActor;
use paths::safe_path;
pub(super) use roles::ROLES_NOT_REGISTERED_CODE;

pub(super) const PENDING_KEY: &str = "fly.challenge";
pub(super) const NOTICE_KEY: &str = "fly.notice";

pub(super) struct Installed {
    pub auth: Arc<AuthSessions>,
    pub config: Arc<FlyAccountConfig>,
    /// 账户页的语言协商与文案目录；没有注册 `LivecellPlugin` 时为 None。
    pub runtime: Option<Arc<crate::LivecellRuntime>>,
    /// 应用登记了 `Policy<AuthPrincipal>`：用户管理页据此才给「以此用户身份」，没登记时它的确认页只会是 500。
    #[cfg(feature = "fly-seaorm")]
    pub impersonation: bool,
}

/// 账户句柄：账户路由的前缀与登录后的落点、所属 guard 与账户 service。克隆共享同一份状态。
#[derive(Clone)]
pub struct FlyAccounts {
    base: Arc<str>,
    home: Arc<str>,
    guard: Option<GuardName>,
    registered: roles::Registration,
    self_signup: bool,
    /// `FlyAccountPlugin::seaorm` 到 start 才有连接，service 在那时填入；`new` 构造时立即填入。
    service: Arc<OnceLock<SharedAccountService>>,
    installed: Arc<RwLock<Option<Arc<Installed>>>>,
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
        if !base.is_ascii() || !home.is_ascii() {
            return Err(format!(
                "Fly account paths must be ASCII, got base {base} and home {home}: account routes and redirects use the path as written, while browsers request its percent-encoded form"
            ));
        }
        if !safe_path(base)
            || base == "/"
            || base.contains(['{', '}'])
            || !safe_path(home)
            || home.replace("{tenant}", "").contains(['{', '}'])
            || home.matches("{tenant}").count() > 1
            || home
                .split('/')
                .any(|segment| segment.contains("{tenant}") && segment != "{tenant}")
        {
            return Err("Fly account paths must be local absolute paths".to_string());
        }
        let base = base.trim_end_matches('/');
        if home == base
            || home
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return Err(format!(
                "Fly account home {home} must not be under the account base {base}: the base is reserved for account routes"
            ));
        }
        Ok(Self {
            base: Arc::from(base),
            home: Arc::from(home),
            guard: None,
            registered: roles::Registration::default(),
            self_signup: false,
            service: Arc::new(OnceLock::new()),
            installed: Arc::new(RwLock::new(None)),
        })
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
    pub(in crate::fly) fn command_admin(&self) -> Result<FlyAdmin<'_>, AppErr> {
        Ok(self.admin()?.in_command())
    }

    /// `GuardAccess` 按 guard 挂载，传进来的身份已是账户所属 guard 的。
    pub(super) async fn role_of_subject(
        &self,
        subject: Option<&str>,
        tenant: Option<&str>,
    ) -> Result<Option<String>, AccountError> {
        let user = subject.and_then(kxed_livecell_fly::account::account_id);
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
            Some(admin) => admin.find_role(user, tenant).await,
            None => Ok(None),
        }
    }

    pub(super) async fn current(&self, session: &Session) -> Result<Option<Viewer>, AccountError> {
        Ok(self
            .installed()?
            .auth
            .authenticate_session(session)
            .await
            .map_err(auth_error)?
            .as_ref()
            .map(|identity| crate::assembly::viewer(Some(identity))))
    }

    pub async fn is_session_valid(&self, viewer: &Viewer) -> Result<bool, AppErr> {
        self.session_matches(viewer)
            .await
            .map_err(super::account_error_of)
    }

    async fn session_matches(&self, viewer: &Viewer) -> Result<bool, AccountError> {
        let Some(session) = viewer.auth_session() else {
            return Ok(false);
        };
        let auth = &self.installed()?.auth;
        if viewer.guard() != Some(auth.guard().as_str()) {
            return Ok(false);
        }
        let Some(record) = auth.session(session).await.map_err(auth_error)? else {
            return Ok(false);
        };
        // Viewer 不带 token 的 abilities 上限，Panel 只认浏览器 session 记录；`actor_of` 与 `member_role_of` 另读记录核对。
        Ok(record.kind == AuthKind::Session
            && viewer.subject() == Some(record.subject.as_str())
            && viewer.tenant() == record.tenant.as_deref())
    }
}

impl AuthSessionValidator for FlyAccounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let Some(stamp) = &session.principal.security_stamp else {
            return Ok(false);
        };
        let viewer = crate::assembly::viewer(Some(&session.identity()?));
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
        _ => AccountError::Denied,
    }
}

impl PanelAccess for FlyAccounts {
    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, String> {
        if !self
            .session_matches(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(false);
        }
        self.service()
            .map_err(|error| error.to_string())?
            .allows(panel, viewer, path)
            .await
            .map_err(|error| error.to_string())
    }

    async fn allows_paths(
        &self,
        panel: &str,
        viewer: &Viewer,
        paths: &[String],
    ) -> Result<Vec<bool>, String> {
        if !self
            .session_matches(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(vec![false; paths.len()]);
        }
        let service = self.service().map_err(|error| error.to_string())?;
        authorize_bounded(paths.iter().map(|path| service.allows(panel, viewer, path)))
            .await
            .map_err(|error| error.to_string())
    }

    /// 显示名（没填时用用户名）与租户名取自账户 service，角色是当前租户里的成员角色；Panel 只认 session 记录，角色不必再按 token 范围核对。
    /// 租户只取顶栏要列的数量再多一个，多出的一个让切换器给出「查看全部」；当前租户不在其中时单独核对补上，每次 mount 的查询量不随成员租户数增长。
    async fn profile(&self, viewer: &Viewer) -> Result<ViewerProfile, String> {
        let service = self.service().map_err(|error| error.to_string())?;
        let user = self.account_of(viewer).map_err(|error| error.to_string())?;
        let (profile, mut tenants, role) = futures_util::try_join!(
            service.profile(viewer),
            service.tenants_capped(viewer, None, MENU_TENANT_LIMIT + 1),
            self.role_in(user, viewer.tenant()),
        )
        .map_err(|error| error.to_string())?;
        if let Some(current) = viewer.tenant() {
            if !tenants.iter().any(|tenant| tenant.id == current) {
                let found = service.find_member_tenant(viewer, current).await;
                let found = found.map_err(|error| error.to_string())?;
                tenants.extend(found);
            }
        }
        let tenants = tenants
            .into_iter()
            .map(|tenant| {
                let current = viewer.tenant() == Some(tenant.id.as_str());
                ViewerTenant::new(tenant.id, tenant.name).with_current(current)
            })
            .collect();
        let name = if profile.display_name.trim().is_empty() {
            profile.username
        } else {
            profile.display_name
        };
        Ok(ViewerProfile {
            display_name: Some(name),
            avatar_url: None,
            roles: role.into_iter().collect(),
            menu_tenants: tenants,
        })
    }

    /// Panel 顶栏的缺省账户菜单指向这套账户路由：账户页、退出确认页与租户切换确认页。
    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: self.path("profile"),
            logout: self.path("logout"),
            tenant: self.path("tenant"),
            stop_impersonating: self.path("stop-impersonating"),
        })
    }

    fn role_label(&self, role: &str) -> Option<kxed_livecell::Text> {
        self.registered_role_label(role)
    }
}
