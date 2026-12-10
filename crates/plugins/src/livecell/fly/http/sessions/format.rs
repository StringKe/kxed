use super::super::Failure;
use crate::auth::{AuthError, AuthKind, AuthSessionInfo};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::Viewer;

pub(super) async fn list_active_sessions(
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

pub(super) fn require_current_session<'a>(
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
        if viewer.guard() == Some(rt.guard().as_str())
            && accounts.stateless_claims(viewer).is_some()
        {
            return Ok((subject, ""));
        }
    }
    Err(Failure(AccountError::Denied))
}

pub(super) fn map_auth_err(error: AuthError) -> Failure {
    Failure(match error {
        AuthError::Unauthorized => AccountError::SignedOut,
        AuthError::Invalid => AccountError::Denied,
        AuthError::Capacity => AccountError::RateLimited,
        AuthError::Unavailable => AccountError::Unavailable,
    })
}

pub(super) async fn verify_csrf(session: &Session, csrf: &str) -> Result<(), Failure> {
    crate::session::verify_csrf(session, csrf)
        .await
        .map_err(|error| {
            Failure(match error {
                CsrfError::Rejected => AccountError::CsrfRejected,
                CsrfError::Unavailable => AccountError::Unavailable,
            })
        })
}
