use super::ua::{parse_user_agent, truncate_user_agent};
use crate::auth::AuthSessionInfo;
use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::sdui::{render_timestamp_in_tz, Badge, Color, EmptyState, Size};
use kxed_livecell::{RenderSink, RenderSsr};

pub(super) fn session_list(
    accounts: &FlyAccounts,
    words: &Words,
    sessions: &[AuthSessionInfo],
    current_session_id: &str,
    csrf: &str,
    return_to: Option<&str>,
) -> RenderedFragment {
    let t = |key: &str| words.t(key);
    let has_others = sessions
        .iter()
        .any(|session| session.id != current_session_id);
    RenderedFragment::render(|sink| {
        sink.buf
            .push_static("<div class=\"kxed-account-form\"><div class=\"kxed-fly-sessions-header\"><h2>");
        sink.buf.push_escaped(&t("fly-sessions-list-heading"));
        sink.buf.push_static("</h2>");
        if has_others {
            render_revoke_others_control(accounts, words, csrf, return_to, sink);
        }
        sink.buf.push_static("</div>");
        if sessions.is_empty() {
            EmptyState::make()
                .title(t("fly-sessions-empty"))
                .description(t("fly-sessions-empty-description"))
                .render_to(sink);
        } else {
            let cols = [
                "fly-sessions-device",
                "fly-sessions-ip",
                "fly-sessions-created-at",
                "fly-sessions-last-seen-at",
                "fly-sessions-expires-at",
                "fly-sessions-actions",
            ];
            sink.buf.push_static(
                "<div class=\"kxed-fly-sessions-table-wrap\"><table class=\"kxed-fly-sessions-table\"><thead><tr>",
            );
            for key in cols {
                sink.buf.push_static("<th>");
                sink.buf.push_escaped(&t(key));
                sink.buf.push_static("</th>");
            }
            sink.buf.push_static("</tr></thead><tbody>");
            for info in sessions {
                render_session_row(
                    accounts,
                    words,
                    info,
                    info.id == current_session_id,
                    csrf,
                    return_to,
                    sink,
                );
            }
            sink.buf.push_static("</tbody></table></div>");
        }
        sink.buf.push_static("</div>");
    })
}

fn render_session_row(
    accounts: &FlyAccounts,
    words: &Words,
    info: &AuthSessionInfo,
    is_current: bool,
    csrf: &str,
    return_to: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let t = |key: &str| words.t(key);
    let raw_ua = info
        .user_agent
        .as_deref()
        .map(str::trim)
        .filter(|ua| !ua.is_empty());
    let label = parse_user_agent(raw_ua)
        .or_else(|| truncate_user_agent(raw_ua, 32))
        .unwrap_or_else(|| t("fly-sessions-device-unknown"));
    sink.buf
        .push_static("<tr><td><div class=\"kxed-fly-sessions-device\"");
    if let Some(ua) = raw_ua {
        sink.buf.push_static(" title=\"");
        sink.buf.push_attr_escaped(ua);
        sink.buf.push_static("\"");
    }
    sink.buf
        .push_static("><span class=\"kxed-fly-sessions-device-name\">");
    sink.buf.push_escaped(&label);
    sink.buf.push_static("</span>");
    if is_current {
        Badge::make(t("fly-sessions-current"))
            .color(Color::Success)
            .size(Size::Sm)
            .render_to(sink);
    }
    let ip_text = info
        .ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| t("fly-sessions-ip-unknown"));
    let tz = words.timezone();
    sink.buf
        .push_static("</div></td><td><span class=\"kxed-fly-sessions-meta\">");
    sink.buf.push_escaped(&ip_text);
    sink.buf
        .push_static("</span></td><td class=\"kxed-fly-sessions-meta\">");
    render_timestamp_in_tz(info.created_at, tz).render_to(sink);
    sink.buf
        .push_static("</td><td class=\"kxed-fly-sessions-meta\">");
    render_timestamp_in_tz(info.last_seen_at, tz).render_to(sink);
    sink.buf
        .push_static("</td><td class=\"kxed-fly-sessions-meta\">");
    render_timestamp_in_tz(info.expires_at, tz).render_to(sink);
    sink.buf
        .push_static("</td><td class=\"kxed-fly-sessions-actions-cell\">");
    if is_current {
        sink.buf
            .push_static("<span class=\"kxed-fly-sessions-current-note\">");
        sink.buf.push_escaped(&t("fly-sessions-current-note"));
        sink.buf.push_static("</span>");
    } else {
        render_revoke_session_control(accounts, words, &info.id, csrf, return_to, sink);
    }
    sink.buf.push_static("</td></tr>");
}

fn render_revoke_session_control(
    accounts: &FlyAccounts,
    words: &Words,
    session_id: &str,
    csrf: &str,
    return_to: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let t = |key: &str| words.t(key);
    let action = accounts.path("sessions/revoke");
    sink.buf.push_static(
        "<details class=\"kxed-fly-sessions-details\"><summary class=\"kxed-button kxed-button-outlined kxed-color-danger\" data-kxed-size=\"sm\">",
    );
    sink.buf.push_escaped(&t("fly-sessions-revoke"));
    sink.buf
        .push_static("</summary><p class=\"kxed-fly-sessions-confirm\">");
    sink.buf.push_escaped(&t("fly-sessions-revoke-confirm"));
    sink.buf.push_static("</p><form method=\"post\" action=\"");
    sink.buf.push_attr_escaped(&action);
    sink.buf.push_static("\" data-kxed-submit-guard=\"true\">");
    write_hidden_input("csrf", csrf, sink);
    write_hidden_input("session_id", session_id, sink);
    if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
        write_hidden_input("return_to", &back, sink);
    }
    sink.buf.push_static(
        "<button type=\"submit\" class=\"kxed-button kxed-color-danger\" data-kxed-size=\"sm\">",
    );
    sink.buf
        .push_escaped(&t("fly-sessions-revoke-confirm-action"));
    sink.buf.push_static("</button></form></details>");
}

fn render_revoke_others_control(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    return_to: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let t = |key: &str| words.t(key);
    let action = accounts.path("sessions/revoke-others");
    sink.buf.push_static(
        "<details class=\"kxed-fly-sessions-details\"><summary class=\"kxed-button kxed-button-outlined kxed-color-danger\" data-kxed-size=\"sm\">",
    );
    sink.buf.push_escaped(&t("fly-sessions-revoke-others"));
    sink.buf
        .push_static("</summary><p class=\"kxed-fly-sessions-confirm\">");
    sink.buf
        .push_escaped(&t("fly-sessions-revoke-others-confirm"));
    sink.buf.push_static("</p><form method=\"post\" action=\"");
    sink.buf.push_attr_escaped(&action);
    sink.buf.push_static("\" data-kxed-submit-guard=\"true\">");
    write_hidden_input("csrf", csrf, sink);
    if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
        write_hidden_input("return_to", &back, sink);
    }
    sink.buf.push_static(
        "<button type=\"submit\" class=\"kxed-button kxed-color-danger\" data-kxed-size=\"sm\">",
    );
    sink.buf
        .push_escaped(&t("fly-sessions-revoke-others-confirm-action"));
    sink.buf.push_static("</button></form></details>");
}

fn write_hidden_input(name: &str, value: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<input type=\"hidden\" name=\"");
    sink.buf.push_attr_escaped(name);
    sink.buf.push_static("\" value=\"");
    sink.buf.push_attr_escaped(value);
    sink.buf.push_static("\">");
}

#[cfg(test)]
mod tests {
    use super::session_list;
    use crate::livecell::fly::http::words::Words;
    use crate::livecell::fly::FlyAccounts;
    use kxed_livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
    use kxed_livecell::Viewer;
    use std::sync::Arc;

    struct DummyService;

    impl AccountService for DummyService {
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

    #[test]
    fn empty_session_list_renders_empty_state_without_revoke_others() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let words = Words::english();
        let rendered = session_list(&accounts, &words, &[], "current-id", "csrf-tok", None);
        let html = rendered.as_str();
        assert!(html.contains("No active sessions"), "{html}");
        assert!(!html.contains("sessions/revoke-others"), "{html}");
    }

    #[test]
    fn session_revoke_forms_include_submit_guard() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let words = Words::english();
        let sessions = vec![
            crate::auth::AuthSessionInfo {
                id: "current-id".to_owned(),
                guard: kxed_core::GuardName::new("web").expect("valid guard"),
                subject: "u-1".to_owned(),
                tenant: None,
                kind: crate::auth::AuthKind::Session,
                device: "Chrome".to_owned(),
                abilities: Vec::new(),
                created_at: 1_700_000_000,
                last_seen_at: 1_700_000_100,
                expires_at: 1_700_100_000,
                idle_secs: 0,
                remember: false,
                impersonator: None,
                ip: None,
                user_agent: Some("Chrome/120".to_owned()),
            },
            crate::auth::AuthSessionInfo {
                id: "other-id".to_owned(),
                guard: kxed_core::GuardName::new("web").expect("valid guard"),
                subject: "u-1".to_owned(),
                tenant: None,
                kind: crate::auth::AuthKind::Session,
                device: "Safari".to_owned(),
                abilities: Vec::new(),
                created_at: 1_700_000_000,
                last_seen_at: 1_700_000_100,
                expires_at: 1_700_100_000,
                idle_secs: 0,
                remember: false,
                impersonator: None,
                ip: None,
                user_agent: Some("Safari/17".to_owned()),
            },
        ];
        let rendered = session_list(&accounts, &words, &sessions, "current-id", "csrf-tok", None);
        let html = rendered.as_str();
        assert_eq!(
            html.matches(r#"data-kxed-submit-guard="true""#).count(),
            2,
            "{html}"
        );
    }
}
