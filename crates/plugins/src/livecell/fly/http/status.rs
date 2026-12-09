//! 账户页的状态呈现。表单仍可重新提交时，服务端结论以 `Alert` 贴在表单上方；回不到表单的终局失败由 `StatusView` 换成 `ResultView`，并给出恢复入口。

use super::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{AccountError, AccountNavItem, AccountPage};
use kxed_livecell::sdui::{
    Alert, Color, Link, ResultStatus, ResultView, Schema, StatusView, ViewState,
};
use kxed_livecell::{AssetSource, Html, MessageArg, Style};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

/// 带服务端结论的表单页。文案只取 `AccountError` 的公开描述，不区分账户是否存在。
pub(super) fn page(words: &Words, title: &str, error: Option<AccountError>) -> AccountPage {
    with_error(blank(words, title), words, error)
}

pub(super) fn notice_page(words: &Words, title: &str, notice: &str) -> AccountPage {
    with_notice(blank(words, title), words, notice)
}

pub(super) fn blank(words: &Words, title: &str) -> AccountPage {
    words.page(words.t(title))
}

pub(super) fn with_error(
    page: AccountPage,
    words: &Words,
    error: Option<AccountError>,
) -> AccountPage {
    match error {
        Some(error) => with(page, alert(words, error)),
        None => page,
    }
}

pub(super) fn with_notice(page: AccountPage, words: &Words, notice: &str) -> AccountPage {
    with(page, Alert::success(words.t(notice)).render())
}

/// 模拟期间账户页同样带 Panel 页首的横幅：模拟成功后落在这里，操作者要一眼看出正以谁的身份操作并能退出。
pub(super) fn impersonating(
    page: AccountPage,
    words: &Words,
    user: &str,
    stop: String,
) -> AccountPage {
    let title = words.t_with(
        "fly-panel-impersonating",
        &[("user", MessageArg::from(user.to_owned()))],
    );
    let exit = Link::make(words.t("fly-account-stop-impersonating-title"), stop)
        .external()
        .button();
    with(
        page,
        Alert::warning(title).banner().actions([exit]).render(),
    )
}

fn alert(words: &Words, error: AccountError) -> Html {
    let message = words.error(error);
    match error {
        AccountError::RateLimited => Alert::warning(message),
        _ => Alert::error(message),
    }
    .render()
}

/// 终局失败的结论种类：无权与表单过期是 403，账户不存在与不是成员是 404，限流是等待后重试的警告，其余是错误结论。
pub(super) fn result_of(error: AccountError) -> ResultStatus {
    match error {
        AccountError::Denied | AccountError::CsrfRejected => ResultStatus::Forbidden,
        AccountError::NotFound | AccountError::NotMember => ResultStatus::NotFound,
        AccountError::RateLimited => ResultStatus::Warning,
        _ => ResultStatus::Error,
    }
}

/// 终局失败的结论页正文。`recovery` 是恢复入口的地址与文案 key。
pub(super) fn failure(
    words: &Words,
    message: String,
    status: ResultStatus,
    recovery: Option<(String, &'static str)>,
) -> Html {
    let result = ResultView::make(status).title(message.clone());
    let result = match recovery {
        Some((href, label)) => result.extra(
            Schema::new().component(
                Link::make(words.t(label), href)
                    .button()
                    .color(Color::Primary),
            ),
        ),
        None => result.subtitle(words.t("fly-account-go-back")),
    };
    match status {
        ResultStatus::Forbidden => StatusView::make(ViewState::Forbidden).forbidden(result),
        ResultStatus::NotFound => StatusView::make(ViewState::NotFound).not_found(result),
        _ => StatusView::make(ViewState::Error(message)).error(result),
    }
    .render()
}

/// 账户中心各工作区页面共用的左侧导航：统一展示账户锚点（个人资料 / 密码 / 两步验证）与独立子页（登录设备 / API 令牌），消除重复项并高亮当前页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AccountSection {
    Profile,
    Sessions,
    Tokens,
}

pub(super) fn account_nav(
    accounts: &FlyAccounts,
    words: &Words,
    active: AccountSection,
    return_to: Option<&str>,
    supports_password: bool,
) -> Vec<AccountNavItem> {
    let t = |key: &str| words.t(key);
    let suffix = match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "?return_to={}",
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => String::new(),
    };
    let profile_base = format!("{}{suffix}", accounts.path("profile"));
    let anchor = |index: usize| {
        if active == AccountSection::Profile {
            format!("#kxed-account-card-{index}")
        } else {
            format!("{profile_base}#kxed-account-card-{index}")
        }
    };
    let mut items = vec![AccountNavItem::new(t("fly-account-profile"), anchor(0))
        .current(active == AccountSection::Profile)];
    let mut card_index = 1;
    if supports_password && !accounts.uses_external_login() {
        items.push(AccountNavItem::new(
            t("fly-account-password"),
            anchor(card_index),
        ));
        card_index += 1;
    }
    if supports_password {
        items.push(AccountNavItem::new(
            t("fly-account-two-factor"),
            anchor(card_index),
        ));
    }
    let sessions_href = format!("{}{suffix}", accounts.path("sessions"));
    items.push(
        AccountNavItem::new(t("fly-sessions-title"), sessions_href)
            .divider_before()
            .current(active == AccountSection::Sessions),
    );
    if accounts.api_tokens_enabled() {
        let tokens_href = format!("{}{suffix}", accounts.path("tokens"));
        items.push(
            AccountNavItem::new(t("fly-api-tokens-title"), tokens_href)
                .current(active == AccountSection::Tokens),
        );
    }
    items
}

/// `AccountPage` 只内联自身样式，子块携带的反馈、展示与下拉样式要显式挂进页首。
pub(super) fn attach_styles(mut page: AccountPage, block: &Html) -> AccountPage {
    for (file, logical_path) in [
        ("feedback.css", "assets/feedback.css"),
        ("display.css", "assets/display.css"),
        ("data-display.css", "assets/data-display.css"),
        ("motion.css", "assets/motion.css"),
        ("collections.css", "assets/collections.css"),
        ("pickers.css", "assets/pickers.css"),
        ("select-dropdown.css", "assets/select-dropdown.css"),
    ] {
        if let Some(css) = block.assets().file(file) {
            page = page.style(Style {
                source: AssetSource::File {
                    logical_path,
                    content: css,
                },
            });
        }
    }
    page
}

/// `AccountPage` 只内联自身样式，子块携带的反馈与展示样式要显式挂进页首。
pub(super) fn with(page: AccountPage, block: Html) -> AccountPage {
    attach_styles(page, &block).child(block)
}

#[cfg(test)]
mod tests {
    use super::super::{Failure, Words};
    use axum::http::{header::RETRY_AFTER, StatusCode};
    use kxed_livecell::fly::account::AccountError;

    #[test]
    fn only_transient_account_failures_carry_retry_after() {
        for (error, expected) in [
            (AccountError::RateLimited, Some("30")),
            (AccountError::Unavailable, Some("1")),
            (AccountError::Denied, None),
            (AccountError::InvalidCredentials, None),
        ] {
            let response = Failure(error).page(&Words::english(), None);
            let header = response.headers().get(RETRY_AFTER);
            assert_eq!(header.map(|value| value.to_str().unwrap()), expected);
        }
    }

    #[test]
    fn account_pages_tell_apart_denied_missing_and_expired() {
        for (error, expected) in [
            (AccountError::InvalidCredentials, StatusCode::UNAUTHORIZED),
            (AccountError::SignedOut, StatusCode::UNAUTHORIZED),
            (AccountError::ChallengeInvalid, StatusCode::UNAUTHORIZED),
            (AccountError::Denied, StatusCode::FORBIDDEN),
            (AccountError::CsrfRejected, StatusCode::FORBIDDEN),
            (AccountError::NotFound, StatusCode::NOT_FOUND),
            (AccountError::NotMember, StatusCode::NOT_FOUND),
            (AccountError::LastManager, StatusCode::CONFLICT),
        ] {
            let response = Failure(error).page(&Words::english(), None);
            assert_eq!(response.status(), expected, "{error:?}");
        }
    }
}
