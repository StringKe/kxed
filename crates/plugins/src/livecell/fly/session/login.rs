//! 登录页、两步验证页、自助注册与外部身份回调共用的 cookie 登录签发。

use super::{
    auth_error, FlyAccounts, PENDING_KEY, REAUTH_COMPLETED_KEY, REAUTH_PENDING_KEY, SSO_NEXT_KEY,
};
use crate::auth::{AuthError, AuthPrincipal, AuthSessionInfo, LoginOptions};
use crate::livecell::fly::account_error::{account_error_of, DENIED_CODE, UNAVAILABLE_CODE};
use crate::session::Session;
use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::{AccountError, AccountLogin, AccountPrincipal};
use kxed_livecell::Viewer;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

const REAUTH_PENDING_TTL_SECS: i64 = 600;
const REAUTH_COMPLETED_TTL_SECS: i64 = 120;

pub(in crate::livecell::fly) struct EstablishContext {
    pub amr: Vec<String>,
    pub remember: bool,
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
    pub reauth_hint: bool,
}

#[derive(Deserialize, Serialize)]
pub(in crate::livecell::fly) struct PendingReauth {
    pub expires_at: i64,
}

#[derive(Deserialize, Serialize)]
pub(in crate::livecell::fly) struct CompletedReauth {
    pub sid: String,
    pub expires_at: i64,
}

#[derive(Deserialize, Serialize)]
pub(in crate::livecell::fly) struct PendingChallenge {
    pub subject: String,
    pub security_stamp: String,
    pub expires_at: i64,
    #[serde(default)]
    pub verified: bool,
    /// 登录页勾选的「记住我」，挑战通过后建立登录时沿用。
    #[serde(default)]
    pub remember: bool,
    /// 登录前要打开的站内地址；挑战前的退出会清空 session，所以随挑战保存。
    #[serde(default)]
    pub return_to: Option<String>,
    /// 跨站 SSO 登录回调地址；挑战前的退出会清空 session，随挑战一并保留。
    #[serde(default)]
    pub sso_next: Option<String>,
    /// 本次登录是否源于 `prompt=login` 强制重新认证，挑战通过后写入一次性完成标记。
    #[serde(default)]
    pub reauth: bool,
}

impl PendingChallenge {
    pub fn principal(&self) -> AccountPrincipal {
        AccountPrincipal {
            subject: self.subject.clone(),
            security_stamp: self.security_stamp.clone(),
        }
    }
}

impl FlyAccounts {
    /// 仅在合法的 `KXED_ENV=local` + debug 模式下返回预填凭据，其余情况恒为 `None`。
    pub(in crate::livecell::fly) fn dev_login(&self) -> Option<super::super::FlyDevLoginConfig> {
        self.installed()
            .ok()
            .and_then(|state| state.dev_login.clone())
    }

    /// 凭证无关的后台会话签入：应用完成 OTP、邮件链接或 OIDC/SSO 验真后调用，自动完成会话轮换、`remember` 续期、安全戳绑定并清理 `intended` 回跳。
    pub async fn login_principal(
        &self,
        session: &Session,
        principal: AccountPrincipal,
        remember: bool,
    ) -> Result<(), AppErr> {
        self.login_principal_with_amr(session, principal, Vec::new(), remember, None, None)
            .await
            .map(|_| ())
    }

    /// 带真实认证方式（`amr`）与来源上下文的外部登录签入（如 Telegram 一键登录），返回新会话信息并自动闭合 `prompt=login` 重认证标记。
    pub async fn login_principal_with_amr(
        &self,
        session: &Session,
        principal: AccountPrincipal,
        amr: Vec<String>,
        remember: bool,
        ip: Option<IpAddr>,
        user_agent: Option<String>,
    ) -> Result<AuthSessionInfo, AppErr> {
        let info = self
            .establish_with_context(
                session,
                principal,
                EstablishContext {
                    amr,
                    remember,
                    ip,
                    user_agent,
                    reauth_hint: false,
                },
            )
            .await
            .map_err(login_error)?;
        let installed = self.installed().map_err(login_error)?;
        let _ = installed
            .auth
            .take_intended(session)
            .await
            .map_err(|_| login_error(AccountError::Unavailable))?;
        Ok(info)
    }

    /// 标记当前浏览器会话进入 `prompt=login` 强制重新认证流程。
    pub(in crate::livecell::fly) async fn mark_reauth_pending(
        &self,
        session: &Session,
    ) -> Result<(), AccountError> {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        session
            .insert(
                REAUTH_PENDING_KEY,
                PendingReauth {
                    expires_at: now.saturating_add(REAUTH_PENDING_TTL_SECS),
                },
            )
            .await
            .map_err(|_| AccountError::Unavailable)?;
        session
            .save()
            .await
            .map_err(|_| AccountError::Unavailable)?;
        Ok(())
    }

    /// 原子消费一次性重新认证完成标记；仅当标记未过期且绑定到当前会话 `sid` 时返回匹配会话 ID。
    pub async fn take_reauth_completed(&self, session: &Session, sid: &str) -> Option<String> {
        let Ok(Some(completed)) = session
            .remove::<CompletedReauth>(REAUTH_COMPLETED_KEY)
            .await
        else {
            return None;
        };
        let _ = session.save().await;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        (completed.sid == sid && completed.expires_at >= now).then_some(completed.sid)
    }

    /// 凭证无关的后台登录入口，可选衔接 Fly 内置 TOTP 二步挑战：直接登录完成签入并返回 `Ok(true)`，需两步验证则写入挑战并返回 `Ok(false)`。
    pub async fn begin_principal_login(
        &self,
        session: &Session,
        outcome: AccountLogin,
        remember: bool,
    ) -> Result<bool, AppErr> {
        match outcome {
            AccountLogin::Authenticated(principal) => {
                self.login_principal(session, principal, remember).await?;
                Ok(true)
            }
            AccountLogin::Challenge(principal) => {
                self.start_challenge(session, principal, remember)
                    .await
                    .map_err(login_error)?;
                Ok(false)
            }
        }
    }

    /// 后台敏感操作的二次确认，委托给账户服务的 [`AccountService::confirm_reauth`](kxed_livecell::fly::account::AccountService::confirm_reauth)。
    pub async fn confirm_reauth(
        &self,
        viewer: &Viewer,
        factor: &str,
        proof: &str,
    ) -> Result<(), AppErr> {
        self.service()
            .map_err(account_error_of)?
            .confirm_reauth(viewer, factor, proof)
            .await
            .map_err(login_error)
    }

    /// 写入待完成的 TOTP 挑战；挑战前先退出已有会话并轮换 session，同时保留 `intended` 回跳地址。
    pub(in crate::livecell::fly) async fn start_challenge(
        &self,
        session: &Session,
        principal: AccountPrincipal,
        remember: bool,
    ) -> Result<(), AccountError> {
        self.check_principal(&principal)?;
        let installed = self.installed()?;
        let auth = &installed.auth;
        let return_to = auth
            .take_intended(session)
            .await
            .map_err(|_| AccountError::Unavailable)?;
        let sso_next = session
            .get::<String>(SSO_NEXT_KEY)
            .await
            .map_err(|_| AccountError::Unavailable)?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let reauth = session
            .get::<PendingReauth>(REAUTH_PENDING_KEY)
            .await
            .map_err(|_| AccountError::Unavailable)?
            .is_some_and(|pending| pending.expires_at >= now);
        auth.logout(session).await.map_err(auth_error)?;
        auth.cycle_session(session).await.map_err(auth_error)?;
        session
            .insert(
                PENDING_KEY,
                PendingChallenge {
                    subject: principal.subject,
                    security_stamp: principal.security_stamp,
                    expires_at: now + installed.config.challenge_lifetime.as_secs() as i64,
                    verified: false,
                    remember,
                    return_to,
                    sso_next,
                    reauth,
                },
            )
            .await
            .map_err(|_| AccountError::Unavailable)?;
        session
            .save()
            .await
            .map_err(|_| AccountError::Unavailable)?;
        Ok(())
    }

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
        self.establish_with_context(
            session,
            principal,
            EstablishContext {
                amr: vec!["pwd".to_owned()],
                remember,
                ip,
                user_agent,
                reauth_hint: false,
            },
        )
        .await
        .map(|_| ())
    }

    pub(in crate::livecell::fly) async fn establish_with_context(
        &self,
        session: &Session,
        principal: AccountPrincipal,
        ctx: EstablishContext,
    ) -> Result<AuthSessionInfo, AccountError> {
        self.check_principal(&principal)?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let pending_reauth = ctx.reauth_hint
            || session
                .get::<PendingReauth>(REAUTH_PENDING_KEY)
                .await
                .map_err(|_| AccountError::Unavailable)?
                .is_some_and(|pending| pending.expires_at >= now);
        let principal =
            AuthPrincipal::new(principal.subject).with_security_stamp(principal.security_stamp);
        let options = LoginOptions {
            device: "browser".to_owned(),
            remember: ctx.remember,
            ip: ctx.ip,
            user_agent: ctx.user_agent,
            amr: ctx.amr,
            ..LoginOptions::default()
        };
        let auth = &self.installed()?.auth;
        let info = match auth.login(session, principal, options).await {
            Ok(info) => info,
            Err(AuthError::Unauthorized) => return Err(AccountError::InvalidCredentials),
            Err(error) => return Err(auth_error(error)),
        };
        if pending_reauth {
            let _ = session
                .insert(
                    REAUTH_COMPLETED_KEY,
                    CompletedReauth {
                        sid: info.id.clone(),
                        expires_at: now.saturating_add(REAUTH_COMPLETED_TTL_SECS),
                    },
                )
                .await;
            let _ = session.save().await;
        }
        Ok(info)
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

fn login_error(error: AccountError) -> AppErr {
    match error {
        AccountError::InvalidCredentials => {
            AppErr::new(StatusCode::UNAUTHORIZED, error.to_string())
                .with_code("invalid_credentials")
        }
        AccountError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
                .with_code(UNAVAILABLE_CODE)
        }
        AccountError::Denied => {
            AppErr::new(StatusCode::FORBIDDEN, error.to_string()).with_code(DENIED_CODE)
        }
        other => account_error_of(other),
    }
}
