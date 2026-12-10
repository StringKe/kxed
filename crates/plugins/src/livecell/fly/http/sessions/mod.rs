//! 账户中心登录设备与活跃会话管理路由：`GET {base}/sessions`、`POST {base}/sessions/revoke` 与 `POST {base}/sessions/revoke-others`。
//! 所有写入严格校验 session CSRF 与当前 Cookie 会话；仅允许吊销当前登录用户自己的 `AuthKind::Session` 记录。

mod form;
mod list;
mod render;
mod ua;

use super::pages::{render_workspace_with_csrf, sign_in_again};
use super::words::Words;
use super::{authenticated_with_headers, forms, protected, rejected, session, status, Failure};
use crate::auth::{AuthError, AuthKind, AuthSessionInfo, RevokeScope};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use form::{parse_revoke_form, parse_revoke_others_form};
use kxed_core::audit::{within_actor, Actor};
use kxed_livecell::fly::account::{AccountError, ACCOUNT_SESSIONS_STYLE};
use kxed_livecell::Viewer;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Default, Deserialize)]
pub(super) struct SessionsQuery {
    return_to: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionPageError {
    NotFound,
    CannotRevokeCurrent,
}

impl SessionPageError {
    pub(super) fn message_key(self) -> &'static str {
        match self {
            Self::NotFound => "fly-sessions-not-found",
            Self::CannotRevokeCurrent => "fly-sessions-cannot-revoke-current",
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::CannotRevokeCurrent => StatusCode::UNPROCESSABLE_ENTITY,
        }
    }
}

pub(super) struct PageView<'a> {
    pub current_session_id: &'a str,
    pub return_to: Option<&'a str>,
    pub error: Option<SessionPageError>,
    pub notice: Option<&'a str>,
}

pub(super) async fn page(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: axum::http::HeaderMap,
    Query(query): Query<SessionsQuery>,
) -> Result<Response, Failure> {
    if let Some(target) =
        accounts.hub_account_redirect(&headers, "sessions", query.return_to.as_deref())
    {
        return Ok(Redirect::to(&target).into_response());
    }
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
    let notice = session.remove::<String>(session::NOTICE_KEY).await?;
    let (_, current_id) = require_current_session(&accounts, &viewer)?;
    let view = PageView {
        current_session_id: current_id,
        return_to: query.return_to.as_deref(),
        error: None,
        notice: notice.as_deref(),
    };
    render_sessions_response(&accounts, &words, &session, &viewer, view).await
}

pub(super) async fn revoke(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    let form = match parse_revoke_form(&headers, &body) {
        Ok(form) => form,
        Err(status) => return Ok(rejected(status)),
    };
    verify_csrf(&session, &form.csrf).await?;
    let viewer = authenticated_with_headers(&accounts, &session, &headers).await?;
    let return_to = form.return_to.as_deref();
    let (subject, current_id) = require_current_session(&accounts, &viewer)?;
    if form.session_id.is_empty() {
        return render_error_view(
            &accounts,
            &words,
            &session,
            &viewer,
            return_to,
            SessionPageError::NotFound,
        )
        .await;
    }
    if !current_id.is_empty() && form.session_id == current_id {
        return render_error_view(
            &accounts,
            &words,
            &session,
            &viewer,
            return_to,
            SessionPageError::CannotRevokeCurrent,
        )
        .await;
    }
    let installed = accounts.installed()?;
    let auth = &installed.auth;
    let Some(target) = auth.session(&form.session_id).await.map_err(map_auth_err)? else {
        return render_error_view(
            &accounts,
            &words,
            &session,
            &viewer,
            return_to,
            SessionPageError::NotFound,
        )
        .await;
    };
    if target.guard != *auth.guard()
        || target.subject != subject
        || target.kind != AuthKind::Session
    {
        return render_error_view(
            &accounts,
            &words,
            &session,
            &viewer,
            return_to,
            SessionPageError::NotFound,
        )
        .await;
    }
    let actor =
        Actor::new(auth.guard().as_str(), subject).map_err(|_| Failure(AccountError::Denied))?;
    let revoked = within_actor(actor, async {
        auth.revoke(subject, RevokeScope::Session(form.session_id.clone()))
            .await
    })
    .await
    .map_err(map_auth_err)?;
    if revoked == 0 {
        return render_error_view(
            &accounts,
            &words,
            &session,
            &viewer,
            return_to,
            SessionPageError::NotFound,
        )
        .await;
    }
    tracing::info!(
        target: "kxed::livecell::admin",
        guard = %auth.guard(),
        subject = %subject,
        session_id = %form.session_id,
        operation = "session_revoked",
        "Fly account active session revoked"
    );
    session
        .insert(session::NOTICE_KEY, "fly-sessions-revoked")
        .await?;
    session.save().await?;
    let target = render::sessions_url(&accounts, return_to);
    Ok(protected(Redirect::to(&target).into_response()))
}

pub(super) async fn revoke_others(
    State(accounts): State<Arc<FlyAccounts>>,
    session: Session,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    let form = match parse_revoke_others_form(&headers, &body) {
        Ok(form) => form,
        Err(status) => return Ok(rejected(status)),
    };
    verify_csrf(&session, &form.csrf).await?;
    let viewer = authenticated_with_headers(&accounts, &session, &headers).await?;
    let return_to = form.return_to.as_deref();
    let (subject, current_id) = require_current_session(&accounts, &viewer)?;
    let installed = accounts.installed()?;
    let auth = &installed.auth;
    let active = list_active_sessions(&accounts, &viewer).await?;
    let actor =
        Actor::new(auth.guard().as_str(), subject).map_err(|_| Failure(AccountError::Denied))?;
    let mut revoked_total = 0_u64;
    within_actor(actor, async {
        for info in active {
            if info.id != current_id {
                revoked_total += auth
                    .revoke(subject, RevokeScope::Session(info.id))
                    .await
                    .map_err(map_auth_err)?;
            }
        }
        Ok::<(), Failure>(())
    })
    .await?;
    tracing::info!(
        target: "kxed::livecell::admin",
        guard = %auth.guard(),
        subject = %subject,
        current_session_id = %current_id,
        revoked = revoked_total,
        operation = "sessions_revoked_others",
        "Fly account other active sessions revoked"
    );
    session
        .insert(session::NOTICE_KEY, "fly-sessions-revoked-others")
        .await?;
    session.save().await?;
    let target = render::sessions_url(&accounts, return_to);
    Ok(protected(Redirect::to(&target).into_response()))
}

async fn render_error_view(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    viewer: &Viewer,
    return_to: Option<&str>,
    error: SessionPageError,
) -> Result<Response, Failure> {
    let (_, current_id) = require_current_session(accounts, viewer)?;
    let view = PageView {
        current_session_id: current_id,
        return_to,
        error: Some(error),
        notice: None,
    };
    render_sessions_response(accounts, words, session, viewer, view).await
}

async fn render_sessions_response(
    accounts: &FlyAccounts,
    words: &Words,
    session: &Session,
    viewer: &Viewer,
    view: PageView<'_>,
) -> Result<Response, Failure> {
    let profile = accounts.resolve_account_profile(viewer).await?;
    let sessions = list_active_sessions(accounts, viewer).await?;
    let csrf = forms::csrf(session).await?;
    let page = render::build_page(accounts, words, &profile, &sessions, &csrf, &view);
    let impersonated_user = viewer.impersonator().map(|_| match profile.display_name.trim() {
        "" => profile.identifier(),
        name => name,
    });
    let mut response = render_workspace_with_csrf(
        accounts,
        words,
        viewer,
        view.return_to,
        &words.t("fly-sessions-title"),
        status::AccountSection::Sessions,
        page,
        &csrf,
        &[ACCOUNT_SESSIONS_STYLE],
        impersonated_user,
    )
    .await;
    if let Some(error) = view.error {
        *response.status_mut() = error.status();
    }
    Ok(response)
}

async fn list_active_sessions(
    accounts: &FlyAccounts,
    viewer: &Viewer,
) -> Result<Vec<AuthSessionInfo>, Failure> {
    let (subject, current_id) = require_current_session(accounts, viewer)?;
    let installed = accounts.installed()?;
    let mut sessions: Vec<AuthSessionInfo> = installed
        .auth
        .sessions(subject)
        .await
        .map_err(map_auth_err)?
        .into_iter()
        .filter(|info| info.kind == AuthKind::Session && info.subject == subject)
        .collect();
    // 当前设备排在最前，其余按最近活跃时间倒序。
    sessions.sort_by(|a, b| {
        let a_current = a.id == current_id;
        let b_current = b.id == current_id;
        b_current
            .cmp(&a_current)
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(sessions)
}

fn require_current_session<'a>(
    accounts: &FlyAccounts,
    viewer: &'a Viewer,
) -> Result<(&'a str, &'a str), Failure> {
    let subject = viewer.subject().ok_or(Failure(AccountError::SignedOut))?;
    let installed = accounts.installed()?;
    if let Some(session_id) = viewer.auth_session() {
        if viewer.guard() != Some(installed.auth.guard().as_str()) {
            return Err(Failure(AccountError::Denied));
        }
        return Ok((subject, session_id));
    }
    if let Some(rt) = installed.stateless_sso.as_ref() {
        if viewer.guard() == Some(rt.guard().as_str()) && accounts.stateless_claims(viewer).is_some()
        {
            return Ok((subject, ""));
        }
    }
    Err(Failure(AccountError::Denied))
}

fn map_auth_err(error: AuthError) -> Failure {
    Failure(match error {
        AuthError::Unauthorized => AccountError::SignedOut,
        AuthError::Invalid => AccountError::Denied,
        AuthError::Capacity => AccountError::RateLimited,
        AuthError::Unavailable => AccountError::Unavailable,
    })
}

async fn verify_csrf(session: &Session, csrf: &str) -> Result<(), Failure> {
    crate::session::verify_csrf(session, csrf)
        .await
        .map_err(|error| {
            Failure(match error {
                CsrfError::Rejected => AccountError::CsrfRejected,
                CsrfError::Unavailable => AccountError::Unavailable,
            })
        })
}
