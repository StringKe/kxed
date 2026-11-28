//! 登录页、两步验证页与自助注册共用的 cookie 登录签发。

use super::{auth_error, FlyAccounts};
use crate::auth::{AuthError, AuthPrincipal, LoginOptions};
use crate::session::Session;
use kxed_livecell::fly::account::{AccountError, AccountPrincipal};
use std::net::IpAddr;

impl FlyAccounts {
    /// 签发前 auth 经账户 validator 再核对一次 principal，签发时轮换 session id。
    /// service 接受凭据之后账户才被停用、删除或换了安全戳时是 `Unauthorized`：这次输入的凭据已不再成立，与停用账户登录同为 `InvalidCredentials`，不是「登录已结束」；挑战页据此作废挑战。
    pub(in crate::livecell::fly) async fn establish(
        &self,
        session: &Session,
        principal: AccountPrincipal,
        remember: bool,
        ip: Option<IpAddr>,
        user_agent: Option<String>,
    ) -> Result<(), AccountError> {
        self.check_principal(&principal)?;
        let principal =
            AuthPrincipal::new(principal.subject).with_security_stamp(principal.security_stamp);
        let options = LoginOptions {
            device: "browser".to_owned(),
            remember,
            ip,
            user_agent,
            ..LoginOptions::default()
        };
        let auth = &self.installed()?.auth;
        match auth.login(session, principal, options).await {
            Ok(_) => Ok(()),
            Err(AuthError::Unauthorized) => Err(AccountError::InvalidCredentials),
            Err(error) => Err(auth_error(error)),
        }
    }

    /// service 给出的 subject 要能作账户 guard 的身份，安全戳非空且不超过认证记录的上限，否则按 service 故障处理。
    pub(in crate::livecell::fly) fn check_principal(
        &self,
        principal: &AccountPrincipal,
    ) -> Result<(), AccountError> {
        let guard = self.installed()?.auth.guard().clone();
        if kxed_core::Identity::new(guard, principal.subject.as_str(), "session").is_err()
            || principal.security_stamp.is_empty()
            || principal.security_stamp.len() > 256
        {
            return Err(AccountError::Unavailable);
        }
        Ok(())
    }
}
