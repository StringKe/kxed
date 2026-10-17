//! 账户页的状态呈现。表单仍可重新提交时，服务端结论以 `Alert` 贴在表单上方；
//! 回不到表单的终局失败由 `StatusView` 换成 `ResultView`，并给出恢复入口。

use super::words::Words;
use kxed_livecell::{AssetSource, Html, Style};
use kxed_livecell_fly::account::{AccountError, AccountPage};
use kxed_livecell_sdui::{
    Alert, Color, Link, ResultStatus, ResultView, Schema, StatusView, ViewState,
};

/// 带服务端结论的表单页。文案只取 `AccountError` 的公开描述，不区分账户是否存在。
pub(super) fn page(words: &Words, title: &str, error: Option<AccountError>) -> AccountPage {
    let page = AccountPage::new(words.t(title)).lang(words.locale().to_string());
    match error {
        Some(error) => with(page, alert(words, error)),
        None => page,
    }
}

pub(super) fn notice_page(words: &Words, title: &str, notice: &str) -> AccountPage {
    let page = AccountPage::new(words.t(title)).lang(words.locale().to_string());
    with(page, Alert::success(words.t(notice)).render())
}

fn alert(words: &Words, error: AccountError) -> Html {
    let message = words.error(error);
    match error {
        AccountError::RateLimited => Alert::warning(message),
        _ => Alert::error(message),
    }
    .render()
}

/// 终局失败：无权是 403，限流是等待后重试的警告，其余是错误结论。`recovery` 是恢复入口的地址与文案 key。
pub(super) fn failure(
    words: &Words,
    error: AccountError,
    recovery: Option<(String, &'static str)>,
) -> Html {
    let message = words.error(error);
    let status = match error {
        AccountError::Denied => ResultStatus::Forbidden,
        AccountError::RateLimited => ResultStatus::Warning,
        _ => ResultStatus::Error,
    };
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
        _ => StatusView::make(ViewState::Error(message)).error(result),
    }
    .render()
}

/// `AccountPage` 只内联自身样式，子块携带的反馈样式要显式挂进页首。
pub(super) fn with(page: AccountPage, block: Html) -> AccountPage {
    let css = block.assets().file("feedback.css");
    let page = page.child(block);
    match css {
        Some(css) => page.style(Style {
            source: AssetSource::File {
                logical_path: "assets/feedback.css",
                content: css,
            },
        }),
        None => page,
    }
}
