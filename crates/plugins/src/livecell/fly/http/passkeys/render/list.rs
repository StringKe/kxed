use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDetails, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlP, HtmlSpan, HtmlSummary,
    ToHtml,
};
use kxed_livecell::fly::account::format_timestamp_in_tz;
use kxed_livecell::sdui::{Color, EmptyState, Link, Schema, Size};
use kxed_livecell::{Html, MessageArg};

pub(super) fn credential_list(
    accounts: &FlyAccounts,
    words: &Words,
    credentials: &[PasskeyCredential],
    csrf: &str,
    return_to: Option<&str>,
    impersonating: bool,
) -> Html {
    let body = if credentials.is_empty() {
        let mut empty = EmptyState::make()
            .title(words.t("fly-passkeys-empty"))
            .description(words.t("fly-passkeys-register-hint"));
        if !impersonating {
            empty = empty.actions(
                Schema::new().component(
                    Link::make(
                        words.t_or("fly-passkeys-empty-cta", "添加通行密钥", "Add passkey"),
                        "#kxed-passkey-name",
                    )
                    .external()
                    .button()
                    .color(Color::Primary)
                    .size(Size::Sm),
                ),
            );
        }
        empty.render()
    } else {
        let mut rows = HtmlDiv::new().class("kxed-sessions-list");
        for cred in credentials {
            let created = render_labeled_time(words, "fly-passkeys-created-at", cred.created_at);
            let used = match cred.last_used_at {
                Some(ts) => render_labeled_time(words, "fly-passkeys-last-used-at", ts),
                None => HtmlSpan::new()
                    .child(Html::text(&words.t("fly-passkeys-never-used")))
                    .to_html(),
            };
            let mut meta = HtmlDiv::new()
                .class("kxed-session-meta")
                .child(created)
                .child(used);
            if !cred.transports.is_empty() {
                let labels: Vec<String> = cred
                    .transports
                    .iter()
                    .map(|tr| transport_label(words, tr))
                    .collect();
                meta = meta.child(
                    HtmlSpan::new()
                        .class("kxed-badge")
                        .child(Html::text(&labels.join(", "))),
                );
            }
            let info = HtmlDiv::new()
                .class("kxed-session-info")
                .child(
                    HtmlDiv::new()
                        .class("kxed-session-device")
                        .child(Html::text(&cred.name)),
                )
                .child(meta);

            let mut item = HtmlDiv::new().class("kxed-session-item").child(info);
            if !impersonating {
                let delete_control =
                    delete_passkey_control(accounts, words, cred.id, csrf, return_to);
                item = item.child(
                    HtmlDiv::new()
                        .class("kxed-session-actions")
                        .child(delete_control),
                );
            }
            rows = rows.child(item);
        }
        rows.to_html()
    };
    HtmlDiv::new()
        .class("kxed-account-form")
        .child(HtmlH2::new().child(Html::text(&words.t("fly-passkeys-list-heading"))))
        .child(body)
        .to_html()
}

fn transport_label(words: &Words, transport: &str) -> String {
    match transport.trim().to_ascii_lowercase().as_str() {
        "internal" => words.t_or("fly-passkeys-transport-internal", "本机设备", "This device"),
        "hybrid" => words.t_or(
            "fly-passkeys-transport-hybrid",
            "手机或跨设备",
            "Phone or cross-device",
        ),
        "usb" => words.t_or(
            "fly-passkeys-transport-usb",
            "USB 安全密钥",
            "USB security key",
        ),
        "nfc" => words.t_or(
            "fly-passkeys-transport-nfc",
            "NFC 安全密钥",
            "NFC security key",
        ),
        "ble" => words.t_or(
            "fly-passkeys-transport-ble",
            "蓝牙安全密钥",
            "Bluetooth security key",
        ),
        other => other.to_owned(),
    }
}

fn delete_passkey_control(
    accounts: &FlyAccounts,
    words: &Words,
    cred_id: i64,
    csrf: &str,
    return_to: Option<&str>,
) -> Html {
    let resource = words.t("fly-passkeys-default-name");
    let confirm_heading = words.t_with(
        "fly-delete-confirm",
        &[
            ("resource", MessageArg::from(resource.clone())),
            ("resource_inline", MessageArg::from(resource.to_lowercase())),
        ],
    );
    let confirm_text = format!("{confirm_heading} {}", words.t("fly-delete-irreversible"));
    let mut form = HtmlForm::new()
        .attr("method", "post")
        .attr("action", accounts.path("passkeys/delete"))
        .attr("data-kxed-submit-guard", "true")
        .child(
            HtmlInput::new()
                .attr("type", "hidden")
                .attr("name", "csrf")
                .attr("value", csrf),
        )
        .child(
            HtmlInput::new()
                .attr("type", "hidden")
                .attr("name", "id")
                .attr("value", cred_id.to_string()),
        );
    if let Some(back) = return_to.and_then(|p| accounts.return_path(p)) {
        form = form.child(
            HtmlInput::new()
                .attr("type", "hidden")
                .attr("name", "return_to")
                .attr("value", back),
        );
    }
    form = form.child(
        HtmlButton::new()
            .attr("type", "submit")
            .class("kxed-button kxed-color-danger")
            .attr("data-kxed-size", "sm")
            .child(Html::text(&words.t_or(
                "fly-passkeys-delete-confirm-action",
                "确认删除",
                "Delete passkey",
            ))),
    );
    HtmlDetails::new()
        .class("kxed-fly-sessions-details")
        .child(
            HtmlSummary::new()
                .class("kxed-button kxed-button-outlined kxed-color-danger")
                .attr("data-kxed-size", "sm")
                .child(Html::text(&words.t("fly-passkeys-delete-button"))),
        )
        .child(
            HtmlP::new()
                .class("kxed-fly-sessions-confirm")
                .child(Html::text(&confirm_text)),
        )
        .child(form)
        .to_html()
}

fn render_labeled_time(words: &Words, key: &str, unix_secs: i64) -> Html {
    const TIME_SLOT: &str = "\u{E000}";
    let template = words.t_with(key, &[("time", MessageArg::from(TIME_SLOT))]);
    let time_html = format_timestamp_in_tz(unix_secs, words.timezone());
    let mut span = HtmlSpan::new();
    if let Some((before, after)) = template.split_once(TIME_SLOT) {
        if !before.is_empty() {
            span = span.child(Html::text(before));
        }
        span = span.child(time_html);
        if !after.is_empty() {
            span = span.child(Html::text(after));
        }
    } else {
        span = span.child(Html::text(&template)).child(time_html);
    }
    span.to_html()
}
