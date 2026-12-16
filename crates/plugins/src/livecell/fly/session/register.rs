//! 自助注册：经 `AccountService::register` 占来源额度并开户，再在同一处签发 cookie 登录，新账户不加入任何租户。
//! 匿名访客加进已有租户等于公开这个租户的数据，成员关系由租户管理员另行授予。

use super::FlyAccounts;
use crate::livecell::fly::account_error::PASSWORD_TOO_SHORT_CODE;
use crate::livecell::fly::account_error_of;
use crate::livecell::fly::http::status::RenderedFragment;
use crate::session::Session;
use kxed_core::AppErr;
use kxed_livecell::fly::account::{AccountError, LoginFieldConfig, NewAccount};
use kxed_livecell::{RenderSsr, Text};
use std::net::IpAddr;
use std::sync::Arc;

impl FlyAccounts {
    pub(in crate::livecell::fly) fn open_registration(mut self) -> Self {
        self.self_signup = true;
        self
    }

    /// 自定义登录页主标识输入框的标签、占位提示、HTML `type` 与 `autocomplete`（如「手机号」「邮箱」「用户名 / 邮箱 / 手机号」「工号」）。
    #[must_use]
    pub fn with_login_field(mut self, config: LoginFieldConfig) -> Self {
        self.login_field = config;
        self
    }

    pub(in crate::livecell::fly) fn login_field(&self) -> &LoginFieldConfig {
        &self.login_field
    }

    pub(in crate::livecell::fly) fn with_login_subheading(mut self, text: Text) -> Self {
        self.login_subheading = Some(text);
        self
    }

    pub(in crate::livecell::fly) fn login_subheading(&self) -> Option<&Text> {
        self.login_subheading.as_ref()
    }

    pub(in crate::livecell::fly) fn with_account_brand(mut self, brand: impl RenderSsr) -> Self {
        self.account_brand = Some(Arc::new(RenderedFragment::render(brand)));
        self
    }

    pub(crate) fn account_brand(&self) -> Option<&str> {
        self.account_brand.as_deref().map(|b| b.html.as_str())
    }

    /// 自助注册：经 `AccountService::register` 按 `source`（handler 的 `ClientIp`）占来源额度并开户（显示名取用户名，不加入任何租户），再在 `session` 上建立 cookie 登录并轮换 session id，返回新账户 id。
    /// 用户名被占用 409 `username_taken`，密码太短 422 `password_too_short`，名字不合规 422 `fly_invalid_name`，限流 429 `rate_limited`；service 没有覆写 `register` 时是它的缺省 `Denied`，403 `fly_account_denied`。
    pub async fn register(
        &self,
        session: &Session,
        source: Option<IpAddr>,
        username: &str,
        password: &str,
    ) -> Result<i64, AppErr> {
        let registered = self
            .sign_up(session, source, None, username, password)
            .await;
        registered.map_err(|error| match error {
            AccountError::PasswordRejected => {
                AppErr::unprocessable(self.short_password()).with_code(PASSWORD_TOO_SHORT_CODE)
            }
            other => account_error_of(other),
        })
    }

    pub(in crate::livecell::fly) async fn sign_up(
        &self,
        session: &Session,
        source: Option<IpAddr>,
        user_agent: Option<String>,
        username: &str,
        password: &str,
    ) -> Result<i64, AccountError> {
        let account = NewAccount {
            username,
            display_name: username,
            password,
        };
        let principal = self.service()?.register(account, source).await?;
        let id = principal
            .subject
            .parse()
            .map_err(|_| AccountError::Unavailable)?;
        self.establish(session, principal, false, source, user_agent)
            .await?;
        Ok(id)
    }

    /// 最短长度只有管理面知道；没有管理面的 service 不写具体字符数。
    fn short_password(&self) -> String {
        let admin = self.service().ok().and_then(|service| service.admin_ref());
        match admin.map(|admin| admin.min_password_chars()) {
            Some(minimum) => format!("the password must have at least {minimum} characters"),
            None => "the password is too short".to_owned(),
        }
    }
}
