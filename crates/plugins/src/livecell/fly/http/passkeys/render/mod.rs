mod list;
#[cfg(test)]
mod tests;

use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::status::{self, RenderedFragment};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{AccountPage, AccountProfile};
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
) -> RenderedFragment {
    let start_url = accounts.path("login/passkey/start");
    let finish_url = accounts.path("login/passkey/finish");
    let button_label = words.t("fly-passkeys-sign-in-button");
    RenderedFragment::render(|sink| {
        sink.buf.push_static(
            "<div class=\"kxed-passkey-login\"><button type=\"button\" class=\"kxed-button kxed-color-default kxed-passkey-login-btn\" data-kxed-passkey-login=\"\" data-kxed-passkey-conditional=\"\" data-kxed-passkey-start=\"",
        );
        sink.buf.push_attr_escaped(&start_url);
        sink.buf.push_static("\" data-kxed-passkey-finish=\"");
        sink.buf.push_attr_escaped(&finish_url);
        sink.buf.push_static("\" data-kxed-passkey-csrf=\"");
        sink.buf.push_attr_escaped(csrf);
        sink.buf.push_static(
            "\" data-kxed-passkey-username-input=\"input[name=&quot;username&quot;]\" data-kxed-passkey-error-target=\"#kxed-passkey-login-error\">",
        );
        sink.buf.push_escaped(&button_label);
        sink.buf.push_static(
            "</button><div id=\"kxed-passkey-login-error\" class=\"kxed-passkey-error\" role=\"alert\" hidden></div></div>",
        );
    })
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

fn register_card(accounts: &FlyAccounts, words: &Words, csrf: &str) -> RenderedFragment {
    let heading = words.t("fly-passkeys-register-heading");
    let unsupported = words.t_or(
        "fly-passkeys-unsupported",
        "当前浏览器不支持通行密钥，或页面未使用 HTTPS 访问。请换用现代浏览器并通过 HTTPS 打开后重试。",
        "Passkeys require HTTPS and a browser that supports WebAuthn.",
    );
    let name_label = words.t("fly-passkeys-name-label");
    let name_placeholder = words.t("fly-passkeys-name-placeholder");
    let hint = words.t("fly-passkeys-register-hint");
    let start_url = accounts.path("passkeys/register/start");
    let finish_url = accounts.path("passkeys/register/finish");
    let register_button = words.t("fly-passkeys-register-button");
    RenderedFragment::render(|sink| {
        sink.buf
            .push_static("<div class=\"kxed-passkey-register\"><h2>");
        sink.buf.push_escaped(&heading);
        sink.buf.push_static(
            "</h2><p class=\"kxed-account-note\" data-kxed-passkey-unsupported-fallback=\"true\" hidden>",
        );
        sink.buf.push_escaped(&unsupported);
        sink.buf.push_static(
            "</p><div class=\"kxed-field\"><label for=\"kxed-passkey-name\" class=\"kxed-label\">",
        );
        sink.buf.push_escaped(&name_label);
        sink.buf.push_static(
            "</label><input id=\"kxed-passkey-name\" type=\"text\" name=\"name\" maxlength=\"64\" autocomplete=\"off\" data-1p-ignore=\"true\" placeholder=\"",
        );
        sink.buf.push_attr_escaped(&name_placeholder);
        sink.buf
            .push_static("\" class=\"kxed-input\"><p class=\"kxed-field-hint\">");
        sink.buf.push_escaped(&hint);
        sink.buf.push_static(
            "</p></div><div class=\"kxed-actions\"><button type=\"button\" class=\"kxed-button kxed-color-primary\" data-kxed-passkey-register=\"\" data-kxed-passkey-start=\"",
        );
        sink.buf.push_attr_escaped(&start_url);
        sink.buf.push_static("\" data-kxed-passkey-finish=\"");
        sink.buf.push_attr_escaped(&finish_url);
        sink.buf.push_static("\" data-kxed-passkey-csrf=\"");
        sink.buf.push_attr_escaped(csrf);
        sink.buf.push_static(
            "\" data-kxed-passkey-name-input=\"#kxed-passkey-name\" data-kxed-passkey-error-target=\"#kxed-passkey-register-error\">",
        );
        sink.buf.push_escaped(&register_button);
        sink.buf.push_static(
            "</button></div><div id=\"kxed-passkey-register-error\" class=\"kxed-passkey-error\" role=\"alert\" hidden></div></div>",
        );
    })
}
