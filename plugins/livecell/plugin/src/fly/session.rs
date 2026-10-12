use super::{FlyAccountConfig, FlyAdmin};
use kxed_core::GuardName;
use kxed_livecell::Viewer;
use kxed_livecell_fly::{
    account::{AccountError, AccountService, SharedAccountService},
    authorize_bounded, PanelAccess,
};
use kxed_plugin_auth::{
    AuthError, AuthKind, AuthSessionValidator, AuthSessions, StoredAuthSession, UnavailableCause,
};
use kxed_plugin_session::Session;
use std::sync::{Arc, RwLock};

pub(super) const PENDING_KEY: &str = "fly.challenge";
pub(super) const NOTICE_KEY: &str = "fly.notice";

pub(super) struct Installed {
    pub auth: Arc<AuthSessions>,
    pub config: Arc<FlyAccountConfig>,
    /// `fly.accounts.trusted_proxy` 在 start 期解析出的结论，登录请求不再逐次查 Security 策略。
    pub trusts_forwarded: bool,
}

#[derive(Clone)]
pub struct FlyAccounts {
    base: Arc<str>,
    home: Arc<str>,
    guard: Option<GuardName>,
    pub(super) service: SharedAccountService,
    installed: Arc<RwLock<Option<Arc<Installed>>>>,
}

impl FlyAccounts {
    pub fn new(base: &str, home: &str, service: impl AccountService) -> Result<Self, String> {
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
            service: SharedAccountService::new(service),
            installed: Arc::new(RwLock::new(None)),
        })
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
        trusts_forwarded: bool,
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
            trusts_forwarded,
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

    /// 账户 service 的管理面；`fly` 运维命令经它开户与管理成员。
    pub fn admin(&self) -> Option<FlyAdmin<'_>> {
        self.service.admin().map(FlyAdmin::from)
    }

    /// 命令与 handler 里直接 `?` 的写法：没有管理面的 service 返回 422，文案指向带管理面的参考实现。
    pub fn require_admin(&self) -> Result<FlyAdmin<'_>, kxed_core::AppErr> {
        self.admin().ok_or_else(|| {
            kxed_core::AppErr::unprocessable("the AccountService in use has no admin operations; FlyAccountPlugin::database(..) with SeaOrmAccountService provides them")
        })
    }

    pub fn path(&self, action: &str) -> String {
        format!("{}/{action}", self.base)
    }

    pub(super) fn route_paths(&self) -> impl Iterator<Item = String> + '_ {
        super::http::routes().map(|action| self.path(action))
    }

    pub(super) fn home(&self, tenant: Option<&str>) -> String {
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

    pub async fn valid(&self, viewer: &Viewer) -> Result<bool, AccountError> {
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
    async fn valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let Some(stamp) = &session.principal.security_stamp else {
            return Ok(false);
        };
        let viewer = crate::assembly::viewer(Some(&session.identity()?));
        self.service
            .session_valid(&viewer, stamp)
            .await
            .map_err(|error| AuthError::unavailable_by(UnavailableCause::ValidatorFailed, error))
    }
}

pub(super) fn auth_error(error: AuthError) -> AccountError {
    match error {
        AuthError::Unauthorized => AccountError::InvalidCredentials,
        AuthError::Invalid => AccountError::Denied,
        AuthError::Capacity => AccountError::RateLimited,
        AuthError::Unavailable => AccountError::Unavailable,
        _ => AccountError::Denied,
    }
}

impl PanelAccess for FlyAccounts {
    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, String> {
        if !self
            .valid(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(false);
        }
        self.service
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
            .valid(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(vec![false; paths.len()]);
        }
        authorize_bounded(
            paths
                .iter()
                .map(|path| self.service.allows(panel, viewer, path)),
        )
        .await
        .map_err(|error| error.to_string())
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
