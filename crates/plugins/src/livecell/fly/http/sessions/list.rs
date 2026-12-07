use super::ua::parse_user_agent;
use crate::auth::AuthSessionInfo;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDetails, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlP, HtmlSpan, HtmlSummary,
    HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTime, HtmlTr, ToHtml,
};
use kxed_livecell::sdui::{Badge, Color, EmptyState};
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
    let label = parse_user_agent(info.user_agent.as_deref())
        .unwrap_or_else(|| t("fly-sessions-device-unknown"));
    let mut device_head = HtmlDiv::new()
        .class("kxed-fly-sessions-device-head")
        .child(HtmlSpan::new().child(Content::text(&label)));
    if is_current {
        device_head = device_head.child(
            Badge::make(t("fly-sessions-current"))
                .color(Color::Success)
                .render(),
        );
    }
    let mut device_cell = HtmlDiv::new()
        .class("kxed-fly-sessions-device")
        .child(device_head);
    if let Some(raw_ua) = info
        .user_agent
        .as_deref()
        .filter(|ua| !ua.trim().is_empty())
    {
        device_cell = device_cell.child(
            HtmlSpan::new()
                .class("kxed-fly-sessions-ua")
                .attr("title", raw_ua)
                .child(Content::text(raw_ua)),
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
    HtmlTr::new()
        .children(
            [
                device_cell.to_html(),
                ip_cell,
                format_local_timestamp(info.created_at),
                format_local_timestamp(info.last_seen_at),
                format_local_timestamp(info.expires_at),
                action_cell,
            ]
            .into_iter()
            .map(|cell| HtmlTd::new().child(cell).to_html()),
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
        .child(hidden_input("csrf", csrf))
        .child(hidden_input("session_id", session_id));
    if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
        form = form.child(hidden_input("return_to", &back));
    }
    form = form.child(
        HtmlButton::new()
            .r#type("submit")
            .class("kxed-button kxed-color-danger")
            .child(Content::text(&t("fly-sessions-revoke-confirm-action"))),
    );
    HtmlDetails::new()
        .class("kxed-fly-sessions-details")
        .child(
            HtmlSummary::new()
                .class("kxed-button kxed-color-danger")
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
        .child(hidden_input("csrf", csrf));
    if let Some(back) = return_to.and_then(|path| accounts.return_path(path)) {
        form = form.child(hidden_input("return_to", &back));
    }
    form = form.child(
        HtmlButton::new()
            .r#type("submit")
            .class("kxed-button kxed-color-danger")
            .child(Content::text(&t(
                "fly-sessions-revoke-others-confirm-action",
            ))),
    );
    HtmlDetails::new()
        .class("kxed-fly-sessions-details")
        .child(
            HtmlSummary::new()
                .class("kxed-button kxed-color-danger")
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

fn format_local_timestamp(unix_secs: i64) -> Content {
    let iso = iso_utc_from_unix(unix_secs);
    let shown = iso.replace('T', " ").replace('Z', " UTC");
    HtmlTime::new()
        .class("kxed-fly-sessions-meta")
        .attr("datetime", &iso)
        .attr("data-livecell-local-time", "datetime")
        .attr("title", &shown)
        .child(Content::text(&shown))
        .to_html()
}

fn iso_utc_from_unix(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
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
}
