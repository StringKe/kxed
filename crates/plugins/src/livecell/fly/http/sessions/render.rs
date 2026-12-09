use super::list::session_list;
use super::PageView;
use crate::auth::AuthSessionInfo;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::elements::{HtmlA, HtmlDiv, HtmlH2, HtmlP, ToHtml};
use kxed_livecell::fly::account::{AccountPage, AccountProfile};
use kxed_livecell::sdui::Alert;
use kxed_livecell::{AssetSource, Assets, Html as Content, Style, Viewer};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

pub(in crate::livecell::fly::http) fn profile_card(
    accounts: &FlyAccounts,
    words: &Words,
    return_to: Option<&str>,
) -> Content {
    let t = |key: &str| words.t(key);
    let href = sessions_url(accounts, return_to);
    HtmlDiv::new()
        .class("kxed-account-form")
        .child(HtmlH2::new().child(Content::text(&t("fly-sessions-title"))))
        .child(
            HtmlP::new()
                .class("kxed-account-note")
                .child(Content::text(&t("fly-sessions-profile-note"))),
        )
        .child(
            HtmlDiv::new().class("kxed-account-actions").child(
                HtmlA::new()
                    .class("kxed-button kxed-color-default")
                    .href(href)
                    .child(Content::text(&t("fly-sessions-manage"))),
            ),
        )
        .to_html()
}

pub(super) fn sessions_url(accounts: &FlyAccounts, return_to: Option<&str>) -> String {
    let base = accounts.path("sessions");
    match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "{base}?return_to={}",
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => base,
    }
}

pub(super) fn build_page(
    accounts: &FlyAccounts,
    words: &Words,
    viewer: &Viewer,
    profile: &AccountProfile,
    sessions: &[AuthSessionInfo],
    csrf: &str,
    view: &PageView<'_>,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let mut page =
        status::blank(words, "fly-sessions-title").subheading(t("fly-sessions-subheading"));
    if let Ok(installed) = accounts.installed() {
        for tag in &installed.layout_head {
            page = page.head(tag.clone());
        }
    }
    let livecell_assets = Assets::livecell();
    for (file, logical_path) in [
        ("motion.css", "assets/motion.css"),
        ("collections.css", "assets/collections.css"),
    ] {
        if let Some(css) = livecell_assets.file(file) {
            page = page.style(Style {
                source: AssetSource::File {
                    logical_path,
                    content: css,
                },
            });
        }
    }
    if viewer.impersonator().is_some() {
        let name = match profile.display_name.trim() {
            "" => profile.identifier(),
            _ => &profile.display_name,
        };
        page = status::impersonating(page, words, name, accounts.path("stop-impersonating"));
    }
    if let Some(error) = view.error {
        page = status::with(page, Alert::error(t(error.message_key())).render());
    } else if let Some(notice) = view.notice {
        page = status::with_notice(page, words, notice);
    }
    let list_html = session_list(
        accounts,
        words,
        sessions,
        view.current_session_id,
        csrf,
        view.return_to,
    );
    page = status::attach_styles(page, &list_html);
    page = page
        .user(&profile.display_name, profile.identifier())
        .card(t("fly-sessions-list-heading"), list_html);
    let back_href = match view.return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "{}?return_to={}",
            accounts.path("profile"),
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => accounts.path("profile"),
    };
    let supports_password = accounts
        .service()
        .map(|service| service.supports_password())
        .unwrap_or(true);
    let nav = status::account_nav(
        accounts,
        words,
        status::AccountSection::Sessions,
        view.return_to,
        supports_password,
    );
    page.nav(nav)
        .workspace(back_href, t("fly-sessions-back-to-account"))
}
