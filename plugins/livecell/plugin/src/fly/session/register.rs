//! 自助注册：占与网页登录同一份来源额度、开户与签发 cookie 登录在一处完成，新账户不加入任何租户。
//! 匿名访客加进已有租户等于公开这个租户的数据，成员关系由租户管理员另行授予。

use super::FlyAccounts;
use crate::fly::account_error::PASSWORD_TOO_SHORT_CODE;
use crate::fly::account_error_of;
use crate::fly::admin::SERVICE_MISMATCH_CODE;
use kxed_core::AppErr;
use kxed_livecell_fly::account::{AccountError, NewAccount};
use kxed_livecell_fly::seaorm::account::MIN_PASSWORD_CHARS;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_session::Session;
use std::net::IpAddr;

impl FlyAccounts {
    pub(in crate::fly) fn open_registration(mut self) -> Self {
        self.self_signup = true;
        self
    }

    /// 自助注册：按 `source`（handler 的 `ClientIp`）占网页登录同一份来源额度，开户（显示名取用户名，不加入任何租户），再在 `session` 上建立 cookie 登录并轮换 session id，返回新账户 id。
    /// 用户名被占用 409 `username_taken`，密码太短 422 `password_too_short`，名字不合规 422 `fly_invalid_name`，限流 429 `rate_limited`；
    /// 账户 service 不是 `SeaOrmAccountService` 时 500 `fly_account_service_mismatch`。
    pub async fn register(
        &self,
        session: &Session,
        source: Option<IpAddr>,
        username: &str,
        password: &str,
    ) -> Result<i64, AppErr> {
        if self.reference_service().is_none() {
            return Err(AppErr::wiring(
                "FlyAccounts::register needs SeaOrmAccountService; the AccountService in use keeps its accounts elsewhere",
            )
            .with_code(SERVICE_MISMATCH_CODE));
        }
        let registered = self
            .sign_up(session, source, None, username, password)
            .await;
        registered.map_err(|error| match error {
            AccountError::PasswordRejected => AppErr::unprocessable(format!(
                "the password must have at least {MIN_PASSWORD_CHARS} characters"
            ))
            .with_code(PASSWORD_TOO_SHORT_CODE),
            other => account_error_of(other),
        })
    }

    pub(in crate::fly) async fn sign_up(
        &self,
        session: &Session,
        source: Option<IpAddr>,
        user_agent: Option<String>,
        username: &str,
        password: &str,
    ) -> Result<i64, AccountError> {
        let service = self.reference_service().ok_or(AccountError::Unavailable)?;
        let account = NewAccount {
            username,
            display_name: username,
            password,
        };
        let principal = service.register(account, source).await?;
        let id = principal
            .subject
            .parse()
            .map_err(|_| AccountError::Unavailable)?;
        self.establish(session, principal, false, source, user_agent)
            .await?;
        Ok(id)
    }

    fn reference_service(&self) -> Option<&SeaOrmAccountService> {
        let admin = self.service().ok()?.admin_ref()?;
        admin.downcast_ref::<SeaOrmAccountService>()
    }

    /// 注册页只开户在 `SeaOrmAccountService` 上；service 到 start 才建出时（`FlyAccountPlugin::seaorm`）它必然是，这里放行。
    pub(in crate::fly) fn check_signup(&self) -> Result<(), String> {
        if !self.self_signup || self.service().is_err() || self.reference_service().is_some() {
            return Ok(());
        }
        Err("FlyAccountPlugin::with_registration needs SeaOrmAccountService: the registration page creates accounts in the Fly account tables; use FlyAccountPlugin::seaorm, or write your own sign-up handler for another AccountService".to_owned())
    }
}
