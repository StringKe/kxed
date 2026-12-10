mod list;
#[cfg(test)]
mod tests;

use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{HtmlButton, HtmlDiv, HtmlH2, HtmlInput, HtmlLabel, HtmlP, ToHtml};
use kxed_livecell::fly::account::{AccountPage, AccountProfile};
use kxed_livecell::Html;
use list::credential_list;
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
        .attr(
            "data-kxed-passkey-start",
            accounts.path("login/passkey/start"),
        )
        .attr(
            "data-kxed-passkey-finish",
            accounts.path("login/passkey/finish"),
        )
        .attr("data-kxed-passkey-csrf", csrf)
        .attr(
            "data-kxed-passkey-username-input",
            "input[name=\"username\"]",
        )
        .attr(
            "data-kxed-passkey-error-target",
            "#kxed-passkey-login-error",
        )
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
