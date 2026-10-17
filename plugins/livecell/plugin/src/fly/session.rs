use super::{FlyAccountConfig, FlyAdmin};
use kxed_core::GuardName;
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};
use kxed_livecell_fly::{
    account::{AccountError, AccountService, SharedAccountService},
    authorize_bounded, AccountLinks, PanelAccess,
};
use kxed_plugin_auth::{
    AuthError, AuthKind, AuthSessionValidator, AuthSessions, StoredAuthSession, UnavailableCause,
};
use kxed_plugin_session::Session;
use std::sync::{Arc, OnceLock, RwLock};

pub(super) const PENDING_KEY: &str = "fly.challenge";
pub(super) const NOTICE_KEY: &str = "fly.notice";

pub(super) struct Installed {
    pub auth: Arc<AuthSessions>,
    pub config: Arc<FlyAccountConfig>,
    /// 账户页的语言协商与文案目录；没有注册 `LivecellPlugin` 时为 None。
    pub runtime: Option<Arc<crate::LivecellRuntime>>,
}

/// 账户句柄：账户路由的前缀与登录后的落点、所属 guard 与账户 service。克隆共享同一份状态。
#[derive(Clone)]
pub struct FlyAccounts {
    base: Arc<str>,
    home: Arc<str>,
    guard: Option<GuardName>,
    /// `FlyAccountPlugin::seaorm` 到 start 才有连接，service 在那时填入；`new` 构造时立即填入。
    service: Arc<OnceLock<SharedAccountService>>,
    installed: Arc<RwLock<Option<Arc<Installed>>>>,
}

impl FlyAccounts {
    /// `base` 是站内账户路由前缀，`home` 是登录后的站内路径，可以含一个完整的 `{tenant}` 路径段。
    pub fn new(base: &str, home: &str, service: impl AccountService) -> Result<Self, String> {
        let accounts = Self::deferred(base, home)?;
        accounts.provide_service(service)?;
        Ok(accounts)
    }

    pub(super) fn deferred(base: &str, home: &str) -> Result<Self, String> {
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

    /// 账户属于哪套用户体系；省略时为 `auth.default_guard`。
    pub fn with_guard(mut self, guard: &str) -> Result<Self, String> {
        self.guard = Some(GuardName::new(guard).map_err(|error| error.to_string())?);
        Ok(self)
    }

    pub(super) fn guard(&self) -> Option<&GuardName> {
        self.guard.as_ref()
    }

    pub(super) fn install(
        &self,
        auth: Arc<AuthSessions>,
        config: Arc<FlyAccountConfig>,
        runtime: Option<Arc<crate::LivecellRuntime>>,
    ) -> Result<(), String> {
        let mut installed = self
            .installed
            .write()
            .map_err(|_| "Fly account state is unavailable")?;
        if installed.is_some() {
            return Err("Fly accounts are already installed".to_string());
        }
        *installed = Some(Arc::new(Installed {
            auth,
            config,
            runtime,
        }));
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

    /// 只取账户 service 的管理面句柄，不检查调用者是谁、有没有权限：handler 先用 Fly 的 `access` 或 `require_role` 判定，`user` 取自可信的 `Viewer`。
    /// `fly` 运维命令经它开户与管理成员；没有管理面的 service 是应用接线错误，500 `fly_admin_unsupported`，文案指向带管理面的参考实现。
    pub fn admin(&self) -> Result<FlyAdmin<'_>, kxed_core::AppErr> {
        let service = self.service().map_err(super::account_error_of)?;
        service.admin_ref().map(FlyAdmin::from).ok_or_else(|| {
            kxed_core::AppErr::internal("the AccountService in use has no admin operations; FlyAccountPlugin::seaorm(..) provides them")
                .with_code(super::admin::ADMIN_UNSUPPORTED_CODE)
        })
    }

    /// 当前租户里这个 viewer 的成员角色，每次调用都重读成员表；没选租户、不是成员或 service 没有管理面时为 `None`。
    /// 业务 service 据此判定租户内的权限，`require_role` 用的 `Grants` 也来自这里。
    pub async fn member_role(&self, viewer: &Viewer) -> Result<Option<String>, AccountError> {
        self.role_of(viewer.subject(), viewer.tenant()).await
    }

    pub(super) async fn role_of(
        &self,
        subject: Option<&str>,
        tenant: Option<&str>,
    ) -> Result<Option<String>, AccountError> {
        let (Some(user), Some(tenant)) = (
            subject.and_then(|subject| subject.parse::<i64>().ok()),
            tenant,
        ) else {
            return Ok(None);
        };
        match self.service()?.admin_ref() {
            Some(admin) => admin.role(user, tenant).await,
            None => Ok(None),
        }
    }

    pub fn path(&self, action: &str) -> String {
        format!("{}/{action}", self.base)
    }

    pub(super) fn route_paths(&self) -> impl Iterator<Item = String> + '_ {
        super::http::routes().map(|action| self.path(action))
    }

    pub(crate) fn home(&self, tenant: Option<&str>) -> String {
        match tenant {
            Some(tenant) => {
                let encoded = percent_encoding::utf8_percent_encode(
                    tenant,
                    percent_encoding::NON_ALPHANUMERIC,
                );
                self.home.replace("{tenant}", &encoded.to_string())
            }
            None if self.home.contains("{tenant}") => self.path("profile"),
            None => self.home.to_string(),
        }
    }

    /// `path` 在 home 的 `{tenant}` 段上写的租户不是 viewer 当前租户时为真：只有这时换租户才可能进得去。
    pub(crate) fn is_other_tenant_path(&self, path: &str, viewer: &Viewer) -> bool {
        let home: Vec<&str> = self.home.split('/').collect();
        let Some(index) = home.iter().position(|segment| *segment == "{tenant}") else {
            return false;
        };
        let segments: Vec<&str> = path.split('/').collect();
        if segments.len() <= index || segments[..index] != home[..index] {
            return false;
        }
        let named = percent_encoding::percent_decode_str(segments[index]).decode_utf8_lossy();
        viewer.tenant() != Some(named.as_ref())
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

    pub async fn is_session_valid(&self, viewer: &Viewer) -> Result<bool, AccountError> {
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
        // Viewer 表达不了 token 的 abilities 上限，Panel 只认浏览器 session 记录。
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
            AuthError::unavailable_by(UnavailableCause::ValidatorFailed, error)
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
            .is_session_valid(viewer)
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
            .is_session_valid(viewer)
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

    /// 显示名（没填时用用户名）与租户名取自账户 service，角色是当前租户里的成员角色。
    async fn profile(&self, viewer: &Viewer) -> Result<ViewerProfile, String> {
        let service = self.service().map_err(|error| error.to_string())?;
        let (profile, tenants, role) = futures_util::try_join!(
            service.profile(viewer),
            service.tenants(viewer),
            self.member_role(viewer),
        )
        .map_err(|error| error.to_string())?;
        let tenants = tenants
            .into_iter()
            .map(|tenant| {
                let current = viewer.tenant() == Some(tenant.id.as_str());
                ViewerTenant::new(tenant.id, tenant.name).current(current)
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
            tenants,
        })
    }

    /// Panel 顶栏的缺省账户菜单指向这套账户路由：账户页、退出确认页与租户切换确认页。
    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: self.path("profile"),
            sign_out: self.path("logout"),
            switch_tenant: self.path("tenant"),
        })
    }
}

fn safe_path(path: &str) -> bool {
    path.len() <= 1024
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['?', '#', '\\', '%'])
        && !path
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
        && !path.split('/').any(|segment| matches!(segment, "." | ".."))
}
