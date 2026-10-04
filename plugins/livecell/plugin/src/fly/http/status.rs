//! 账户页的状态呈现。表单仍可重新提交时，服务端结论以 `Alert` 贴在表单上方；
//! 回不到表单的终局失败由 `StatusView` 换成 `ResultView`，并给出恢复入口。

use kxed_livecell::{AssetSource, Html, Style};
use kxed_livecell_fly::account::{AccountError, AccountPage};
use kxed_livecell_sdui::{
    Alert, Color, Link, ResultStatus, ResultView, Schema, StatusView, ViewState,
};

/// 带服务端结论的表单页。文案只取 `AccountError` 的公开描述，不区分账户是否存在。
pub(super) fn page(title: &str, error: Option<AccountError>) -> AccountPage {
    let page = AccountPage::new(title);
    match error {
        Some(error) => with(page, alert(error)),
        None => page,
    }
}

pub(super) fn notice_page(title: &str, notice: String) -> AccountPage {
    with(AccountPage::new(title), Alert::success(notice).render())
}

fn alert(error: AccountError) -> Html {
    let message = error.to_string();
    match error {
        AccountError::RateLimited => Alert::warning(message),
        _ => Alert::error(message),
    }
    .render()
}

/// 终局失败：无权是 403，限流是等待后重试的警告，其余是错误结论。
pub(super) fn failure(error: AccountError, recovery: Option<(String, &'static str)>) -> Html {
    let message = error.to_string();
    let status = match error {
        AccountError::Denied => ResultStatus::Forbidden,
        AccountError::RateLimited => ResultStatus::Warning,
        _ => ResultStatus::Error,
    };
    let result = ResultView::make(status).title(message.clone());
    let result = match recovery {
        Some((href, label)) => {
            result.extra(Schema::new().component(Link::make(label, href).color(Color::Primary)))
        }
        None => result.subtitle("Return to the previous page and try again."),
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
