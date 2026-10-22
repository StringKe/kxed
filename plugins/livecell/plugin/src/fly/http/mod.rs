mod actions;
pub(crate) mod forms;
mod impersonate;
mod pages;
mod profile;
mod source;
mod status;
mod switch;
mod words;

use super::{session, FlyAccounts};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::Method,
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use kxed_core::command::RouteInfo;
use kxed_livecell_fly::account::AccountError;
use kxed_plugin_session::Session;
use std::sync::Arc;
use words::Words;

/// 未登录用户必须能打开的账户页面。
const ENTRY_PAGES: [&str; 2] = ["login", "challenge"];

const SESSION_ACTIONS: [&str; 7] = [
    "logout",
    "profile",
    "password",
    "tenant",
    "totp-start",
    "totp-confirm",
    "totp-disable",
];

/// `with_registration` 打开的自助注册页，同样匿名可达。
const REGISTER: &str = "register";

/// 模拟登录与退出模拟，GET 是确认页，POST 才换 cookie 上的登录。
const IMPERSONATION: [&str; 2] = ["impersonate", "stop-impersonating"];

/// 账户路由的唯一清单：路由表与匿名登记都从这里取，按精确路径登记，账户路由之下与前缀下应用自己挂的路由不随之放开。
pub(super) fn routes(accounts: &FlyAccounts) -> impl Iterator<Item = &'static str> {
    entry_pages(accounts)
        .chain(SESSION_ACTIONS)
        .chain(IMPERSONATION)
}

fn entry_pages(accounts: &FlyAccounts) -> impl Iterator<Item = &'static str> {
    let register = accounts.signup_open().then_some(REGISTER);
    ENTRY_PAGES.into_iter().chain(register)
}

/// 登录后才有意义、带 GET 页面的账户路由；`logout` 与 `tenant` 的 GET 是 Panel 顶栏菜单链到的确认页。
const SESSION_PAGES: [&str; 3] = ["profile", "logout", "tenant"];

/// `routes` 命令列出的账户路由，方法与 [`router`] 挂载的一致：页面 GET 加表单 POST，其余动作只有 POST。
pub(super) fn route_table(accounts: &FlyAccounts) -> Vec<RouteInfo> {
    let pages = entry_pages(accounts)
        .chain(SESSION_PAGES)
        .chain(IMPERSONATION);
    let actions = SESSION_ACTIONS
        .into_iter()
        .filter(|action| !SESSION_PAGES.contains(action));
    pages
        .map(|page| RouteInfo::http([Method::GET, Method::POST], accounts.path(page)))
        .chain(actions.map(|action| RouteInfo::http([Method::POST], accounts.path(action))))
        .collect()
}

pub(super) fn router(accounts: Arc<FlyAccounts>, limit: usize) -> Router {
    let mut router = Router::new()
        .route(
            &accounts.path("login"),
            get(pages::login).post(actions::login),
        )
        .route(
            &accounts.path("challenge"),
            get(pages::challenge).post(actions::challenge),
        )
        .route(&accounts.path("profile"), get(pages::profile))
        .route(&accounts.path("logout"), get(pages::logout))
        .route(&accounts.path("tenant"), get(switch::confirm))
        .route(
            &accounts.path("impersonate"),
            get(impersonate::confirm).post(impersonate::submit),
        )
        .route(
            &accounts.path("stop-impersonating"),
            get(impersonate::confirm_stop).post(impersonate::stop),
        );
    #[cfg(feature = "fly-seaorm")]
    if accounts.signup_open() {
        let page = get(actions::register::page).post(actions::register::submit);
        router = router.route(&accounts.path(REGISTER), page);
    }
    for action in SESSION_ACTIONS {
        router = router.route(
            &accounts.path(action),
            axum::routing::post(
                move |State(accounts): State<Arc<FlyAccounts>>,
                      words: Words,
                      session: Session,
                      forms::PostedForm(fields): forms::PostedForm| async move {
                    actions::account_action(accounts, words, session, fields, action).await
                },
            ),
        );
    }
    router
        .layer(axum::middleware::from_fn_with_state(
            accounts.clone(),
            recover,
        ))
        .layer(DefaultBodyLimit::max(limit))
        .with_state(accounts)
}

pub(super) struct Failure(AccountError);

impl From<AccountError> for Failure {
    fn from(value: AccountError) -> Self {
        Self(value)
    }
}

impl From<kxed_plugin_auth::AuthError> for Failure {
    fn from(error: kxed_plugin_auth::AuthError) -> Self {
        Self(session::auth_error(error))
    }
}

impl From<kxed_plugin_session::SessionError> for Failure {
    fn from(_: kxed_plugin_session::SessionError) -> Self {
        Self(AccountError::Unavailable)
    }
}

impl Failure {
    fn status(&self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self.0 {
            AccountError::InvalidCredentials
            | AccountError::SignedOut
            | AccountError::ChallengeInvalid => StatusCode::UNAUTHORIZED,
            AccountError::Denied | AccountError::CsrfRejected => StatusCode::FORBIDDEN,
            AccountError::NotFound | AccountError::NotMember => StatusCode::NOT_FOUND,
            AccountError::Conflict
            | AccountError::UsernameTaken
            | AccountError::Referenced
            | AccountError::LastManager => StatusCode::CONFLICT,
            AccountError::PasswordRejected | AccountError::InvalidName => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            AccountError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            AccountError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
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

impl Failure {
    /// `recovery` 是恢复入口的地址与文案 key。
    fn page(&self, words: &Words, recovery: Option<(String, &'static str)>) -> Response {
        let message = words.error(self.0);
        let block = status::failure(words, message, status::result_of(self.0), recovery);
        let mut response = failure_page(words, block);
        self.apply(&mut response);
        response
    }

    /// 结论页与表单页共用：状态码与 Retry-After 一起写入。限流与存储暂不可用都是暂时状态，
    /// 带 Retry-After 脚本与代理才不会立即重放；限流窗口由应用的 AccountService 决定，这里只给保守下限。
    fn apply(&self, response: &mut Response) {
        *response.status_mut() = self.status();
        let seconds = match self.0 {
            AccountError::RateLimited => RATE_LIMITED_RETRY_AFTER,
            AccountError::Unavailable => crate::forward::RETRY_AFTER,
            _ => return,
        };
        response.headers_mut().insert(
            axum::http::header::RETRY_AFTER,
            axum::http::HeaderValue::from_static(seconds),
        );
    }
}

const RATE_LIMITED_RETRY_AFTER: &str = "30";

fn failure_page(words: &Words, block: kxed_livecell::Html) -> Response {
    let title = words.t("fly-account-request-failed");
    let page = status::with(
        kxed_livecell_fly::account::AccountPage::new(title).lang(words.locale().to_string()),
        block,
    )
    .class("kxed-fly")
    .style(kxed_livecell_fly::ADMIN_STYLE);
    protected(axum::response::Html(page.document("")).into_response())
}

/// handler 里没有账户路由前缀可用：先标记，再由路由层按失败种类补上恢复入口。
#[derive(Clone, Copy)]
enum Failed {
    Account(AccountError),
    /// 提取器拒绝的表单（413、415 或 422）不是账户 service 的结论，保留原状态码与表单文案。
    Rejected(axum::http::StatusCode),
}

pub(super) fn rejected(status: axum::http::StatusCode) -> Response {
    let mut response = rejected_page(&Words::english(), status, None);
    response.extensions_mut().insert(Failed::Rejected(status));
    response
}

fn rejected_page(
    words: &Words,
    status: axum::http::StatusCode,
    recovery: Option<(String, &'static str)>,
) -> Response {
    let key = match status {
        axum::http::StatusCode::PAYLOAD_TOO_LARGE => "fly-account-form-too-large",
        _ => "fly-account-form-rejected",
    };
    let block = status::failure(
        words,
        words.t(key),
        kxed_livecell_sdui::ResultStatus::Error,
        recovery,
    );
    let mut response = failure_page(words, block);
    *response.status_mut() = status;
    response
}

async fn recover(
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
    // 凭据失效、登录已结束、挑战过期与账户行已删除只能重新登录；表单过期或无法解析时重新打开提交它的那一页；
    // 其余错误回到账户页重试，账户页在未登录时会再转到登录页。
    match failed {
        Failed::Rejected(status) => rejected_page(&words, status, Some(reload)),
        Failed::Account(error) => {
            let recovery = match error {
                AccountError::InvalidCredentials
                | AccountError::SignedOut
                | AccountError::ChallengeInvalid
                | AccountError::Denied
                | AccountError::NotFound => (accounts.path("login"), "fly-account-sign-in-again"),
                AccountError::CsrfRejected => reload,
                _ => (accounts.path("profile"), "fly-account-return"),
            };
            Failure(error).page(&words, Some(recovery))
        }
    }
}

/// 登录、两步验证与注册页各自有 GET 页面，其余动作的表单都在账户页上。
fn form_page(accounts: &FlyAccounts, path: &str) -> String {
    ["login", "challenge", REGISTER]
        .into_iter()
        .map(|page| accounts.path(page))
        .find(|page| page == path)
        .unwrap_or_else(|| accounts.path("profile"))
}

pub(super) fn protected(mut response: Response) -> Response {
    use axum::http::{header, HeaderValue};
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// 会话不再成立时认证记录可能已被撤销，分不出是退出、到期还是账户被删除，一律按登录已结束处理；
/// 用户这次没有输入凭据，不报 `InvalidCredentials`。
pub(super) async fn authenticated(
    accounts: &FlyAccounts,
    session: &Session,
) -> Result<kxed_livecell::Viewer, Failure> {
    accounts
        .current(session)
        .await?
        .ok_or(Failure(AccountError::SignedOut))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::RETRY_AFTER;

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
        use axum::http::StatusCode;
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
