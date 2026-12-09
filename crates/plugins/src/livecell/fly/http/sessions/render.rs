use super::list::session_list;
use super::PageView;
use crate::auth::AuthSessionInfo;
use crate::livecell::fly::http::status;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{AccountPage, AccountProfile};
use kxed_livecell::sdui::Alert;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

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
    profile: &AccountProfile,
    sessions: &[AuthSessionInfo],
    csrf: &str,
    view: &PageView<'_>,
) -> AccountPage {
    let t = |key: &str| words.t(key);
    let mut page =
        status::blank(words, "fly-sessions-title").subheading(t("fly-sessions-subheading"));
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
    page.user(&profile.display_name, profile.identifier())
        .card(t("fly-sessions-list-heading"), list_html)
}
