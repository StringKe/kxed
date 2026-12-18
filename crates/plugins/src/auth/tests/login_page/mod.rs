//! 已登记登录页的 `guard` 将 `required` 路径上未登录页面导航 302 跳转至对应登录页并附带原地址，而接口请求、表单提交、携带 Bearer 凭据的请求及未登记登录页的 `guard` 仍返回 401；登录页默认匿名可达，若被 `auth.required_paths` 覆盖则预检与启动报同一配置错误。

#[cfg(feature = "auth-session")]
mod intended;
mod preflight;
#[cfg(feature = "auth-session")]
mod session_writes;

use super::stateful::accepting;
use crate::auth::{
    AnonymousPaths, AuthCapability, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions,
    LoginPageRegistration, MemoryAuthStore,
};
use axum::body::Body;
use axum::http::header::{ACCEPT, AUTHORIZATION, LOCATION};
use axum::http::{Method, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{Plugin, PluginDeclaration};
use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, GuardName};
use serde_json::{json, Value};
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

/// 在 `declare` 里为 `guard` 发布登录页，代表 Fly 这类自己挂载登录页的 plugin；预检与启动的核对都由 AuthPlugin 完成。
struct PluginLogin {
    guard: Option<&'static str>,
    login: &'static str,
}

/// `admin` guard 的 `/admin/sign-in`。
const ADMIN_LOGIN: PluginLogin = PluginLogin {
    guard: Some("admin"),
    login: "/admin/sign-in",
};

impl Plugin for PluginLogin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<AuthCapability>();
        let guard = self.guard.map(|guard| GuardName::new(guard).unwrap());
        dependencies.publish(LoginPageRegistration::new(guard, self.login));
    }
}

fn store() -> MemoryAuthStore {
    MemoryAuthStore::new(16).unwrap()
}

/// 缺省 guard `user` 由应用一行登记 `/sign-in`；`admin` 管 `/admin` 下的路径，自己不带登录页。
fn plugin() -> AuthPlugin {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting());
    AuthPlugin::new()
        .with_store(store(), accepting())
        .with_login_page("/sign-in")
        .guard(admin)
}

fn overrides(required: &[&str]) -> Vec<(&'static str, Value)> {
    vec![
        ("audit.actor_id_type", json!("varchar")),
        ("auth.default_policy", json!("required")),
        ("auth.required_paths", json!(required)),
        (
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}]),
        ),
    ]
}

fn harness(required: &[&str]) -> PluginHarness {
    overrides(required)
        .into_iter()
        .fold(PluginHarness::new(), |harness, (key, value)| {
            harness.config_override(key, value)
        })
}

fn routes() -> Router {
    ["/orders", "/sign-in", "/admin/orders", "/admin/sign-in"]
        .into_iter()
        .fold(Router::new(), |router, path| {
            router.route(path, get(|| async { "page" }))
        })
}

async fn call(
    router: &Router,
    method: Method,
    uri: &str,
    accept: Option<&str>,
    token: Option<&str>,
) -> (StatusCode, Option<String>) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(accept) = accept {
        request = request.header(ACCEPT, accept);
    }
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = request.body(Body::empty()).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let location = response
        .headers()
        .get(LOCATION)
        .map(|value| value.to_str().unwrap().to_owned());
    (response.status(), location)
}

#[tokio::test]
async fn each_guard_sends_its_guests_to_its_own_login_page_and_other_requests_stay_401() {
    let mut running = harness(&[])
        .plugin(plugin())
        .plugin(ADMIN_LOGIN)
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let found = |location: &str| (StatusCode::FOUND, Some(location.to_owned()));
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/orders?tab=open&page=2",
            Some(BROWSER),
            None
        )
        .await,
        found("/sign-in?return_to=%2Forders%3Ftab%3Dopen%26page%3D2")
    );
    assert_eq!(
        call(&router, Method::HEAD, "/orders", Some(BROWSER), None).await,
        found("/sign-in?return_to=%2Forders")
    );
    assert_eq!(
        call(&router, Method::GET, "/admin/orders", Some(BROWSER), None).await,
        found("/admin/sign-in?return_to=%2Fadmin%2Forders")
    );
    for login in ["/sign-in", "/admin/sign-in"] {
        assert_eq!(
            call(&router, Method::GET, login, Some(BROWSER), None).await,
            (StatusCode::OK, None),
            "{login}"
        );
    }
    for (method, accept) in [
        (Method::GET, Some("application/json")),
        (Method::GET, None),
        (Method::POST, Some(BROWSER)),
    ] {
        assert_eq!(
            call(&router, method.clone(), "/orders", accept, None).await,
            (StatusCode::UNAUTHORIZED, None),
            "{method} {accept:?}"
        );
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_guard_without_a_login_page_and_a_valid_token_of_another_guard_are_never_redirected() {
    let mut running = harness(&[])
        .plugin(plugin())
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert_eq!(
        call(&router, Method::GET, "/admin/orders", Some(BROWSER), None).await,
        (StatusCode::UNAUTHORIZED, None),
        "admin has no login page, so its pages are not sent to the user login page"
    );
    let guards = running.require_state::<AuthGuards>().unwrap();
    let issue = |guard: &str| {
        let sessions = guards.get(guard).unwrap().clone();
        async move {
            let principal = AuthPrincipal::new("root");
            let issued = sessions.issue_token(principal, LoginOptions::default());
            issued.await.unwrap().token.expose_secret().to_owned()
        }
    };
    let admin = issue("admin").await;
    let user = issue("user").await;
    assert_eq!(
        call(
            &router,
            Method::GET,
            "/admin/orders",
            Some(BROWSER),
            Some(&admin)
        )
        .await,
        (StatusCode::OK, None)
    );
    assert_eq!(
        call(&router, Method::GET, "/orders", Some(BROWSER), Some(&admin)).await,
        (StatusCode::UNAUTHORIZED, None),
        "a valid token of another guard is an API client, not a guest page navigation"
    );
    assert_eq!(
        call(&router, Method::GET, "/orders", Some(BROWSER), Some(&user)).await,
        (StatusCode::OK, None)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_repeated_login_page_boots_and_a_registration_after_build_is_rejected() {
    let same = PluginLogin {
        guard: None,
        login: "/sign-in",
    };
    let mut running = harness(&[])
        .plugin(plugin())
        .plugin(same)
        .boot()
        .await
        .unwrap();
    let late = running
        .require_state::<AnonymousPaths>()
        .unwrap()
        .register_exact("/late")
        .unwrap_err();
    assert!(late.to_string().contains("Plugin::build"), "{late}");
    running.shutdown().await.unwrap();
}

/// 非 ASCII 登录页按解码形式登记、跳转地址按路径百分号编码，浏览器跟随 `Location` 请求编码路径时仍匿名可达（Axum 路由按编码形式声明）。
#[tokio::test]
async fn a_non_ascii_login_page_receives_guests_through_an_encoded_location() {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting());
    let plugin = AuthPlugin::new()
        .with_store(store(), accepting())
        .with_login_page("/登录")
        .guard(admin);
    let login = "/%E7%99%BB%E5%BD%95";
    let mut running = harness(&[])
        .plugin(plugin)
        .boot_http(
            Router::new()
                .route("/orders", get(|| async { "page" }))
                .route(login, get(|| async { "page" })),
            None,
        )
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert_eq!(
        call(&router, Method::GET, "/orders", Some(BROWSER), None).await,
        (
            StatusCode::FOUND,
            Some(format!("{login}?return_to=%2Forders"))
        )
    );
    assert_eq!(
        call(&router, Method::GET, login, Some(BROWSER), None).await,
        (StatusCode::OK, None)
    );
    running.shutdown().await.unwrap();
}

/// 应用直接在非缺省 guard 上写 `AuthGuard::with_login_page`，与 plugin 登记同一结果：本 guard 的页面导航 302 到它，登录页匿名可达。
fn admin_with_login_page() -> AuthPlugin {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting())
        .with_login_page("/admin/sign-in");
    AuthPlugin::new()
        .with_store(store(), accepting())
        .guard(admin)
}

#[tokio::test]
async fn a_login_page_declared_on_a_named_auth_guard_receives_that_guards_guests() {
    let mut running = harness(&[])
        .plugin(admin_with_login_page())
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert_eq!(
        call(&router, Method::GET, "/admin/orders", Some(BROWSER), None).await,
        (
            StatusCode::FOUND,
            Some("/admin/sign-in?return_to=%2Fadmin%2Forders".to_owned())
        )
    );
    assert_eq!(
        call(&router, Method::GET, "/admin/sign-in", Some(BROWSER), None).await,
        (StatusCode::OK, None)
    );
    assert_eq!(
        call(&router, Method::GET, "/orders", Some(BROWSER), None).await,
        (StatusCode::UNAUTHORIZED, None),
        "the default guard has no login page of its own"
    );
    let guards = running.require_state::<AuthGuards>().unwrap();
    let admin = GuardName::new("admin").unwrap();
    assert_eq!(guards.login_page(&admin), Some("/admin/sign-in"));
    assert_eq!(guards.login_page(guards.default_guard()), None);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_requests_redirect_guests_only_for_document_navigation() {
    let mut running = harness(&[])
        .plugin(plugin())
        .boot_http(routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    for method in [Method::GET, Method::HEAD] {
        for mode in [None, Some("navigate"), Some("cors"), Some("same-origin")] {
            for xhr in [None, Some("XMLHttpRequest"), Some("xmlhttprequest")] {
                let mut builder = Request::builder()
                    .method(&method)
                    .uri("/orders")
                    .header(ACCEPT, BROWSER);
                if let Some(value) = mode {
                    builder = builder.header("sec-fetch-mode", value);
                }
                if let Some(value) = xhr {
                    builder = builder.header("x-requested-with", value);
                }
                let request = builder.body(Body::empty()).unwrap();
                let response = router.clone().oneshot(request).await.unwrap();
                let location = response
                    .headers()
                    .get(LOCATION)
                    .map(|v| v.to_str().unwrap());
                let expected = if matches!(mode, None | Some("navigate")) && xhr.is_none() {
                    (StatusCode::FOUND, Some("/sign-in?return_to=%2Forders"))
                } else {
                    (StatusCode::UNAUTHORIZED, None)
                };
                assert_eq!(
                    (response.status(), location),
                    expected,
                    "{method} mode={mode:?} xhr={xhr:?}"
                );
            }
        }
    }
    running.shutdown().await.unwrap();
}
