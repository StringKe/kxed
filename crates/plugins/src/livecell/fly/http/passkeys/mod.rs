//! Passkey（WebAuthn / FIDO2）账户中心管理页与注册、删除、登录 HTTP 端点。
//! 端点覆盖 `{base}/passkeys*` 与 `{base}/login/passkey/*`，严格校验 CSRF 与登录态。

mod delete;
mod login_finish;
mod login_start;
mod register_finish;
mod register_start;
pub(super) mod render;

pub(super) use delete::delete;
pub(super) use login_finish::login_finish;
pub(super) use login_start::login_start;
pub(super) use register_finish::register_finish;
pub(super) use register_start::register_start;

use super::pages::{render_workspace_with_csrf, sign_in_again};
use super::words::Words;
use super::{Failure, authenticated_with_headers, forms, protected, session};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use kxed_core::http::extract::Json;
use kxed_core::http::extract::{Query, State};
use kxed_core::http::response::{IntoResponse, Redirect, Response};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{ACCOUNT_SESSIONS_STYLE, AccountError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, PasskeyAuthentication, PasskeyRegistration,
};

const CSRF_HEADER: &str = "x-csrf-token";
const PASSKEY_CHALLENGE_TTL_SECS: i64 = 300;

#[derive(Default, Deserialize)]
pub(super) struct PasskeysQuery {
    return_to: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PendingPasskeyRegistration {
    subject: String,
    state: PasskeyRegistration,
    expires_at: i64,
}

#[derive(Serialize, Deserialize)]
enum PendingPasskeyAuth {
    Known {
        subject: String,
        state: PasskeyAuthentication,
        expires_at: i64,
    },
    Discoverable {
        state: DiscoverableAuthentication,
        expires_at: i64,
    },
}

impl PendingPasskeyAuth {
    fn expires_at(&self) -> i64 {
        match self {
            Self::Known { expires_at, .. } | Self::Discoverable { expires_at, .. } => *expires_at,
        }
    }
}

#[derive(Serialize)]
struct ErrorPayload {
    error: &'static str,
    message: String,
}

fn json_error(status: StatusCode, code: &'static str, message: impl Into<String>) -> Response {
    protected(
        (
            status,
            Json(ErrorPayload {
                error: code,
                message: message.into(),
            }),
        )
            .into_response(),
    )
}

fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

async fn require_register_viewer(
    accounts: &FlyAccounts,
    session: &Session,
    headers: &HeaderMap,
    words: &Words,
) -> Result<(Viewer, String), Box<Response>> {
    let viewer = match authenticated_with_headers(accounts, session, headers).await {
        Ok(viewer) => viewer,
        Err(_) => {
            return Err(Box::new(json_error(
                StatusCode::UNAUTHORIZED,
                "signed_out",
                words.error(AccountError::SignedOut),
            )));
        }
    };
    if viewer.impersonator().is_some() {
        return Err(Box::new(json_error(
            StatusCode::FORBIDDEN,
            "impersonation_forbidden",
            words.t("fly-passkeys-impersonation-forbidden"),
        )));
    }
    let Some(subject) = viewer.subject().map(str::to_owned) else {
        return Err(Box::new(json_error(
            StatusCode::UNAUTHORIZED,
            "signed_out",
            words.error(AccountError::SignedOut),
        )));
    };
    Ok((viewer, subject))
}

async fn verify_json_csrf(
    session: &Session,
    headers: &HeaderMap,
    body_csrf: Option<&str>,
    words: &Words,
) -> Option<Response> {
    let token = headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| body_csrf.map(str::trim).filter(|value| !value.is_empty()));
    let Some(token) = token else {
        return Some(json_error(
            StatusCode::FORBIDDEN,
            "csrf_rejected",
            words.error(AccountError::CsrfRejected),
        ));
    };
    match crate::session::verify_csrf(session, token).await {
        Ok(()) => None,
        Err(CsrfError::Rejected) => Some(json_error(
            StatusCode::FORBIDDEN,
            "csrf_rejected",
            words.error(AccountError::CsrfRejected),
        )),
        Err(CsrfError::Unavailable) => Some(json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            words.error(AccountError::Unavailable),
        )),
    }
}

/// `GET {base}/passkeys`：账户中心通行密钥管理页。
pub(super) async fn page(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    Query(query): Query<PasskeysQuery>,
) -> Result<Response, Failure> {
    if let Some(target) =
        accounts.hub_account_redirect(&headers, "passkeys", query.return_to.as_deref())
    {
        return Ok(Redirect::to(&target).into_response());
    }
    let Some(runtime) = accounts.passkey_runtime() else {
        return Err(Failure(AccountError::NotFound));
    };
    let viewer = match authenticated_with_headers(&accounts, &session, &headers).await {
        Ok(viewer) => viewer,
        Err(Failure(AccountError::SignedOut)) => {
            return Ok(sign_in_again(
                &accounts,
                query.return_to.as_deref(),
                &headers,
            ));
        }
        Err(error) => return Err(error),
    };
    let subject = viewer.subject().ok_or(Failure(AccountError::SignedOut))?;
    let profile = accounts.resolve_account_profile(&viewer).await?;
    let credentials = runtime
        .store
        .list_by_subject(subject)
        .await
        .map_err(|_| Failure(AccountError::Unavailable))?;
    let notice = session.remove::<String>(session::NOTICE_KEY).await?;
    let csrf = forms::csrf(&session).await?;
    let page = render::build_page(
        &accounts,
        &words,
        &profile,
        &credentials,
        &csrf,
        query.return_to.as_deref(),
        notice.as_deref(),
        viewer.impersonator().is_some(),
    );
    let impersonated = viewer
        .impersonator()
        .is_some()
        .then_some(profile.display_name.as_str());
    Ok(render_workspace_with_csrf(
        &accounts,
        &words,
        &viewer,
        query.return_to.as_deref(),
        &words.t("fly-passkeys-title"),
        super::status::AccountSection::Passkeys,
        page,
        &csrf,
        &[ACCOUNT_SESSIONS_STYLE],
        impersonated,
    )
    .await)
}
