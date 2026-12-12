use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::sdui::{render_timestamp_in_tz, Color, EmptyState, Link, Schema, Size};
use kxed_livecell::{MessageArg, RenderSink, RenderSsr};

pub(super) fn credential_list(
    accounts: &FlyAccounts,
    words: &Words,
    credentials: &[PasskeyCredential],
    csrf: &str,
    return_to: Option<&str>,
    impersonating: bool,
) -> RenderedFragment {
    RenderedFragment::render(|sink| {
        sink.buf.push_static("<div class=\"kxed-account-form\"><h2>");
        sink.buf.push_escaped(&words.t("fly-passkeys-list-heading"));
        sink.buf.push_static("</h2>");
        if credentials.is_empty() {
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
            empty.render_to(sink);
        } else {
            sink.buf.push_static("<div class=\"kxed-sessions-list\">");
            let never_used = words.t("fly-passkeys-never-used");
            for cred in credentials {
                sink.buf.push_static(
                    "<div class=\"kxed-session-item\"><div class=\"kxed-session-info\"><div class=\"kxed-session-device\">",
                );
                sink.buf.push_escaped(&cred.name);
                sink.buf.push_static("</div><div class=\"kxed-session-meta\">");
                render_labeled_time(words, "fly-passkeys-created-at", cred.created_at, sink);
                match cred.last_used_at {
                    Some(ts) => {
                        render_labeled_time(words, "fly-passkeys-last-used-at", ts, sink);
                    }
                    None => {
                        sink.buf.push_static("<span>");
                        sink.buf.push_escaped(&never_used);
                        sink.buf.push_static("</span>");
                    }
                }
                if !cred.transports.is_empty() {
                    let labels: Vec<String> = cred
                        .transports
                        .iter()
                        .map(|tr| transport_label(words, tr))
                        .collect();
                    sink.buf.push_static("<span class=\"kxed-badge\">");
                    sink.buf.push_escaped(&labels.join(", "));
                    sink.buf.push_static("</span>");
                }
                sink.buf.push_static("</div></div>");
                if !impersonating {
                    sink.buf.push_static("<div class=\"kxed-session-actions\">");
                    render_delete_passkey_control(accounts, words, cred.id, csrf, return_to, sink);
                    sink.buf.push_static("</div>");
                }
                sink.buf.push_static("</div>");
            }
            sink.buf.push_static("</div>");
        }
        sink.buf.push_static("</div>");
    })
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

fn render_delete_passkey_control(
    accounts: &FlyAccounts,
    words: &Words,
    cred_id: i64,
    csrf: &str,
    return_to: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let resource = words.t("fly-passkeys-default-name");
    let confirm_heading = words.t_with(
        "fly-delete-confirm",
        &[
            ("resource", MessageArg::from(resource.clone())),
            ("resource_inline", MessageArg::from(resource.to_lowercase())),
        ],
    );
    let confirm_text = format!("{confirm_heading} {}", words.t("fly-delete-irreversible"));
    let delete_action = accounts.path("passkeys/delete");
    let cred_id_str = cred_id.to_string();
    let delete_button = words.t("fly-passkeys-delete-button");
    let delete_confirm_action = words.t_or(
        "fly-passkeys-delete-confirm-action",
        "确认删除",
        "Delete passkey",
    );
    sink.buf.push_static(
        "<details class=\"kxed-fly-sessions-details\"><summary class=\"kxed-button kxed-button-outlined kxed-color-danger\" data-kxed-size=\"sm\">",
    );
    sink.buf.push_escaped(&delete_button);
    sink.buf
        .push_static("</summary><p class=\"kxed-fly-sessions-confirm\">");
    sink.buf.push_escaped(&confirm_text);
    sink.buf
        .push_static("</p><form method=\"post\" action=\"");
    sink.buf.push_attr_escaped(&delete_action);
    sink.buf
        .push_static("\" data-kxed-submit-guard=\"true\"><input type=\"hidden\" name=\"csrf\" value=\"");
    sink.buf.push_attr_escaped(csrf);
    sink.buf
        .push_static("\"><input type=\"hidden\" name=\"id\" value=\"");
    sink.buf.push_attr_escaped(&cred_id_str);
    sink.buf.push_static("\">");
    if let Some(back) = return_to.and_then(|p| accounts.return_path(p)) {
        sink.buf
            .push_static("<input type=\"hidden\" name=\"return_to\" value=\"");
        sink.buf.push_attr_escaped(&back);
        sink.buf.push_static("\">");
    }
    sink.buf.push_static(
        "<button type=\"submit\" class=\"kxed-button kxed-color-danger\" data-kxed-size=\"sm\">",
    );
    sink.buf.push_escaped(&delete_confirm_action);
    sink.buf.push_static("</button></form></details>");
}

fn render_labeled_time(words: &Words, key: &str, unix_secs: i64, sink: &mut RenderSink<'_>) {
    const TIME_SLOT: &str = "\u{E000}";
    let template = words.t_with(key, &[("time", MessageArg::from(TIME_SLOT))]);
    let time_html = render_timestamp_in_tz(unix_secs, words.timezone());
    sink.buf.push_static("<span>");
    if let Some((before, after)) = template.split_once(TIME_SLOT) {
        if !before.is_empty() {
            sink.buf.push_escaped(before);
        }
        time_html.render_to(sink);
        if !after.is_empty() {
            sink.buf.push_escaped(after);
        }
    } else {
        sink.buf.push_escaped(&template);
        time_html.render_to(sink);
    }
    sink.buf.push_static("</span>");
}
