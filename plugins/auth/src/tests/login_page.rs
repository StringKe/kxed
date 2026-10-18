//! 登记了登录页的 guard 把 `required` 路径上未登录的页面导航 302 到自己的登录页并带回原地址；接口请求、表单提交、带 bearer 的请求
//! 与没有登录页的 guard 仍是 401。登录页本身匿名可达，被 `auth.required_paths` 收紧时预检与启动给出同一个配置错误。

use super::stateful::accepting;
use crate::{
    AnonymousPaths, AuthCapability, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions,
    MemoryAuthStore,
};
use axum::body::Body;
use axum::http::header::{ACCEPT, AUTHORIZATION, LOCATION};
use axum::http::{Method, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{Plugin, PluginBuild, PluginDeclaration, PluginResult, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ExposeSecret, GuardName};
use serde_json::{json, Value};
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const REACHABLE: &str = "must stay reachable without signing in";

/// 在 build 里为 `admin` guard 登记登录页，代表 Fly 这类自己挂载登录页的 plugin。
struct AdminLogin;

impl Plugin for AdminLogin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<AuthCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let admin = GuardName::new("admin").unwrap();
        ctx.require_state::<AnonymousPaths>()?
            .register_login_page(Some(&admin), "/admin/sign-in")
    }
}

/// 缺省 guard `user` 由应用一行登记 `/sign-in`；`admin` 管 `/admin` 下的路径，自己不带登录页。
fn plugin() -> AuthPlugin {
    let store = || MemoryAuthStore::new(16).unwrap();
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting());
    AuthPlugin::new()
        .with_store(store(), accepting())
        .redirect_guests_to("/sign-in")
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
        .plugin(AdminLogin)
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
async fn a_second_login_page_for_one_guard_and_a_registration_after_build_are_rejected() {
    let paths = AnonymousPaths::default();
    paths.register_login_page(None, "/sign-in").unwrap();
    paths.register_login_page(None, "/sign-in").unwrap();
    let conflict = paths.register_login_page(None, "/login").unwrap_err();
    assert!(conflict.to_string().contains("conflicts"), "{conflict}");
    let admin = GuardName::new("admin").unwrap();
    paths
        .register_login_page(Some(&admin), "/admin/login")
        .unwrap();
    for login in ["sign-in", "/sign-in?next=/", "/sign-in/"] {
        assert!(paths.register_login_page(None, login).is_err(), "{login}");
    }

    let mut running = harness(&[]).plugin(plugin()).boot().await.unwrap();
    let late = running
        .require_state::<AnonymousPaths>()
        .unwrap()
        .register_login_page(None, "/sign-in")
        .unwrap_err();
    assert!(late.to_string().contains("Plugin::build"), "{late}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_login_page_listed_in_required_paths_fails_the_config_check_and_the_boot_alike() {
    let required = ["/sign-in"];
    let loader = overrides(&required)
        .into_iter()
        .fold(ConfigLoader::testing(), |loader, (key, value)| {
            loader.with_override(key, value).unwrap()
        });
    let probe = ProcessLocalProbe::new(loader.load().unwrap(), Vec::new());
    let checked = plugin()
        .check_config(&probe)
        .expect_err("the config check rejects it");
    assert!(checked.to_string().contains(REACHABLE), "{checked}");
    let booted = harness(&required)
        .plugin(plugin())
        .boot()
        .await
        .err()
        .expect("the boot rejects it");
    assert!(booted.is_configuration(), "{booted}");
    assert!(booted.to_string().contains(REACHABLE), "{booted}");
}
