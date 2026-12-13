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
        kxed_livecell::sdui::bundles::push_passkey(sink);
        sink.render(kxed_view::view! {
            <div class="kxed-passkey-login">
                <button
                    type="button"
                    class="kxed-button kxed-color-default kxed-passkey-login-btn"
                    data-kxed-passkey-login=""
                    data-kxed-passkey-conditional=""
                    data-kxed-passkey-start={start_url.as_str()}
                    data-kxed-passkey-finish={finish_url.as_str()}
                    data-kxed-passkey-csrf={csrf}
                    data-kxed-passkey-username-input=r#"input[name="username"]"#
                    data-kxed-passkey-error-target="#kxed-passkey-login-error"
                >
                    {button_label.as_str()}
                </button>
                <div
                    id="kxed-passkey-login-error"
                    class="kxed-passkey-error"
                    role="alert"
                    hidden
                ></div>
            </div>
        });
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
        kxed_livecell::sdui::bundles::push_passkey(sink);
        sink.render(kxed_view::view! {
            <div class="kxed-passkey-register">
                <h2>{heading.as_str()}</h2>
                <p
                    class="kxed-account-note"
                    data-kxed-passkey-unsupported-fallback="true"
                    hidden
                >
                    {unsupported.as_str()}
                </p>
                <div class="kxed-field">
                    <label for="kxed-passkey-name" class="kxed-label">
                        {name_label.as_str()}
                    </label>
                    <input
                        id="kxed-passkey-name"
                        type="text"
                        name="name"
                        maxlength="64"
                        autocomplete="off"
                        data-1p-ignore="true"
                        placeholder={name_placeholder.as_str()}
                        class="kxed-input"
                    >
                    <p class="kxed-field-hint">{hint.as_str()}</p>
                </div>
                <div class="kxed-actions">
                    <button
                        type="button"
                        class="kxed-button kxed-color-primary"
                        data-kxed-passkey-register=""
                        data-kxed-passkey-start={start_url.as_str()}
                        data-kxed-passkey-finish={finish_url.as_str()}
                        data-kxed-passkey-csrf={csrf}
                        data-kxed-passkey-name-input="#kxed-passkey-name"
                        data-kxed-passkey-error-target="#kxed-passkey-register-error"
                    >
                        {register_button.as_str()}
                    </button>
                </div>
                <div
                    id="kxed-passkey-register-error"
                    class="kxed-passkey-error"
                    role="alert"
                    hidden
                ></div>
            </div>
        });
    })
}
