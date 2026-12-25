use super::super::Failure;
use crate::auth::{AuthError, AuthKind, AuthSessionInfo};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::AccountError;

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

#[cfg(test)]
mod tests {
    use kxed_livecell::RenderSsrExt;
    use kxed_livecell::sdui::render_timestamp_in_tz;

    #[test]
    fn formats_timestamps_consistently_in_user_timezone_with_offset_tooltip() {
        // 2026-12-11T20:12:09Z -> Asia/Dubai (UTC+04:00) 为 2026-12-12 00:12:09
        let created = 1_797_019_929_i64;
        // 2026-12-11T20:22:01Z -> Asia/Dubai (UTC+04:00) 为 2026-12-12 00:22:01
        let last_seen = 1_797_020_521_i64;

        let created_node = render_timestamp_in_tz(created, Some("Asia/Dubai"));
        let created_html = created_node.render_to_string();
        let last_seen_node = render_timestamp_in_tz(last_seen, Some("Asia/Dubai"));
        let last_seen_html = last_seen_node.render_to_string();

        assert!(
            created_html.contains(r#"datetime="2026-12-11T20:12:09Z""#),
            "{created_html}"
        );
        assert!(
            created_html.contains(r#"data-livecell-tz="Asia/Dubai""#),
            "{created_html}"
        );
        assert!(
            created_html.contains(r#"title="2026-12-12 00:12:09 UTC+04:00""#),
            "{created_html}"
        );
        assert!(
            created_html.contains("><!--kx:t-->2026-12-12 00:12:09<!--/kx:t--></time>"),
            "{created_html}"
        );
        assert!(
            last_seen_html.contains(r#"title="2026-12-12 00:22:01 UTC+04:00""#),
            "{last_seen_html}"
        );
        assert!(
            last_seen_html.contains("><!--kx:t-->2026-12-12 00:22:01<!--/kx:t--></time>"),
            "{last_seen_html}"
        );
    }

    #[test]
    fn formats_without_configured_timezone_with_utc_offset_tooltip() {
        let node = render_timestamp_in_tz(1_797_019_929, None);
        let html = node.render_to_string();
        assert!(
            html.contains(r#"data-livecell-local-time="datetime""#),
            "{html}"
        );
        assert!(!html.contains("data-livecell-tz="), "{html}");
        assert!(
            html.contains(r#"title="2026-12-11 20:12:09 UTC+00:00""#),
            "{html}"
        );
        assert!(
            html.contains("><!--kx:t-->2026-12-11 20:12:09<!--/kx:t--></time>"),
            "{html}"
        );
    }

    #[test]
    fn session_list_renders_all_three_columns_from_utc_unix_secs_in_dubai_timezone() {
        use super::super::list::session_list;
        use crate::auth::{AuthKind, AuthSessionInfo};
        use crate::livecell::fly::FlyAccounts;
        use crate::livecell::fly::http::words::Words;
        use kxed_livecell::Viewer;
        use kxed_livecell::fly::account::{
            AccountError, AccountProfile, AccountService, AccountTenant,
        };
        use std::sync::Arc;

        struct StubService;
        impl AccountService for StubService {
            async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
                Ok(false)
            }
            async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
                Ok(false)
            }
            async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
                Err(AccountError::SignedOut)
            }
            async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
                Ok(())
            }
            async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
                Ok(Vec::new())
            }
            async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
                Ok(())
            }
        }

        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(StubService)).expect("valid accounts");
        let words = Words::chinese().with_timezone("Asia/Dubai");
        let sessions = vec![AuthSessionInfo {
            id: "current-id".to_owned(),
            guard: kxed_core::GuardName::new("web").expect("valid guard"),
            subject: "u-1".to_owned(),
            tenant: None,
            kind: AuthKind::Session,
            device: "Chrome".to_owned(),
            abilities: Vec::new(),
            // 2026-12-11T20:12:09Z -> Asia/Dubai (UTC+04:00) 为 2026-12-12 00:12:09
            created_at: 1_797_019_929,
            created_at_ms: 0,
            // 2026-12-11T21:24:44Z -> Asia/Dubai (UTC+04:00) 为 2026-12-12 01:24:44
            last_seen_at: 1_797_024_284,
            // 2026-12-12T20:12:09Z -> Asia/Dubai (UTC+04:00) 为 2026-12-13 00:12:09
            expires_at: 1_797_106_329,
            idle_secs: 0,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: Some("Chrome/131".to_owned()),
            amr: Vec::new(),
        }];

        let rendered = session_list(&accounts, &words, &sessions, "current-id", "csrf-tok", None);
        let html = rendered.as_str();

        let expected = [
            (
                "2026-12-11T20:12:09Z",
                "2026-12-12 00:12:09",
                "2026-12-12 00:12:09 UTC+04:00",
            ),
            (
                "2026-12-11T21:24:44Z",
                "2026-12-12 01:24:44",
                "2026-12-12 01:24:44 UTC+04:00",
            ),
            (
                "2026-12-12T20:12:09Z",
                "2026-12-13 00:12:09",
                "2026-12-13 00:12:09 UTC+04:00",
            ),
        ];

        assert_eq!(
            html.matches(r#"data-livecell-tz="Asia/Dubai""#).count(),
            3,
            "{html}"
        );
        assert!(
            !html.contains("16:12:09Z"),
            "must never subtract local offset from UTC datetime: {html}"
        );
        for (iso, wall, title) in expected {
            assert!(
                html.contains(&format!(r#"datetime="{iso}""#)),
                "missing exact UTC datetime {iso}: {html}"
            );
            assert!(
                html.contains(&format!(r#"title="{title}""#)),
                "missing UTC+04:00 title {title}: {html}"
            );
            assert!(
                html.contains(&format!("><!--kx:t-->{wall}<!--/kx:t--></time>")),
                "missing +04:00 wall text {wall}: {html}"
            );
        }
    }
}
