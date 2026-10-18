use super::source::LoginSource;
use super::words::Words;
use super::{forms, pages, protected, session, Failure};
use crate::fly::FlyAccounts;
use axum::{
    extract::State,
    response::{IntoResponse, Redirect, Response},
};
use forms::PostedForm;
use kxed_livecell_fly::account::{AccountError, AccountLogin, AccountPrincipal};
use kxed_plugin_auth::{AuthError, AuthPrincipal, LoginOptions};
use kxed_plugin_session::Session;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod landing;
mod mutations;
mod totp;

pub(super) use mutations::account_action;

#[derive(Deserialize, Serialize)]
struct Pending {
    subject: String,
    security_stamp: String,
    expires_at: i64,
    #[serde(default)]
    verified: bool,
    /// 登录页勾选的「记住我」，挑战通过后建立登录时沿用。
    #[serde(default)]
    remember: bool,
    /// 登录前要打开的站内地址；挑战前的退出会清空 session，所以随挑战保存。
    #[serde(default)]
    return_to: Option<String>,
}

impl Pending {
    fn principal(&self) -> AccountPrincipal {
        AccountPrincipal {
            subject: self.subject.clone(),
            security_stamp: self.security_stamp.clone(),
        }
    }
}

/// 校验待完成挑战仍然有效，并返回代码是否已通过。
pub(super) async fn pending_verified(
    accounts: &FlyAccounts,
    session: &Session,
) -> Result<bool, Failure> {
    load_pending(accounts, session)
        .await
        .map(|pending| pending.verified)
}

/// 没有、过期或账户状态已变的挑战都是 `ChallengeInvalid`：用户这次没有输错凭据，只能回登录页重新输入密码。
async fn load_pending(accounts: &FlyAccounts, session: &Session) -> Result<Pending, Failure> {
    let pending = session
        .get::<Pending>(session::PENDING_KEY)
        .await?
        .ok_or(Failure(AccountError::ChallengeInvalid))?;
    if pending.expires_at <= time::OffsetDateTime::now_utc().unix_timestamp() {
        return Err(discard_pending(session).await);
    }
    let guard = accounts.installed()?.auth.guard().clone();
    let viewer =
        kxed_livecell::Viewer::authenticated(pending.subject.clone()).with_guard(guard.as_str());
    if !accounts
        .service()?
        .is_session_valid(&viewer, &pending.security_stamp)
        .await?
    {
        return Err(discard_pending(session).await);
    }
    Ok(pending)
}

/// cookie session 可能同时承载其他 guard 的登录，失效挑战只删自己的键，不 flush；删不掉时报存储故障。
async fn discard_pending(session: &Session) -> Failure {
    let removed = async {
        session.remove_value(session::PENDING_KEY).await?;
        session.save().await?;
        Ok::<(), Failure>(())
    };
    match removed.await {
        Ok(()) => Failure(AccountError::ChallengeInvalid),
        Err(failure) => failure,
    }
}

pub(super) async fn login(
    State(accounts): State<Arc<FlyAccounts>>,
    LoginSource(source): LoginSource,
    words: Words,
    session: Session,
    PostedForm(fields): PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    let remember = fields.remember.is_some();
    let limit = accounts.installed()?.config.max_credential_bytes;
    let credentials = (|| {
        Ok::<_, Failure>((
            fields.required(&fields.username, limit)?,
            fields.required(&fields.password, limit)?,
        ))
    })();
    let result = match credentials {
        Ok((username, password)) => accounts
            .service()?
            .login(username, password, source)
            .await
            .map_err(Failure),
        Err(error) => Err(error),
    };
    let login = match result {
        Ok(login) => login,
        Err(Failure(error)) => {
            return pages::login_response(
                &accounts,
                &words,
                &session,
                fields.username.as_deref().unwrap_or(""),
                remember,
                Some(error),
            )
            .await
        }
    };
    match login {
        AccountLogin::Authenticated(principal) => {
            match establish(&accounts, &session, principal, remember).await {
                Ok(()) => {
                    let intended = landing::take_intended(&accounts, &session).await?;
                    Ok(redirect(
                        &landing::landing(&accounts, &session, intended).await?,
                    ))
                }
                Err(Failure(AccountError::InvalidCredentials)) => {
                    let username = fields.username.as_deref().unwrap_or("");
                    let error = Some(AccountError::InvalidCredentials);
                    pages::login_response(&accounts, &words, &session, username, remember, error)
                        .await
                }
                Err(failure) => Err(failure),
            }
        }
        AccountLogin::Challenge(principal) => {
            let auth = &accounts.installed()?.auth;
            validate_principal(&principal, auth.guard())?;
            // 挑战前的退出会清空 session，原地址改随挑战保存。
            let return_to = landing::take_intended(&accounts, &session).await?;
            auth.logout(&session).await?;
            auth.cycle_session(&session).await?;
            session
                .insert(
                    session::PENDING_KEY,
                    Pending {
                        subject: principal.subject,
                        security_stamp: principal.security_stamp,
                        expires_at: time::OffsetDateTime::now_utc().unix_timestamp()
                            + accounts.installed()?.config.challenge_lifetime.as_secs() as i64,
                        verified: false,
                        remember,
                        return_to,
                    },
                )
                .await?;
            session.save().await?;
            Ok(redirect(&accounts.path("challenge")))
        }
    }
}

pub(super) async fn challenge(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    PostedForm(fields): PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    let pending = load_pending(&accounts, &session).await?;
    let return_to = pending.return_to.clone();
    let challenge = pending.principal();
    let principal = if pending.verified {
        challenge
    } else {
        let limit = accounts.installed()?.config.max_credential_bytes;
        let result = match fields.field(&fields.code, "challenge", "code", limit) {
            Ok(code) => accounts
                .service()?
                .challenge(&challenge, code)
                .await
                .map_err(pages::Feedback::Account),
            Err(issue) => Err(pages::Feedback::Field(issue)),
        };
        match result {
            Ok(principal) if principal.subject == challenge.subject => principal,
            Ok(_) => return Err(Failure(AccountError::Denied)),
            // service 在校验之后发现安全戳已更换：挑战随之作废，不是验证码错误。
            Err(pages::Feedback::Account(AccountError::Denied)) => {
                return Err(discard_pending(&session).await);
            }
            Err(feedback) => {
                return pages::challenge_response(
                    &accounts,
                    &words,
                    &session,
                    false,
                    Some(feedback),
                )
                .await
            }
        }
    };
    let established = establish(&accounts, &session, principal.clone(), pending.remember).await;
    if let Err(Failure(AccountError::InvalidCredentials)) = established {
        return Err(discard_pending(&session).await);
    }
    if let Err(failure) = established {
        // 代码已被 service 消费；认证记录没写成时保留已通过的挑战，重试不再消耗新的代码。
        let verified = Pending {
            subject: principal.subject,
            security_stamp: principal.security_stamp,
            verified: true,
            ..pending
        };
        let kept = match session.insert(session::PENDING_KEY, verified).await {
            Ok(_) => session.save().await.map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = kept {
            tracing::warn!(target: "kxed::livecell", %error, "verified Fly challenge could not be kept after a failed login");
            return Err(failure);
        }
        // 通用恢复入口会经账户页绕回登录并新建挑战，已保留的通过结果就用不上了。
        let recovery = (
            accounts.path("challenge"),
            "fly-account-continue-signing-in",
        );
        return Ok(failure.page(&words, Some(recovery)));
    }
    Ok(redirect(
        &landing::landing(&accounts, &session, return_to).await?,
    ))
}

/// 签发前 auth 经账户 validator 再核对一次 principal。service 接受凭据之后账户才被停用、删除或换了安全戳时是 `Unauthorized`：
/// 这次输入的凭据已不再成立，与停用账户登录同为 `InvalidCredentials`，不是「登录已结束」；挑战页据此作废挑战。
async fn establish(
    accounts: &FlyAccounts,
    session: &Session,
    principal: AccountPrincipal,
    remember: bool,
) -> Result<(), Failure> {
    let auth = &accounts.installed()?.auth;
    validate_principal(&principal, auth.guard())?;
    auth.login(
        session,
        AuthPrincipal::new(principal.subject).with_security_stamp(principal.security_stamp),
        LoginOptions {
            device: "browser".to_owned(),
            remember,
            ..LoginOptions::default()
        },
    )
    .await
    .map_err(|error| match error {
        AuthError::Unauthorized => Failure(AccountError::InvalidCredentials),
        error => Failure::from(error),
    })?;
    Ok(())
}

fn validate_principal(
    principal: &AccountPrincipal,
    guard: &kxed_core::GuardName,
) -> Result<(), Failure> {
    if kxed_core::Identity::new(guard.clone(), principal.subject.as_str(), "session").is_err()
        || principal.security_stamp.is_empty()
        || principal.security_stamp.len() > 256
    {
        return Err(Failure(AccountError::Unavailable));
    }
    Ok(())
}

fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}
