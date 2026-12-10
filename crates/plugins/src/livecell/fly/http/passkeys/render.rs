use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{
    HtmlButton, HtmlDiv, HtmlForm, HtmlInput, HtmlLabel, HtmlP, HtmlSpan, ToHtml,
};
use kxed_livecell::fly::account::{AccountPage, AccountProfile};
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
    profile: &AccountProfile,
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
    let page = page.user(&profile.display_name, profile.identifier());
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

    HtmlDiv::new()
        .class("kxed-passkey-register")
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
    if credentials.is_empty() {
        return HtmlP::new()
            .class("kxed-sessions-empty")
            .child(Html::text(&words.t("fly-passkeys-empty")))
            .to_html();
    }
    let mut rows = HtmlDiv::new().class("kxed-sessions-list");
    for cred in credentials {
        let created_text = words.t_with(
            "fly-passkeys-created-at",
            &[("time", MessageArg::from(format_utc_timestamp(cred.created_at)))],
        );
        let used_text = match cred.last_used_at {
            Some(ts) => words.t_with(
                "fly-passkeys-last-used-at",
                &[("time", MessageArg::from(format_utc_timestamp(ts)))],
            ),
            None => words.t("fly-passkeys-never-used"),
        };
        let mut meta = HtmlDiv::new()
            .class("kxed-session-meta")
            .child(HtmlSpan::new().child(Html::text(&created_text)))
            .child(HtmlSpan::new().child(Html::text(&used_text)));
        if !cred.transports.is_empty() {
            meta = meta.child(
                HtmlSpan::new()
                    .class("kxed-badge")
                    .child(Html::text(&cred.transports.join(", "))),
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
            let mut form = HtmlForm::new()
                .attr("method", "post")
                .attr("action", accounts.path("passkeys/delete"))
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
                        .attr("value", cred.id.to_string()),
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
                    .child(Html::text(&words.t("fly-passkeys-delete-button"))),
            );
            item = item.child(HtmlDiv::new().class("kxed-session-actions").child(form));
        }
        rows = rows.child(item);
    }
    rows.to_html()
}

fn format_utc_timestamp(unix_secs: i64) -> String {
    match time::OffsetDateTime::from_unix_timestamp(unix_secs) {
        Ok(dt) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02} UTC",
            dt.year(),
            u8::from(dt.month()),
            dt.day(),
            dt.hour(),
            dt.minute()
        ),
        Err(_) => unix_secs.to_string(),
    }
}
