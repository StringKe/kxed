//! 不用 Fly 的 session 站点的完整往返：认证层 302 到带 `return_to` 的登录页，认证层在登录页 GET 上存下它，登录清空匿名数据时保留它，
//! 登录 POST 之后取出一次；站外地址、账户路由与另一个 guard 存下的地址都取不到，也不留下上一次的值。

use super::{accepting, store, BROWSER};
use crate::{AppCtxAuth, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions};
use axum::body::Body;
use axum::extract::Path;
use axum::http::header::{ACCEPT, COOKIE, LOCATION, SET_COOKIE};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::AppCtx;
use kxed_plugin_session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

/// 登录 `guard` 后取出原地址；没有时回 `-`。
async fn finish(ctx: AppCtx, session: Session, Path(guard): Path<String>) -> String {
    let sessions = ctx.auth_sessions_of(&guard).unwrap();
    let principal = AuthPrincipal::new("alice");
    let options = LoginOptions::default();
    sessions.login(&session, principal, options).await.unwrap();
    take(ctx, session, Path(guard)).await
}

/// 不登录，只取出 `guard` 存下的原地址。
async fn take(ctx: AppCtx, session: Session, Path(guard): Path<String>) -> String {
    let sessions = ctx.auth_sessions_of(&guard).unwrap();
    let taken = sessions.take_intended(&session).await.unwrap();
    taken.unwrap_or_else(|| "-".to_owned())
}

fn routes() -> Router {
    ["/orders", "/sign-in", "/admin/orders", "/admin/sign-in"]
        .into_iter()
        .fold(Router::new(), |router, path| {
            router.route(path, get(|| async { "page" }))
        })
        .route("/finish/{guard}", get(finish))
        .route("/take/{guard}", get(take))
}

/// 缺省 guard `user` 的登录页是 `/sign-in`、另一个账户路由是 `/sign-out`；`admin` guard 管 `/admin`，登录页是 `/admin/sign-in`。
async fn boot(cookies: &MemorySessionStore) -> RunningPluginHarness {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting())
        .with_sessions()
        .with_login_page("/admin/sign-in");
    let auth = AuthPlugin::new()
        .with_store(store(), accepting())
        .with_sessions()
        .with_login_page("/sign-in")
        .with_account_routes(["/sign-out"])
        .guard(admin);
    PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.anonymous_paths", json!(["/finish", "/take"]))
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}]),
        )
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(auth)
        .boot_http(routes(), None)
        .await
        .unwrap()
}

/// 浏览器：每次请求带上最近一次收到的 session cookie。
struct Browser {
    router: Router,
    cookie: Option<String>,
}

impl Browser {
    fn new(running: &RunningPluginHarness) -> Self {
        Self {
            router: running.http().unwrap(),
            cookie: None,
        }
    }

    async fn get(&mut self, uri: &str) -> (StatusCode, Option<String>, String) {
        let mut request = Request::builder().uri(uri).header(ACCEPT, BROWSER);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, cookie);
        }
        let request = request.body(Body::empty()).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        if let Some(value) = response.headers().get(SET_COOKIE) {
            let pair = value.to_str().unwrap().split(';').next().unwrap();
            self.cookie = Some(pair.to_owned());
        }
        let status = response.status();
        let location = response
            .headers()
            .get(LOCATION)
            .map(|value| value.to_str().unwrap().to_owned());
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        (status, location, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn body(&mut self, uri: &str) -> String {
        self.get(uri).await.2
    }
}

fn sign_in(return_to: &str) -> String {
    let encoded = utf8_percent_encode(return_to, NON_ALPHANUMERIC);
    format!("/sign-in?return_to={encoded}")
}

#[tokio::test]
async fn the_return_to_of_a_guest_redirect_survives_the_login_and_is_taken_once() {
    let cookies = MemorySessionStore::new(64, 64);
    let mut running = boot(&cookies).await;
    let mut browser = Browser::new(&running);
    let (status, location, _) = browser.get("/orders?tab=open").await;
    assert_eq!(status, StatusCode::FOUND);
    let location = location.expect("the guest redirect has a Location");
    assert!(location.starts_with("/sign-in?return_to="), "{location}");
    assert_eq!(browser.get(&location).await.0, StatusCode::OK);
    assert!(
        browser.cookie.is_some(),
        "the login page GET opens a session"
    );
    assert_eq!(browser.body("/finish/user").await, "/orders?tab=open");
    assert_eq!(browser.body("/take/user").await, "-", "used once");
    browser.get(&sign_in("/orders")).await;
    assert_eq!(
        browser.body("/take/user").await,
        "-",
        "a signed-in guard does not store a return address"
    );
    running.shutdown().await.unwrap();
}

/// 站外地址、账户路由本身与段边界下的子路径都不存，同时删掉上一次留下的值；不带 `return_to` 再打开登录页也一样。
#[tokio::test]
async fn rejected_or_missing_return_addresses_clear_the_previous_one() {
    let cookies = MemorySessionStore::new(64, 64);
    let mut running = boot(&cookies).await;
    let hostile = kxed_core::testing::HOSTILE_RETURN_PATHS
        .iter()
        .map(|raw| format!("/sign-in?return_to={raw}"));
    let accounts = ["/sign-in", "/sign-in?next=/", "/sign-out", "/sign-out/now"];
    let rejected = hostile
        .chain(accounts.map(sign_in))
        .chain(["/sign-in".to_owned()]);
    for login in rejected {
        let mut browser = Browser::new(&running);
        browser.get(&sign_in("/orders")).await;
        assert_eq!(browser.get(&login).await.0, StatusCode::OK, "{login}");
        assert_eq!(browser.body("/finish/user").await, "-", "{login}");
    }
    running.shutdown().await.unwrap();
}

/// 原地址按 guard 存：一个 guard 的登录页存下的地址，另一个 guard 取不到，也不会被它删掉。
#[tokio::test]
async fn another_guard_does_not_take_the_intended_address() {
    let cookies = MemorySessionStore::new(64, 64);
    let mut running = boot(&cookies).await;
    let mut browser = Browser::new(&running);
    browser.get(&sign_in("/orders")).await;
    assert_eq!(browser.body("/take/admin").await, "-");
    assert_eq!(browser.body("/take/user").await, "/orders");
    browser
        .get("/admin/sign-in?return_to=%2Fadmin%2Forders")
        .await;
    assert_eq!(browser.body("/take/user").await, "-");
    assert_eq!(browser.body("/finish/admin").await, "/admin/orders");
    running.shutdown().await.unwrap();
}

/// 取出时按存入的同一规则再校验：绕过登录页写进 session 的账户路由与站外地址取不到。
#[tokio::test]
async fn a_stored_address_is_checked_again_when_taken() {
    let cookies = MemorySessionStore::new(64, 64);
    let mut running = boot(&cookies).await;
    let guards = running.require_state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records, None);
    let key = crate::intended::intended_key(user.guard());
    for stored in ["/sign-out", "/sign-in", "//evil.example", "/\\evil.example"] {
        session.insert(&key, stored).await.unwrap();
        let taken = user.take_intended(&session).await.unwrap();
        assert_eq!(taken, None, "{stored}");
        assert_eq!(session.get::<String>(&key).await.unwrap(), None, "{stored}");
    }
    running.shutdown().await.unwrap();
}
