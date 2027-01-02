mod actions;
mod failure;
pub(crate) mod forms;
mod impersonate;
pub(in crate::livecell::fly) mod launcher;
mod pages;
mod passkeys;
mod profile;
pub(in crate::livecell::fly) mod session_redirect;
mod sessions;
mod setup;
mod source;
pub(in crate::livecell::fly) mod status;
mod switch;
mod tokens;
mod words;

use super::{FlyAccounts, session};
use crate::session::Session;
#[cfg(feature = "fuzz")]
use failure::Failed;
use failure::{Failure, rejected};
use kxed_core::command::RouteInfo;
use kxed_core::http::extract::{OriginalUri, State};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{BodyLimit, Method, Router, StatusCode, get, header};
use kxed_livecell::fly::account::AccountError;
use std::sync::Arc;
use words::Words;

const PASSWORD_LOGIN: &str = "login";
const CHALLENGE: &str = "challenge";
const PASSWORD_ACTION: &str = "password";
const PASSWORD_SETUP: &str = "password/setup";
const TOTP_SETUP: &str = "totp/setup";

/// 与密码表单无关的会话内账户动作，外部登录模式同样保留。
const SESSION_ACTIONS_COMMON: [&str; 7] = [
    "logout",
    "profile",
    "tenant",
    "totp-start",
    "totp-confirm",
    "totp-disable",
    "totp/recovery-codes",
];

/// `with_registration` 打开的自助注册页，同样匿名可达。
const REGISTER: &str = "register";

/// 模拟登录与退出模拟，GET 是确认页，POST 才换 cookie 上的登录。
const IMPERSONATION: [&str; 2] = ["impersonate", "stop-impersonating"];

/// `with_api_tokens` 启用后的账户中心个人 API Token 管理与吊销路由。
const API_TOKENS: [&str; 2] = ["tokens", "tokens/revoke"];

/// 账户中心登录设备与活跃会话管理路由。
const ACTIVE_SESSIONS: [&str; 3] = ["sessions", "sessions/revoke", "sessions/revoke-others"];

/// `with_passkeys` 启用后的账户中心通行密钥管理与注册路由。
const PASSKEY_ACCOUNT_ROUTES: [&str; 4] = [
    "passkeys",
    "passkeys/register/start",
    "passkeys/register/finish",
    "passkeys/delete",
];

/// `with_passkeys` 启用后的 Passkey 登录认证路由（外部登录模式下不挂载）。
const PASSKEY_LOGIN_ROUTES: [&str; 2] = ["login/passkey/start", "login/passkey/finish"];

/// 账户路由的唯一清单：路由表与匿名登记都从这里取，按精确路径登记，账户路由之下与前缀下应用自己挂的路由不随之放开。
pub(super) fn routes(accounts: &FlyAccounts) -> impl Iterator<Item = &'static str> {
    let tokens: &[&str] = if accounts.api_tokens_enabled() {
        &API_TOKENS
    } else if accounts.is_stateless_spoke() {
        &["tokens"]
    } else {
        &[]
    };
    let tokens = tokens.iter().copied();
    let passkey_account = accounts
        .is_passkeys_enabled()
        .then_some(PASSKEY_ACCOUNT_ROUTES)
        .into_iter()
        .flatten();
    let passkey_login = (accounts.is_passkeys_enabled() && !accounts.uses_external_login())
        .then_some(PASSKEY_LOGIN_ROUTES)
        .into_iter()
        .flatten();
    let password_setup = (!accounts.uses_external_login()).then_some(PASSWORD_SETUP);
    entry_pages(accounts)
        .chain(session_actions(accounts))
        .chain(password_setup)
        .chain(std::iter::once(TOTP_SETUP))
        .chain(IMPERSONATION)
        .chain(ACTIVE_SESSIONS)
        .chain(tokens)
        .chain(passkey_account)
        .chain(passkey_login)
}

fn entry_pages(accounts: &FlyAccounts) -> impl Iterator<Item = &'static str> {
    let login = (!accounts.uses_external_login()).then_some(PASSWORD_LOGIN);
    let register = (!accounts.uses_external_login() && accounts.signup_open()).then_some(REGISTER);
    login
        .into_iter()
        .chain(std::iter::once(CHALLENGE))
        .chain(register)
}

fn session_actions(accounts: &FlyAccounts) -> impl Iterator<Item = &'static str> {
    let password = (!accounts.uses_external_login()).then_some(PASSWORD_ACTION);
    SESSION_ACTIONS_COMMON.into_iter().chain(password)
}

/// 登录后才有意义、带 GET 页面的账户路由；`logout` 与 `tenant` 的 GET 是 Panel 顶栏菜单链到的确认页。
const SESSION_PAGES: [&str; 3] = ["profile", "logout", "tenant"];

/// `routes` 命令列出的账户路由，方法与 [`router`] 挂载的一致：页面 GET 加表单 POST，其余动作只有 POST。
pub(super) fn route_table(accounts: &FlyAccounts) -> Vec<RouteInfo> {
    let token_page = accounts.api_tokens_enabled().then_some("tokens");
    let spoke_token_redirect =
        (!accounts.api_tokens_enabled() && accounts.is_stateless_spoke()).then_some("tokens");
    let token_revoke = accounts.api_tokens_enabled().then_some("tokens/revoke");
    let passkey_page = accounts.is_passkeys_enabled().then_some("passkeys");
    let passkey_actions = accounts
        .is_passkeys_enabled()
        .then_some([
            "passkeys/register/start",
            "passkeys/register/finish",
            "passkeys/delete",
        ])
        .into_iter()
        .flatten();
    let passkey_login = (accounts.is_passkeys_enabled() && !accounts.uses_external_login())
        .then_some(PASSKEY_LOGIN_ROUTES)
        .into_iter()
        .flatten();
    let password_setup = (!accounts.uses_external_login()).then_some(PASSWORD_SETUP);
    let pages = entry_pages(accounts)
        .chain(SESSION_PAGES)
        .chain(password_setup)
        .chain(std::iter::once(TOTP_SETUP))
        .chain(IMPERSONATION)
        .chain(token_page);
    let actions = session_actions(accounts)
        .filter(|action| !SESSION_PAGES.contains(action))
        .chain(["sessions/revoke", "sessions/revoke-others"])
        .chain(token_revoke)
        .chain(passkey_actions)
        .chain(passkey_login);
    std::iter::once(RouteInfo::http([Method::GET], accounts.base().to_owned()))
        .chain(pages.map(|page| RouteInfo::http([Method::GET, Method::POST], accounts.path(page))))
        .chain(std::iter::once(RouteInfo::http(
            [Method::GET],
            accounts.path("sessions"),
        )))
        .chain(spoke_token_redirect.map(|page| RouteInfo::http([Method::GET], accounts.path(page))))
        .chain(passkey_page.map(|page| RouteInfo::http([Method::GET], accounts.path(page))))
        .chain(actions.map(|action| RouteInfo::http([Method::POST], accounts.path(action))))
        .collect()
}

/// `GET {prefix}`（含尾部斜杠 `{prefix}/`）302 重定向至 `{prefix}/profile`，并透传原查询串（如 `?return_to=...`）。
async fn redirect_root(
    State(accounts): State<Arc<FlyAccounts>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let profile = accounts.path("profile");
    let target = match uri.query() {
        Some(query) if !query.is_empty() => format!("{profile}?{query}"),
        _ => profile,
    };
    protected((StatusCode::FOUND, [(header::LOCATION, target)]).into_response())
}

pub(super) fn router(accounts: Arc<FlyAccounts>, limit: usize) -> Router {
    let mut router = Router::new()
        .route(accounts.base(), get(redirect_root))
        .route(
            &accounts.path(CHALLENGE),
            get(pages::challenge).post(actions::challenge),
        )
        .route(&accounts.path("profile"), get(pages::profile))
        .route(
            &accounts.path(TOTP_SETUP),
            get(setup::totp_page).post(setup::totp_submit),
        )
        .route(&accounts.path("logout"), get(pages::logout))
        .route(&accounts.path("tenant"), get(switch::confirm))
        .route(
            &accounts.path("impersonate"),
            get(impersonate::confirm).post(impersonate::submit),
        )
        .route(
            &accounts.path("stop-impersonating"),
            get(impersonate::confirm_stop).post(impersonate::stop),
        )
        .route(&accounts.path("sessions"), get(sessions::page))
        .route(
            &accounts.path("sessions/revoke"),
            kxed_core::http::router::post(sessions::revoke),
        )
        .route(
            &accounts.path("sessions/revoke-others"),
            kxed_core::http::router::post(sessions::revoke_others),
        );
    if !accounts.uses_external_login() {
        router = router
            .route(
                &accounts.path(PASSWORD_LOGIN),
                get(pages::login).post(actions::login),
            )
            .route(
                &accounts.path(PASSWORD_SETUP),
                get(setup::password_page).post(setup::password_submit),
            );
        if accounts.signup_open() {
            let page = get(actions::register::page).post(actions::register::submit);
            router = router.route(&accounts.path(REGISTER), page);
        }
    }
    if accounts.api_tokens_enabled() {
        router = router
            .route(
                &accounts.path("tokens"),
                get(tokens::page).post(tokens::issue),
            )
            .route(
                &accounts.path("tokens/revoke"),
                kxed_core::http::router::post(tokens::revoke),
            );
    } else if accounts.is_stateless_spoke() {
        router = router.route(&accounts.path("tokens"), get(tokens::page));
    }
    if accounts.is_passkeys_enabled() {
        router = router
            .route(&accounts.path("passkeys"), get(passkeys::page))
            .route(
                &accounts.path("passkeys/register/start"),
                kxed_core::http::router::post(passkeys::register_start),
            )
            .route(
                &accounts.path("passkeys/register/finish"),
                kxed_core::http::router::post(passkeys::register_finish),
            )
            .route(
                &accounts.path("passkeys/delete"),
                kxed_core::http::router::post(passkeys::delete),
            );
        if !accounts.uses_external_login() {
            router = router
                .route(
                    &accounts.path("login/passkey/start"),
                    kxed_core::http::router::post(passkeys::login_start),
                )
                .route(
                    &accounts.path("login/passkey/finish"),
                    kxed_core::http::router::post(passkeys::login_finish),
                );
        }
    }
    for action in session_actions(&accounts) {
        router = router.route(
            &accounts.path(action),
            kxed_core::http::router::post(
                move |State(accounts): State<Arc<FlyAccounts>>,
                      words: Words,
                      session: Session,
                      headers: kxed_core::http::HeaderMap,
                      scheme: Option<
                    kxed_core::http::extract::Extension<kxed_core::RequestScheme>,
                >,
                      forms::PostedForm(fields): forms::PostedForm| async move {
                    let scheme = scheme.map(|ext| ext.0);
                    Box::pin(actions::account_action(
                        accounts,
                        words,
                        session,
                        (headers, scheme),
                        fields,
                        action,
                    ))
                    .await
                },
            ),
        );
    }
    router = crate::livecell::http::slash::canonical(router, accounts.base());
    for page in routes(&accounts) {
        router = crate::livecell::http::slash::canonical(router, &accounts.path(page));
    }
    router
        .layer(kxed_core::http::middleware::from_fn_with_state(
            accounts.clone(),
            failure::recover,
        ))
        .layer(kxed_core::http::middleware::map_request(
            move |mut req: kxed_core::http::Request| async move {
                req.extensions_mut().insert(BodyLimit(limit));
                req
            },
        ))
        .with_state(accounts)
}

pub(super) fn protected(mut response: Response) -> Response {
    use kxed_core::http::{HeaderValue, header};
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// 会话不再成立时认证记录可能已被撤销，分不出是退出、到期还是账户被删除，一律按登录已结束处理；用户这次没有输入凭据，不报 `InvalidCredentials`。
async fn authenticated(
    accounts: &FlyAccounts,
    session: &Session,
) -> Result<kxed_livecell::Viewer, Failure> {
    accounts
        .current(session)
        .await?
        .ok_or(Failure(AccountError::SignedOut))
}

/// 兼容无状态 SSO Cookie 的账户中心身份提取：与 `/account/profile` 保持同一口径，避免仅持 SSO Cookie 时
/// `/account/sessions` 与 `/account/tokens` 误判未登录并形成 `/account/login -> /admin` 死跳转。
async fn authenticated_with_headers(
    accounts: &FlyAccounts,
    session: &Session,
    headers: &kxed_core::http::HeaderMap,
) -> Result<kxed_livecell::Viewer, Failure> {
    accounts
        .current_with_headers(session, headers)
        .await?
        .ok_or(Failure(AccountError::SignedOut))
}
