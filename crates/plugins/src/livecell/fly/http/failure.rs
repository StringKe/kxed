use super::words::Words;
use super::{FlyAccounts, entry_pages, protected, session, status};
use kxed_core::http::extract::{Request, State};
use kxed_core::http::middleware::Next;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_livecell::fly::account::AccountError;
use std::sync::Arc;

const RATE_LIMITED_RETRY_AFTER: &str = "30";

pub(super) struct Failure(pub(super) AccountError);

impl From<AccountError> for Failure {
    fn from(value: AccountError) -> Self {
        Self(value)
    }
}

impl From<crate::auth::AuthError> for Failure {
    fn from(error: crate::auth::AuthError) -> Self {
        Self(session::auth_error(error))
    }
}

impl From<crate::session::SessionError> for Failure {
    fn from(_: crate::session::SessionError) -> Self {
        Self(AccountError::Unavailable)
    }
}

impl Failure {
    fn status(&self) -> kxed_core::http::StatusCode {
        use kxed_core::http::StatusCode;
        match self.0 {
            AccountError::InvalidCredentials
            | AccountError::SignedOut
            | AccountError::ChallengeInvalid => StatusCode::UNAUTHORIZED,
            AccountError::Denied | AccountError::CsrfRejected => StatusCode::FORBIDDEN,
            AccountError::NotFound | AccountError::NotMember => StatusCode::NOT_FOUND,
            AccountError::Conflict
            | AccountError::UsernameTaken
            | AccountError::Referenced
            | AccountError::LastManager
            | AccountError::ProtectedAccount => StatusCode::CONFLICT,
            AccountError::PasswordRejected | AccountError::InvalidName => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            AccountError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            AccountError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// `recovery` 是恢复入口的地址与文案 key。
    pub(super) fn page(&self, words: &Words, recovery: Option<(String, &'static str)>) -> Response {
        let message = words.error(self.0);
        let block = status::failure(words, message, status::result_of(self.0), recovery);
        let mut response = failure_page(words, block);
        self.apply(&mut response);
        response
    }

    /// 结论页与表单页共用：状态码与 Retry-After 一起写入。限流与存储暂不可用都是暂时状态，带 Retry-After 脚本与代理才不会立即重放；限流窗口由应用的 AccountService 决定，这里只给保守下限。
    pub(super) fn apply(&self, response: &mut Response) {
        *response.status_mut() = self.status();
        let seconds = match self.0 {
            AccountError::RateLimited => RATE_LIMITED_RETRY_AFTER,
            AccountError::Unavailable => crate::livecell::forward::RETRY_AFTER,
            _ => return,
        };
        response.headers_mut().insert(
            kxed_core::http::header::RETRY_AFTER,
            kxed_core::http::HeaderValue::from_static(seconds),
        );
    }
}

/// handler 里没有请求语言时先按英文出页，路由层 `recover` 再按请求语言与恢复入口重出一次。
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let mut response = self.page(&Words::english(), None);
        response.extensions_mut().insert(Failed::Account(self.0));
        response
    }
}

fn failure_page(
    words: &Words,
    block: impl kxed_livecell::RenderSsr + Send + Sync + 'static,
) -> Response {
    let title = words.t("fly-account-request-failed");
    let page = status::with(words.page(title), block);
    protected(kxed_core::http::response::Html(words.render_account_page(page, "")).into_response())
}

/// handler 里没有账户路由前缀可用：先标记，再由路由层按失败种类补上恢复入口。
#[derive(Clone, Copy)]
pub(super) enum Failed {
    Account(AccountError),
    /// 提取器拒绝的表单（413、415 或 422）不是账户 service 的结论，保留原状态码与表单文案。
    Rejected(kxed_core::http::StatusCode),
}

pub(super) fn rejected(status: kxed_core::http::StatusCode) -> Response {
    let mut response = rejected_page(&Words::english(), status, None);
    response.extensions_mut().insert(Failed::Rejected(status));
    response
}

fn rejected_page(
    words: &Words,
    status: kxed_core::http::StatusCode,
    recovery: Option<(String, &'static str)>,
) -> Response {
    let key = match status {
        kxed_core::http::StatusCode::PAYLOAD_TOO_LARGE => "fly-account-form-too-large",
        _ => "fly-account-form-rejected",
    };
    let block = status::failure(
        words,
        words.t(key),
        kxed_livecell::sdui::ResultStatus::Error,
        recovery,
    );
    let mut response = failure_page(words, block);
    *response.status_mut() = status;
    response
}

pub(super) async fn recover(
    State(accounts): State<Arc<FlyAccounts>>,
    request: Request,
    next: Next,
) -> Response {
    let words = Words::negotiate(&accounts, request.headers());
    let form = form_page(&accounts, request.uri().path());
    let response = next.run(request).await;
    let Some(failed) = response.extensions().get::<Failed>().copied() else {
        return response;
    };
    let reload = (form, "fly-account-reload");
    // 凭据失效、登录已结束、挑战过期与账户行已删除只能重新登录；表单过期或无法解析时重新打开提交它的那一页；其余错误回到账户页重试，账户页在未登录时会再转到登录页。
    match failed {
        Failed::Rejected(status) => rejected_page(&words, status, Some(reload)),
        Failed::Account(error) => {
            let recovery = match error {
                AccountError::InvalidCredentials
                | AccountError::SignedOut
                | AccountError::ChallengeInvalid
                | AccountError::Denied
                | AccountError::NotFound => (accounts.login_path(), "fly-account-sign-in-again"),
                AccountError::CsrfRejected => reload,
                _ => (accounts.path("profile"), "fly-account-return"),
            };
            Failure(error).page(&words, Some(recovery))
        }
    }
}

/// 登录、两步验证、注册、活跃会话与令牌页各自有 GET 页面，其余动作的表单都在账户页上。
fn form_page(accounts: &FlyAccounts, path: &str) -> String {
    if path == accounts.path("sessions")
        || path == accounts.path("sessions/revoke")
        || path == accounts.path("sessions/revoke-others")
    {
        return accounts.path("sessions");
    }
    if accounts.api_tokens_enabled()
        && (path == accounts.path("tokens") || path == accounts.path("tokens/revoke"))
    {
        return accounts.path("tokens");
    }
    entry_pages(accounts)
        .map(|page| accounts.path(page))
        .find(|page| page == path)
        .unwrap_or_else(|| accounts.path("profile"))
}
