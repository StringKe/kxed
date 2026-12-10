use super::ua::{parse_user_agent, truncate_user_agent};
use crate::auth::AuthSessionInfo;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDetails, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlP, HtmlSpan, HtmlSummary,
    HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};
use kxed_livecell::fly::account::format_timestamp_in_tz;
use kxed_livecell::sdui::{Badge, Color, EmptyState, Size};
use kxed_livecell::Html as Content;

pub(super) fn session_list(
    accounts: &FlyAccounts,
    words: &Words,
    sessions: &[AuthSessionInfo],
    current_session_id: &str,
    csrf: &str,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let has_others = sessions
        .iter()
        .any(|session| session.id != current_session_id);
    let mut header = HtmlDiv::new()
        .class("kxed-fly-sessions-header")
        .child(HtmlH2::new().child(Content::text(&t("fly-sessions-list-heading"))));
    if has_others {
        header = header.child(revoke_others_control(accounts, words, csrf, return_to));
    }
    let body = if sessions.is_empty() {
        EmptyState::make()
            .title(t("fly-sessions-empty"))
            .description(t("fly-sessions-empty-description"))
            .render()
    } else {
        let cols = [
            "fly-sessions-device",
            "fly-sessions-ip",
            "fly-sessions-created-at",
            "fly-sessions-last-seen-at",
            "fly-sessions-expires-at",
            "fly-sessions-actions",
        ];
        let head = HtmlThead::new().child(
            HtmlTr::new().children(
                cols.into_iter()
                    .map(|key| HtmlTh::new().child(Content::text(&t(key))).to_html()),
            ),
        );
        let rows = sessions.iter().map(|info| {
            session_row(
                accounts,
                words,
                info,
                info.id == current_session_id,
                csrf,
                return_to,
            )
        });
        HtmlDiv::new()
            .class("kxed-fly-sessions-table-wrap")
            .child(
                HtmlTable::new()
                    .class("kxed-fly-sessions-table")
                    .child(head)
                    .child(HtmlTbody::new().children(rows)),
            )
            .to_html()
    };
    HtmlDiv::new()
        .class("kxed-account-form")
        .child(header)
        .child(body)
        .to_html()
}

fn session_row(
    accounts: &FlyAccounts,
    words: &Words,
    info: &AuthSessionInfo,
    is_current: bool,
    csrf: &str,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let raw_ua = info
        .user_agent
        .as_deref()
        .map(str::trim)
        .filter(|ua| !ua.is_empty());
    let label = parse_user_agent(raw_ua)
        .or_else(|| truncate_user_agent(raw_ua, 32))
        .unwrap_or_else(|| t("fly-sessions-device-unknown"));
    let mut device_cell = HtmlDiv::new().class("kxed-fly-sessions-device").child(
        HtmlSpan::new()
            .class("kxed-fly-sessions-device-name")
            .child(Content::text(&label)),
    );
    if let Some(ua) = raw_ua {
        device_cell = device_cell.attr("title", ua);
    }
    if is_current {
        device_cell = device_cell.child(
            Badge::make(t("fly-sessions-current"))
                .color(Color::Success)
                .size(Size::Sm)
                .render(),
        );
    }
    let ip_text = info
        .ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| t("fly-sessions-ip-unknown"));
    let ip_cell = HtmlSpan::new()
        .class("kxed-fly-sessions-meta")
        .child(Content::text(&ip_text))
        .to_html();
    let action_cell = if is_current {
        HtmlSpan::new()
            .class("kxed-fly-sessions-current-note")
            .child(Content::text(&t("fly-sessions-current-note")))
            .to_html()
    } else {
        revoke_session_control(accounts, words, &info.id, csrf, return_to)
    };
    let tz = words.timezone();
    HtmlTr::new()
        .child(HtmlTd::new().child(device_cell.to_html()))
        .child(HtmlTd::new().child(ip_cell))
        .child(
            HtmlTd::new()
                .class("kxed-fly-sessions-meta")
                .child(format_timestamp_in_tz(info.created_at, tz)),
        )
        .child(
            HtmlTd::new()
                .class("kxed-fly-sessions-meta")
                .child(format_timestamp_in_tz(info.last_seen_at, tz)),
        )
        .child(
            HtmlTd::new()
                .class("kxed-fly-sessions-meta")
                .child(format_timestamp_in_tz(info.expires_at, tz)),
        )
        .child(
            HtmlTd::new()
                .class("kxed-fly-sessions-actions-cell")
                .child(action_cell),
        )
        .to_html()
}

fn revoke_session_control(
    accounts: &FlyAccounts,
    words: &Words,
    session_id: &str,
    csrf: &str,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let mut form = HtmlForm::new()
        .attr("method", "post")
        .attr("action", accounts.path("sessions/revoke"))
        .attr("data-kxed-submit-guard", "true")
        .child(hidden_input("csrf", csrf))
        .child(hidden_input("session_id", session_id));
    if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
        form = form.child(hidden_input("return_to", &back));
    }
    form = form.child(
        HtmlButton::new()
            .r#type("submit")
            .class("kxed-button kxed-color-danger")
            .attr("data-kxed-size", "sm")
            .child(Content::text(&t("fly-sessions-revoke-confirm-action"))),
    );
    HtmlDetails::new()
        .class("kxed-fly-sessions-details")
        .child(
            HtmlSummary::new()
                .class("kxed-button kxed-button-outlined kxed-color-danger")
                .attr("data-kxed-size", "sm")
                .child(Content::text(&t("fly-sessions-revoke"))),
        )
        .child(
            HtmlP::new()
                .class("kxed-fly-sessions-confirm")
                .child(Content::text(&t("fly-sessions-revoke-confirm"))),
        )
        .child(form)
        .to_html()
}

fn revoke_others_control(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let mut form = HtmlForm::new()
        .attr("method", "post")
        .attr("action", accounts.path("sessions/revoke-others"))
        .attr("data-kxed-submit-guard", "true")
        .child(hidden_input("csrf", csrf));
    if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
        form = form.child(hidden_input("return_to", &back));
    }
    form = form.child(
        HtmlButton::new()
            .r#type("submit")
            .class("kxed-button kxed-color-danger")
            .attr("data-kxed-size", "sm")
            .child(Content::text(&t(
                "fly-sessions-revoke-others-confirm-action",
            ))),
    );
    HtmlDetails::new()
        .class("kxed-fly-sessions-details")
        .child(
            HtmlSummary::new()
                .class("kxed-button kxed-button-outlined kxed-color-danger")
                .attr("data-kxed-size", "sm")
                .child(Content::text(&t("fly-sessions-revoke-others"))),
        )
        .child(
            HtmlP::new()
                .class("kxed-fly-sessions-confirm")
                .child(Content::text(&t("fly-sessions-revoke-others-confirm"))),
        )
        .child(form)
        .to_html()
}

fn hidden_input(name: &str, value: &str) -> Content {
    HtmlInput::new()
        .r#type("hidden")
        .attr("name", name)
        .attr("value", value)
        .to_html()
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
        let html = rendered.__rendered();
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
        let html = rendered.__rendered();
        assert_eq!(
            html.matches(r#"data-kxed-submit-guard="true""#).count(),
            2,
            "{html}"
        );
    }
}
