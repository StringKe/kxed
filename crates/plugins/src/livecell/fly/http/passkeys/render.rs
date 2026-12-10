use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDetails, HtmlDiv, HtmlForm, HtmlH2, HtmlInput, HtmlLabel, HtmlP, HtmlSpan,
    HtmlSummary, ToHtml,
};
use kxed_livecell::fly::account::{format_timestamp_in_tz, AccountPage, AccountProfile};
use kxed_livecell::sdui::{Color, EmptyState, Link, Schema, Size};
use kxed_livecell::{Html, MessageArg};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

pub(super) fn passkeys_url(accounts: &FlyAccounts, return_to: Option<&str>) -> String {
    let base = accounts.path("passkeys");
    match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "{base}?return_to={}",
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => base,
    }
}

/// 登录页「使用通行密钥登录」按钮区块，供 `passkey.ts` 自动接管（支持点击登录与 Conditional UI）。
pub(in crate::livecell::fly::http) fn login_passkey_block(
    accounts: &FlyAccounts,
    words: &Words,
    csrf: &str,
) -> Html {
    let button = HtmlButton::new()
        .attr("type", "button")
        .class("kxed-button kxed-color-default kxed-passkey-login-btn")
        .attr("data-kxed-passkey-login", "")
        .attr("data-kxed-passkey-conditional", "")
        .attr("data-kxed-passkey-start", accounts.path("login/passkey/start"))
        .attr(
            "data-kxed-passkey-finish",
            accounts.path("login/passkey/finish"),
        )
        .attr("data-kxed-passkey-csrf", csrf)
        .attr("data-kxed-passkey-username-input", "input[name=\"username\"]")
        .attr("data-kxed-passkey-error-target", "#kxed-passkey-login-error")
        .child(Html::text(&words.t("fly-passkeys-sign-in-button")))
        .to_html();

    let error_box = HtmlDiv::new()
        .attr("id", "kxed-passkey-login-error")
        .class("kxed-passkey-error")
        .attr("role", "alert")
        .attr("hidden", "")
        .to_html();

    HtmlDiv::new()
        .class("kxed-passkey-login")
        .child(button)
        .child(error_box)
        .to_html()
}

/// 账户中心 `{base}/passkeys` 通行密钥管理页正文。
#[allow(clippy::too_many_arguments)]
pub(super) fn build_page(
    accounts: &FlyAccounts,
    words: &Words,
    _profile: &AccountProfile,
    credentials: &[PasskeyCredential],
    csrf: &str,
    return_to: Option<&str>,
    notice: Option<&str>,
    impersonating: bool,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let mut page =
        status::blank(words, "fly-passkeys-title").subheading(t("fly-passkeys-subheading"));
    if let Some(notice) = notice {
        page = status::with_notice(page, words, notice);
    }
    let page = if impersonating {
        page
    } else {
        page.card(
            t("fly-passkeys-register-heading"),
            register_card(accounts, words, csrf),
        )
    };
    page.card(
        t("fly-passkeys-list-heading"),
        credential_list(accounts, words, credentials, csrf, return_to, impersonating),
    )
}

fn register_card(accounts: &FlyAccounts, words: &Words, csrf: &str) -> Html {
    let label = HtmlLabel::new()
        .attr("for", "kxed-passkey-name")
        .class("kxed-label")
        .child(Html::text(&words.t("fly-passkeys-name-label")))
        .to_html();
    let input = HtmlInput::new()
        .attr("id", "kxed-passkey-name")
        .attr("type", "text")
        .attr("name", "name")
        .attr("maxlength", "64")
        .attr("autocomplete", "off")
        .attr("data-1p-ignore", "true")
        .attr("placeholder", words.t("fly-passkeys-name-placeholder"))
        .class("kxed-input")
        .to_html();
    let button = HtmlButton::new()
        .attr("type", "button")
        .class("kxed-button kxed-color-primary")
        .attr("data-kxed-passkey-register", "")
        .attr(
            "data-kxed-passkey-start",
            accounts.path("passkeys/register/start"),
        )
        .attr(
            "data-kxed-passkey-finish",
            accounts.path("passkeys/register/finish"),
        )
        .attr("data-kxed-passkey-csrf", csrf)
        .attr("data-kxed-passkey-name-input", "#kxed-passkey-name")
        .attr(
            "data-kxed-passkey-error-target",
            "#kxed-passkey-register-error",
        )
        .child(Html::text(&words.t("fly-passkeys-register-button")))
        .to_html();
    let error_box = HtmlDiv::new()
        .attr("id", "kxed-passkey-register-error")
        .class("kxed-passkey-error")
        .attr("role", "alert")
        .attr("hidden", "")
        .to_html();
    let hint = HtmlP::new()
        .class("kxed-field-hint")
        .child(Html::text(&words.t("fly-passkeys-register-hint")))
        .to_html();
    let unsupported = HtmlP::new()
        .class("kxed-account-note")
        .attr("data-kxed-passkey-unsupported-fallback", "true")
        .attr("hidden", "")
        .child(Html::text(&words.t_or(
            "fly-passkeys-unsupported",
            "当前浏览器不支持通行密钥，或页面未使用 HTTPS 访问。请换用现代浏览器并通过 HTTPS 打开后重试。",
            "Passkeys require HTTPS and a browser that supports WebAuthn.",
        )))
        .to_html();

    HtmlDiv::new()
        .class("kxed-passkey-register")
        .child(HtmlH2::new().child(Html::text(&words.t("fly-passkeys-register-heading"))))
        .child(unsupported)
        .child(
            HtmlDiv::new()
                .class("kxed-field")
                .child(label)
                .child(input)
                .child(hint),
        )
        .child(HtmlDiv::new().class("kxed-actions").child(button))
        .child(error_box)
        .to_html()
}

fn credential_list(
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
        "internal" => words.t_or("fly-passkeys-transport-internal", "本机认证器", "This device"),
        "hybrid" => words.t_or(
            "fly-passkeys-transport-hybrid",
            "手机或跨设备",
            "Phone or cross-device",
        ),
        "usb" => words.t_or("fly-passkeys-transport-usb", "USB 安全密钥", "USB security key"),
        "nfc" => words.t_or("fly-passkeys-transport-nfc", "NFC 安全密钥", "NFC security key"),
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

#[cfg(test)]
mod tests {
    use super::credential_list;
    use crate::auth::PasskeyCredential;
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

    fn sample_cred(id: i64, last_used_at: Option<i64>) -> PasskeyCredential {
        PasskeyCredential {
            id,
            subject: "u-1".to_owned(),
            credential_id: b"cred-1".to_vec(),
            passkey_json: "{}".to_owned(),
            name: "MacBook Pro".to_owned(),
            transports: vec!["internal".to_owned()],
            sign_count: 1,
            created_at: 1_700_000_000,
            last_used_at,
        }
    }

    #[test]
    fn passkey_list_uses_local_time_and_delete_confirmation() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let words = Words::english();
        let creds = [sample_cred(42, Some(1_700_000_500))];
        let rendered = credential_list(&accounts, &words, &creds, "csrf-tok", Some("/admin"), false);
        let html = rendered.__rendered();

        // 创建时间与最后使用时间都通过 <time data-livecell-local-time="datetime"> 输出，带 ISO datetime 与 title 悬停提示
        assert_eq!(
            html.matches(r#"data-livecell-local-time="datetime""#).count(),
            2,
            "{html}"
        );
        assert!(
            html.contains(r#"datetime="2023-11-14T22:13:20Z""#),
            "{html}"
        );
        assert!(html.contains(r#"title="2023-11-14T22:13:20Z""#), "{html}");
        assert!(
            html.contains(r#"datetime="2023-11-14T22:21:40Z""#),
            "{html}"
        );
        assert!(html.contains(r#"title="2023-11-14T22:21:40Z""#), "{html}");
        assert!(!html.contains(" UTC"), "must not render raw UTC text: {html}");

        // 删除按钮包在二次确认 <details> 中，先展开确认提示再提交删除表单
        assert!(html.contains("<details class=\"kxed-fly-sessions-details\">"), "{html}");
        assert!(html.contains("<summary"), "{html}");
        assert!(html.contains("kxed-fly-sessions-confirm"), "{html}");
        assert!(html.contains("Delete this passkey?"), "{html}");
        assert!(html.contains(r#"action="/account/passkeys/delete""#), "{html}");
        assert!(html.contains(r#"data-kxed-submit-guard="true""#), "{html}");
    }

    #[test]
    fn passkey_never_used_renders_single_local_time() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let words = Words::english();
        let creds = [sample_cred(99, None)];
        let rendered = credential_list(&accounts, &words, &creds, "csrf-tok", None, false);
        let html = rendered.__rendered();

        assert_eq!(
            html.matches(r#"data-livecell-local-time="datetime""#).count(),
            1,
            "{html}"
        );
        assert!(html.contains("Never used"), "{html}");
    }

    #[test]
    fn passkey_page_renders_headings_fallback_human_transports_and_empty_state() {
        let accounts =
            FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
        let zh = Words::chinese();
        let reg_rendered = super::register_card(&accounts, &zh, "csrf-tok");
        let reg_html = reg_rendered.__rendered();
        assert!(reg_html.contains("<h2>"), "{reg_html}");
        assert!(
            reg_html.contains(r#"data-kxed-passkey-unsupported-fallback="true""#),
            "{reg_html}"
        );
        assert!(reg_html.contains("hidden"), "{reg_html}");

        let empty_rendered = credential_list(&accounts, &zh, &[], "csrf-tok", None, false);
        let empty_html = empty_rendered.__rendered();
        assert!(empty_html.contains("<h2>"), "{empty_html}");
        assert!(empty_html.contains("kxed-empty"), "{empty_html}");
        assert!(empty_html.contains(r##"href="#kxed-passkey-name""##), "{empty_html}");

        let mut cred = sample_cred(7, None);
        cred.transports = vec!["internal".to_owned(), "usb".to_owned(), "hybrid".to_owned()];
        let list_rendered = credential_list(&accounts, &zh, &[cred], "csrf-tok", None, false);
        let list_html = list_rendered.__rendered();
        assert!(list_html.contains("本机认证器"), "{list_html}");
        assert!(list_html.contains("USB 安全密钥"), "{list_html}");
        assert!(list_html.contains("手机或跨设备"), "{list_html}");
        assert!(!list_html.contains(">internal"), "{list_html}");
        assert!(list_html.contains("确认删除"), "{list_html}");
    }
}
