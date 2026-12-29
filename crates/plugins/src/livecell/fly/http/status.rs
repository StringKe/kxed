//! 账户页的状态呈现。表单仍可重新提交时，服务端结论以 `Alert` 贴在表单上方；回不到表单的终局失败由 `StatusView` 换成 `ResultView`，并给出恢复入口。

use super::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{AccountError, AccountPage};
use kxed_livecell::sdui::panel::SubNavigation;
use kxed_livecell::sdui::{
    Alert, Color, Link, NavigationItem, ResultStatus, ResultView, Schema, StatusView, ViewState,
    render_with_assets,
};
use kxed_livecell::{RenderSink, RenderSsr};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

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

/// 账户子页预渲染片段：同时保留 HTML 与渲染期上浮资产，可直接传给 `AccountPage` / `Layout::static_document`。
#[derive(Clone, Debug, Default)]
pub(in crate::livecell::fly) struct RenderedFragment {
    pub html: String,
    pub assets: kxed_view::Assets,
}

impl RenderedFragment {
    pub(in crate::livecell::fly) fn render(view: impl RenderSsr) -> Self {
        Self::capture(|sink| sink.render(view))
    }

    pub(in crate::livecell::fly::http) fn capture(f: impl FnOnce(&mut RenderSink<'_>)) -> Self {
        let (html, assets) = render_with_assets(f);
        Self { html, assets }
    }

    #[cfg(test)]
    pub(in crate::livecell::fly::http) fn as_str(&self) -> &str {
        &self.html
    }

    #[allow(dead_code)]
    pub(in crate::livecell::fly::http) fn into_string(self) -> String {
        self.html
    }
}

impl RenderSsr for RenderedFragment {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw(&self.html);
        for asset in self.assets.items() {
            sink.assets.push(asset.clone());
        }
    }
}

pub(super) fn with_notice(page: AccountPage, words: &Words, notice: &str) -> AccountPage {
    with(page, Alert::success(words.t(notice)))
}

fn alert(words: &Words, error: AccountError) -> Alert {
    let message = words.error(error);
    match error {
        AccountError::RateLimited => Alert::warning(message),
        _ => Alert::error(message),
    }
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
) -> StatusView {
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
}

/// 账户中心各工作区页面共用的标准 SDUI `SubNavigation`：统一在宿主 `PanelLayout` 中切换个人资料、登录设备与 API 令牌。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AccountSection {
    Profile,
    Sessions,
    Passkeys,
    Tokens,
}

impl AccountSection {
    fn key(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Sessions => "sessions",
            Self::Passkeys => "passkeys",
            Self::Tokens => "tokens",
        }
    }
}

pub(super) fn account_sub_navigation(
    accounts: &FlyAccounts,
    words: &Words,
    active: AccountSection,
    return_to: Option<&str>,
) -> SubNavigation {
    let t = |key: &str| words.t(key);
    let suffix = match return_to.and_then(|path| accounts.return_path(path)) {
        Some(path) => format!(
            "?return_to={}",
            utf8_percent_encode(&path, NON_ALPHANUMERIC)
        ),
        None => String::new(),
    };
    let make_item = |label: String, action: &'static str| {
        let href = format!("{}{suffix}", accounts.path(action));
        NavigationItem::make(label, href).active_with(move |current| current == action)
    };
    let mut nav = SubNavigation::make(active.key())
        .label(t("fly-account-center-title"))
        .item(make_item(t("fly-account-profile"), "profile"))
        .item(make_item(t("fly-sessions-title"), "sessions"));
    if accounts.is_passkeys_enabled() {
        nav = nav.item(make_item(t("fly-passkeys-title"), "passkeys"));
    }
    if accounts.api_tokens_enabled() || accounts.tokens_forwarded_to_hub() {
        nav = nav.item(make_item(t("fly-api-tokens-title"), "tokens"));
    }
    nav
}

/// 将 SDUI 组件块追加到账户页正文：组件自身声明的样式由 `Layout::static_document` 自动收集，无需手工逐个内联。
pub(super) fn with(
    page: AccountPage,
    block: impl RenderSsr + Send + Sync + 'static,
) -> AccountPage {
    page.child(block)
}

#[cfg(test)]
mod tests {
    use super::super::{Failure, Words};
    use kxed_core::http::{StatusCode, header::RETRY_AFTER};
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
            (AccountError::ProtectedAccount, StatusCode::CONFLICT),
        ] {
            let response = Failure(error).page(&Words::english(), None);
            assert_eq!(response.status(), expected, "{error:?}");
        }
    }
}
