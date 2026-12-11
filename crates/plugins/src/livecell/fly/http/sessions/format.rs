use super::super::Failure;
use crate::auth::{AuthError, AuthKind, AuthSessionInfo};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use kxed_livecell::elements::{HtmlTime, ToHtml};
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::fly::ViewerTimezone;
use kxed_livecell::{Html, Viewer};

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

/// 统一按用户时区格式化登录设备页的时间戳（登录时间、最近活跃、到期时间共用）：
/// 服务端按选定时区渲染墙钟文本并在悬停 `title` 中展示时区偏移（如 `UTC+04:00`），同时保留
/// `datetime` 与 `data-livecell-local-time`/`data-livecell-tz` 供前端 `localTimePlugin` 对齐。
pub(super) fn format_session_timestamp(unix_secs: i64, tz: Option<&str>) -> Html {
    let utc = ViewerTimezone::utc();
    let iso = utc
        .format_strftime(unix_secs, "%Y-%m-%dT%H:%M:%SZ")
        .unwrap_or_else(|_| unix_secs.to_string());
    let viewer_tz = tz
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| ViewerTimezone::new(value).ok());
    let effective = viewer_tz.as_ref().unwrap_or(&utc);
    let shown = effective.format_datetime(unix_secs);
    let title = effective
        .format_strftime(unix_secs, "%Y-%m-%d %H:%M:%S UTC%:z")
        .unwrap_or_else(|_| format!("{shown} UTC+00:00"));
    let mut el = HtmlTime::new()
        .attr("datetime", &iso)
        .attr("data-livecell-local-time", "datetime")
        .attr("title", &title)
        .child(Html::text(&shown));
    if let Some(tz) = viewer_tz.as_ref() {
        el = el.attr("data-livecell-tz", tz.as_str());
    }
    el.to_html()
}

#[cfg(test)]
mod tests {
    use super::format_session_timestamp;

    #[test]
    fn formats_timestamps_consistently_in_user_timezone_with_offset_tooltip() {
        // 2026-12-11T20:12:09Z -> Asia/Dubai (UTC+04:00) 为 2026-12-12 00:12:09
        let created = 1_797_019_929_i64;
        // 2026-12-11T20:22:01Z -> Asia/Dubai (UTC+04:00) 为 2026-12-12 00:22:01
        let last_seen = 1_797_020_521_i64;

        let created_node = format_session_timestamp(created, Some("Asia/Dubai"));
        let created_html = created_node.__rendered();
        let last_seen_node = format_session_timestamp(last_seen, Some("Asia/Dubai"));
        let last_seen_html = last_seen_node.__rendered();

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
            created_html.contains(">2026-12-12 00:12:09</time>"),
            "{created_html}"
        );
        assert!(
            last_seen_html.contains(r#"title="2026-12-12 00:22:01 UTC+04:00""#),
            "{last_seen_html}"
        );
        assert!(
            last_seen_html.contains(">2026-12-12 00:22:01</time>"),
            "{last_seen_html}"
        );
    }

    #[test]
    fn formats_without_configured_timezone_with_utc_offset_tooltip() {
        let node = format_session_timestamp(1_797_019_929, None);
        let html = node.__rendered();
        assert!(
            html.contains(r#"data-livecell-local-time="datetime""#),
            "{html}"
        );
        assert!(!html.contains("data-livecell-tz="), "{html}");
        assert!(
            html.contains(r#"title="2026-12-11 20:12:09 UTC+00:00""#),
            "{html}"
        );
        assert!(html.contains(">2026-12-11 20:12:09</time>"), "{html}");
    }
}
