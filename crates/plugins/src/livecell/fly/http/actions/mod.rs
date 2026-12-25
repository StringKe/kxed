use super::source::LoginSource;
use super::words::Words;
use super::{Failure, forms, pages, session};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::{extract::State, http::HeaderMap, response::Response};
use forms::PostedForm;
use kxed_core::AppErr;
use kxed_livecell::fly::account::{AccountError, AccountLogin};
use session::PendingChallenge as Pending;
use std::sync::Arc;

pub(in crate::livecell::fly::http) mod landing;
mod mutations;
mod qr;
mod redirect;
pub(super) mod register;
mod totp;

pub(super) use landing::{ensure_session_tenant, url_path};
pub(super) use mutations::account_action;
use redirect::redirect;
pub(in crate::livecell::fly::http) use redirect::{
    attach_cookie, post_login_redirect, redirect as redirect_to,
};
pub(in crate::livecell::fly::http) use totp::render::{
    append_enrollment_material, confirmation_form,
};
pub(in crate::livecell::fly::http) use totp::{
    PENDING_TOTP_DISPLAY_TTL_SECS, PendingTotpDisplay, load_pending_display,
    refresh_current_session, revoke as revoke_with_notice,
};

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
    source: LoginSource,
    words: Words,
    session: Session,
    headers: HeaderMap,
    request_scheme: Option<axum::extract::Extension<kxed_core::RequestScheme>>,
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
        Ok((username, password)) => {
            let login = accounts
                .service()?
                .login(username, password, source.ip)
                .await;
            if let Err(error) = &login {
                record_rejection(&accounts, *error, None);
            }
            login.map_err(Failure)
        }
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
            .await;
        }
    };
    match login {
        AccountLogin::Authenticated(principal) => {
            let sso_next = session.get::<String>(session::SSO_NEXT_KEY).await?;
            match accounts
                .establish_with_context(
                    &session,
                    principal,
                    session::EstablishContext {
                        amr: vec!["pwd".to_owned()],
                        remember,
                        ip: source.ip,
                        user_agent: source.user_agent,
                        reauth_hint: false,
                    },
                )
                .await
            {
                Ok(_) => {
                    let _ = session.remove_value(session::SSO_NEXT_KEY).await;
                    if let Some(target) = sso_next
                        .as_deref()
                        .and_then(|raw| landing::resolve_sso_next(&accounts, raw, &headers))
                    {
                        landing::ensure_session_tenant(
                            &accounts,
                            &session,
                            landing::url_path(&target),
                        )
                        .await?;
                        if let Some(viewer) = accounts.current(&session).await? {
                            if let Some(required) =
                                accounts.pending_compliance_redirect(&viewer).await?
                            {
                                let _ = super::setup::store_compliance_next(
                                    &accounts,
                                    &session,
                                    &headers,
                                    Some(&target),
                                )
                                .await?;
                                let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                                return Ok(attach_cookie(redirect(&required), sso_cookie));
                            }
                        }
                        let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                        let scheme = request_scheme.map(|ext| ext.0);
                        return Ok(attach_cookie(
                            post_login_redirect(&target, &headers, scheme, &words),
                            sso_cookie,
                        ));
                    }
                    let intended = landing::take_intended(&accounts, &session).await?;
                    let target = landing::landing(&accounts, &session, intended).await?;
                    let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                    Ok(attach_cookie(redirect(&target), sso_cookie))
                }
                Err(AccountError::InvalidCredentials) => {
                    let username = fields.username.as_deref().unwrap_or("");
                    let error = Some(AccountError::InvalidCredentials);
                    pages::login_response(&accounts, &words, &session, username, remember, error)
                        .await
                }
                Err(error) => Err(Failure(error)),
            }
        }
        AccountLogin::Challenge(principal) => {
            accounts
                .start_challenge(&session, principal, remember)
                .await?;
            Ok(redirect(&accounts.path("challenge")))
        }
    }
}

pub(super) async fn challenge(
    State(accounts): State<Arc<FlyAccounts>>,
    source: LoginSource,
    words: Words,
    session: Session,
    headers: HeaderMap,
    request_scheme: Option<axum::extract::Extension<kxed_core::RequestScheme>>,
    PostedForm(fields): PostedForm,
) -> Result<Response, Failure> {
    forms::verify(&session, &fields).await?;
    let pending = load_pending(&accounts, &session).await?;
    let return_to = pending.return_to.clone();
    let sso_next = pending.sso_next.clone();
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
        if let Err(pages::Feedback::Account(error)) = &result {
            record_rejection(&accounts, *error, Some(&challenge.subject));
        }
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
                .await;
            }
        }
    };
    let established = accounts
        .establish_with_context(
            &session,
            principal.clone(),
            session::EstablishContext {
                amr: vec!["pwd".to_owned(), "otp".to_owned()],
                remember: pending.remember,
                ip: source.ip,
                user_agent: source.user_agent,
                reauth_hint: pending.reauth,
            },
        )
        .await;
    if let Err(AccountError::InvalidCredentials) = established {
        return Err(discard_pending(&session).await);
    }
    if let Err(error) = established {
        let failure = Failure(error);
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
    let _ = session.remove_value(session::SSO_NEXT_KEY).await;
    if let Some(target) = sso_next
        .as_deref()
        .and_then(|raw| landing::resolve_sso_next(&accounts, raw, &headers))
    {
        landing::ensure_session_tenant(&accounts, &session, landing::url_path(&target)).await?;
        if let Some(viewer) = accounts.current(&session).await? {
            if let Some(required) = accounts.pending_compliance_redirect(&viewer).await? {
                let _ = super::setup::store_compliance_next(
                    &accounts,
                    &session,
                    &headers,
                    Some(&target),
                )
                .await?;
                let sso_cookie = accounts.issue_stateless_cookie(&session).await;
                return Ok(attach_cookie(redirect(&required), sso_cookie));
            }
        }
        let sso_cookie = accounts.issue_stateless_cookie(&session).await;
        let scheme = request_scheme.map(|ext| ext.0);
        return Ok(attach_cookie(
            post_login_redirect(&target, &headers, scheme, &words),
            sso_cookie,
        ));
    }
    let target = landing::landing(&accounts, &session, return_to).await?;
    let sso_cookie = accounts.issue_stateless_cookie(&session).await;
    Ok(attach_cookie(redirect(&target), sso_cookie))
}

/// 凭据或验证码不符发 `LoginFailed`、限流发 `LoginRateLimited`，与 auth 账户表同一口径；签发时被 validator 拒绝由 auth 自己发，这里不重复。
fn record_rejection(accounts: &FlyAccounts, error: AccountError, subject: Option<&str>) {
    let rejection = match error {
        AccountError::InvalidCredentials => AppErr::unauthorized(),
        AccountError::RateLimited => crate::livecell::fly::account_error_of(error),
        _ => return,
    };
    if let Ok(installed) = accounts.installed() {
        installed.auth.record_login_rejection(&rejection, subject);
    }
}
