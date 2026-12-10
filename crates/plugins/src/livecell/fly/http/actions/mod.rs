use super::source::LoginSource;
use super::words::Words;
use super::{forms, pages, protected, session, Failure};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::{
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
};
use forms::PostedForm;
use kxed_core::AppErr;
use kxed_livecell::fly::account::{AccountError, AccountLogin};
use session::PendingChallenge as Pending;
use std::sync::Arc;

pub(in crate::livecell::fly::http) mod landing;
mod mutations;
mod qr;
pub(super) mod register;
mod totp;

pub(super) use landing::{ensure_session_tenant, url_path};
pub(super) use mutations::account_action;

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
            .await
        }
    };
    match login {
        AccountLogin::Authenticated(principal) => {
            let sso_next = session.get::<String>(session::SSO_NEXT_KEY).await?;
            match accounts
                .establish(&session, principal, remember, source.ip, source.user_agent)
                .await
            {
                Ok(()) => {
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
                .await
            }
        }
    };
    let established = accounts
        .establish(
            &session,
            principal.clone(),
            pending.remember,
            source.ip,
            source.user_agent,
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

fn redirect(path: &str) -> Response {
    protected(Redirect::to(path).into_response())
}

/// 表单 POST 登录/2FA 挑战成功后的跳转：
/// - 同源相对路径或同源绝对地址继续返回 303；
/// - 跨端口/跨子域的绝对地址返回 200 同源跳转页（`<meta http-equiv="refresh">` + 兜底链接），
///   避免被浏览器按严格 CSP `form-action 'self'` 拦截。
fn post_login_redirect(
    target: &str,
    headers: &HeaderMap,
    request_scheme: Option<kxed_core::RequestScheme>,
    words: &Words,
) -> Response {
    if !is_cross_origin(target, headers, request_scheme) {
        return redirect(target);
    }
    cross_origin_refresh_page(target, words)
}

fn is_cross_origin(
    target: &str,
    headers: &HeaderMap,
    request_scheme: Option<kxed_core::RequestScheme>,
) -> bool {
    let trimmed = target.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return false;
    }
    let Ok(uri) = axum::http::Uri::try_from(trimmed) else {
        return true;
    };
    let Some(target_scheme) = uri.scheme_str().map(str::to_ascii_lowercase) else {
        return true;
    };
    let Some(authority) = uri.authority() else {
        return true;
    };
    let target_host = authority.host().to_ascii_lowercase();
    let target_port = authority
        .port_u16()
        .unwrap_or(if target_scheme == "https" { 443 } else { 80 });

    let Some(raw_host) = headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|host| !host.is_empty())
    else {
        return true;
    };
    let Ok(req_authority) = raw_host.parse::<axum::http::uri::Authority>() else {
        return true;
    };
    let req_scheme = request_scheme
        .map(|s| match s {
            kxed_core::RequestScheme::Https => "https".to_owned(),
            kxed_core::RequestScheme::Http => "http".to_owned(),
        })
        .or_else(|| {
            headers
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .and_then(|raw| raw.split(',').next())
                .map(|proto| proto.trim().to_ascii_lowercase())
                .filter(|proto| proto == "http" || proto == "https")
        })
        .unwrap_or_else(|| target_scheme.clone());
    let req_host = req_authority.host().to_ascii_lowercase();
    let req_port = req_authority
        .port_u16()
        .unwrap_or(if req_scheme == "https" { 443 } else { 80 });

    target_scheme != req_scheme || target_host != req_host || target_port != req_port
}

fn cross_origin_refresh_page(target: &str, words: &Words) -> Response {
    let lang = escape_html_attr(words.locale().as_str());
    let dir = escape_html_attr(words.locale().direction().as_str());
    let href = escape_html_attr(target);
    let (title, hint, action) = if words.locale().as_str().starts_with("zh") {
        ("正在跳转…", "登录成功，正在跳转到目标页面。", "立即跳转")
    } else {
        (
            "Redirecting…",
            "Signed in. Redirecting to the destination.",
            "Continue",
        )
    };
    let html = format!(
        "<!DOCTYPE html><html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta http-equiv=\"refresh\" content=\"0;url={href}\"><title>{title}</title></head><body><p>{hint} <a href=\"{href}\">{action}</a></p></body></html>"
    );
    protected(axum::response::Html(html).into_response())
}

fn escape_html_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(in crate::livecell::fly::http) fn attach_cookie(
    mut response: Response,
    cookie: Option<axum::http::HeaderValue>,
) -> Response {
    if let Some(value) = cookie {
        response
            .headers_mut()
            .append(axum::http::header::SET_COOKIE, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::{is_cross_origin, post_login_redirect};
    use crate::livecell::fly::http::words::Words;
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use http_body_util::BodyExt;

    #[test]
    fn cross_origin_detection_handles_relative_same_origin_and_cross_port() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18000"));

        assert!(!is_cross_origin("/admin", &headers, None));
        assert!(!is_cross_origin(
            "http://127.0.0.1:18000/admin",
            &headers,
            Some(kxed_core::RequestScheme::Http)
        ));
        assert!(is_cross_origin(
            "http://127.0.0.1:18040/admin",
            &headers,
            Some(kxed_core::RequestScheme::Http)
        ));
        assert!(is_cross_origin(
            "https://spoke.example.com/admin",
            &headers,
            Some(kxed_core::RequestScheme::Https)
        ));
    }

    #[tokio::test]
    async fn post_login_redirect_uses_200_meta_refresh_for_cross_origin_and_303_for_same_origin() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:18000"));
        let words = Words::english();

        let same = post_login_redirect("/admin", &headers, None, &words);
        assert_eq!(same.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            same.headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("/admin")
        );

        let cross = post_login_redirect(
            "http://127.0.0.1:18040/admin?tab=1&next=2",
            &headers,
            Some(kxed_core::RequestScheme::Http),
            &words,
        );
        assert_eq!(cross.status(), StatusCode::OK);
        assert!(cross.headers().get(header::LOCATION).is_none());
        let body = cross.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            html.contains(
                r#"<meta http-equiv="refresh" content="0;url=http://127.0.0.1:18040/admin?tab=1&amp;next=2">"#
            ),
            "{html}"
        );
        assert!(
            html.contains(r#"<a href="http://127.0.0.1:18040/admin?tab=1&amp;next=2">"#),
            "{html}"
        );
        assert!(!html.contains("<script"), "{html}");
    }
}
