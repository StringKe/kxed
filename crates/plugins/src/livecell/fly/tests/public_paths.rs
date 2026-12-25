//! 只有 Fly 自己挂载的账户路由匿名可达：默认 `required` 下不写配置也能打开登录页，前缀下与账户路由之下应用的路由仍要求登录，未登录的页面导航被送到带 `return_to` 的登录页；显式配置把账户路由重新收紧或 `AuthPlugin` 路径规则没有公开它们时，预检与启动给出同一个错误。

use super::service::Directory;
use crate::auth::{AuthGuards, AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::session::SessionPlugin;
use kxed_core::ConfigLoader;
use kxed_core::http::Request;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::body::Body;
use kxed_core::http::router::get;
use kxed_core::plugin::{PluginId, PluginRegistry, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use serde_json::{Value, json};
use std::sync::Arc;

fn accounts() -> Arc<FlyAccounts> {
    Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(Directory::default())).unwrap())
}

fn auth(accounts: Arc<FlyAccounts>) -> AuthPlugin {
    AuthPlugin::new()
        .with_store(MemoryAuthStore::new(64).unwrap(), accounts)
        .with_sessions()
}

fn harness(accounts: Arc<FlyAccounts>, overrides: &[(&str, Value)]) -> PluginHarness {
    let mut harness = PluginHarness::new().config_override("audit.actor_id_type", "varchar");
    for (key, value) in overrides {
        harness = harness.config_override(key, value.clone());
    }
    harness
        .plugin(SessionPlugin::new())
        .plugin(auth(accounts.clone()))
        .plugin(FlyAccountPlugin::new(accounts))
}

/// 与 host 的 `config check` 同样逐个取注册实例的 `check_config`，probe 装入它们在 `declare` 里发布的值。
fn preflight(overrides: &[(&str, Value)], registered: Vec<PluginId>) -> Result<(), String> {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, value.clone()).unwrap();
    }
    let accounts = accounts();
    let mut registry = PluginRegistry::new();
    registry
        .register(SessionPlugin::new())
        .register(auth(accounts.clone()))
        .register(FlyAccountPlugin::new(accounts));
    let probe = ProcessLocalProbe::new(loader.load().unwrap(), registered)
        .with_published(registry.published());
    let errors: Vec<String> = registry
        .check_config(&probe)
        .into_iter()
        .filter_map(|checked| checked.err().map(|error| error.to_string()))
        .collect();
    match errors.is_empty() {
        true => Ok(()),
        false => Err(errors.join("; ")),
    }
}

async fn status(router: &Router, path: &str) -> StatusCode {
    let request = Request::get(path).body(Body::empty()).unwrap();
    router.clone().call_oneshot(request).await.status()
}

fn application_routes() -> Router {
    Router::new()
        .route("/account/export", get(|| async { "export" }))
        .route("/account/profile/export", get(|| async { "profile" }))
}

#[tokio::test]
async fn account_routes_are_anonymous_and_application_routes_under_the_base_are_not() {
    let mut running = harness(accounts(), &[("auth.default_policy", json!("required"))])
        .boot_http(application_routes(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert_eq!(status(&router, "/account/login").await, StatusCode::OK);
    assert_eq!(
        status(&router, "/account/profile").await,
        StatusCode::SEE_OTHER
    );
    for path in ["/account/export", "/account/profile/export"] {
        assert_eq!(
            status(&router, path).await,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    // 浏览器打开要求登录的地址时去登录页，登录页据 `return_to` 登录后回到这里。
    let navigation = Request::get("/admin/orders?page=2")
        .header("accept", "text/html")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().call_oneshot(navigation).await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers()["location"],
        "/account/login?return_to=%2Fadmin%2Forders%3Fpage%3D2"
    );
    let guards = running.require_state::<AuthGuards>().unwrap();
    assert_eq!(guards.requires_identity("/account/challenge"), Some(false));
    assert_eq!(guards.requires_identity("/account/logout"), Some(false));
    assert_eq!(guards.requires_identity("/account/export"), Some(true));
    assert_eq!(guards.requires_identity("/account/login/x"), Some(true));
    assert_eq!(
        guards.requires_identity("/account/tenant/members"),
        Some(true)
    );
    assert_eq!(guards.requires_identity("/account"), Some(false));
    assert_eq!(guards.requires_identity("/admin"), Some(true));
    running.shutdown().await.unwrap();

    let required = [("auth.required_paths", json!(["/"]))];
    preflight(&required, Vec::new()).expect("account routes outrank the shorter required prefix");
    let mut running = harness(accounts(), &required)
        .boot_http(application_routes(), None)
        .await
        .expect("a required base still boots");
    let router = running.http().unwrap();
    assert_eq!(status(&router, "/account/login").await, StatusCode::OK);
    for path in ["/account/export", "/account/profile/export"] {
        assert_eq!(
            status(&router, path).await,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    running.shutdown().await.unwrap();

    let written = [("auth.anonymous_paths", json!(["/account"]))];
    let mut running = harness(accounts(), &written)
        .boot()
        .await
        .expect("an explicit /account entry stays valid");
    running.shutdown().await.unwrap();
    preflight(&written, Vec::new()).expect("the config check agrees");
}

#[tokio::test]
async fn a_required_rule_over_an_account_entry_fails_the_config_check_and_the_boot() {
    let login = "login page /account/login must stay reachable without signing in";
    for (required, message) in [
        (json!(["/account/login"]), login),
        (json!(["/account/profile"]), "auth.required_paths"),
    ] {
        let overrides = [("auth.required_paths", required.clone())];
        let checked = preflight(&overrides, Vec::new()).expect_err("the config check rejects it");
        assert!(checked.contains(message), "{checked}");
        let booted = harness(accounts(), &overrides)
            .boot()
            .await
            .err()
            .expect("the boot rejects it");
        assert!(booted.is_configuration(), "{required}: {booted}");
        let booted = booted.to_string();
        assert!(booted.contains(message), "{required}: {booted}");
    }
}

#[tokio::test]
async fn livecell_registers_login_static_assets_and_locale_as_anonymous_while_protecting_commands()
{
    use crate::livecell::LivecellPlugin;

    let accounts = accounts();
    let mut running = harness(accounts, &[("auth.default_policy", json!("required"))])
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let guards = running.require_state::<AuthGuards>().unwrap();

    // 登录页静态资源、语言切换、GET /_livecell（WS 握手/能力发现）与 GET /_livecell/stream（SSE 探针）自动匿名可达，无需应用手写 auth.anonymous_paths。
    for path in [
        "/_livecell",
        "/_livecell/stream",
        "/_livecell/style.css",
        "/_livecell/runtime.js",
        "/_livecell/favicon.svg",
        "/_livecell/assets/livecell.css",
        "/_livecell/locale",
    ] {
        assert_eq!(guards.requires_identity(path), Some(false), "{path}");
    }
    for path in [
        "/_livecell/style.css",
        "/_livecell/runtime.js",
        "/_livecell/favicon.svg",
    ] {
        assert_eq!(status(&router, path).await, StatusCode::OK, "{path}");
    }
    let sse_probe = router
        .clone()
        .call_oneshot(
            Request::get("/_livecell/stream")
                .header("accept", "text/event-stream")
                .header("x-livecell-probe", "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(sse_probe.status(), StatusCode::OK);
    let content_type = sse_probe
        .headers()
        .get(kxed_core::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        content_type.contains("text/event-stream"),
        "expected SSE content-type, got {content_type}"
    );
    let asset_status = status(&router, "/_livecell/assets/nonexistent.css").await;
    assert_ne!(
        asset_status,
        StatusCode::UNAUTHORIZED,
        "/_livecell/assets/* must not be blocked with 401"
    );
    let locale_resp = router
        .clone()
        .call_oneshot(
            Request::post("/_livecell/locale")
                .header(kxed_core::http::header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"locale":"zh-CN"}"#))
                .unwrap(),
        )
        .await;
    assert_eq!(locale_resp.status(), StatusCode::OK);

    // Livecell POST 命令、流热重绑与上传端点仍要求认证。
    for (method, path) in [
        ("POST", "/_livecell"),
        ("POST", "/_livecell/stream/rebind"),
        ("POST", "/_livecell/upload"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let resp = router.clone().call_oneshot(req).await;
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "{method} {path} must require authentication"
        );
    }
    running.shutdown().await.unwrap();

    // 显式在 auth.required_paths 收紧 Livecell 静态路径或 GET 端点时，check_config 与 start 给出一致配置错误。
    for conflict_path in ["/_livecell/style.css", "/_livecell", "/_livecell/stream"] {
        let mut loader = ConfigLoader::testing();
        loader = loader
            .with_override("audit.actor_id_type", json!("varchar"))
            .unwrap()
            .with_override("auth.required_paths", json!([conflict_path]))
            .unwrap();
        let check_accounts = self::accounts();
        let mut registry = PluginRegistry::new();
        let auth_plugin = auth(check_accounts.clone());
        let registered_ids = vec![
            PluginId::of::<SessionPlugin>(),
            PluginId::of::<AuthPlugin>(),
            PluginId::of::<FlyAccountPlugin>(),
            PluginId::of::<LivecellPlugin>(),
        ];
        registry
            .register(SessionPlugin::new())
            .register(auth_plugin)
            .register(FlyAccountPlugin::new(check_accounts))
            .register(LivecellPlugin::new());
        let probe = ProcessLocalProbe::new(loader.load().unwrap(), registered_ids)
            .with_published(registry.published());
        let check_errors: Vec<String> = registry
            .check_config(&probe)
            .into_iter()
            .filter_map(|checked| checked.err().map(|error| error.to_string()))
            .collect();
        assert!(
            check_errors
                .iter()
                .any(|msg| msg.contains(conflict_path) && msg.contains("auth.required_paths")),
            "{conflict_path}: {check_errors:?}"
        );
        let boot_err = harness(
            self::accounts(),
            &[("auth.required_paths", json!([conflict_path]))],
        )
        .plugin(LivecellPlugin::new())
        .boot()
        .await
        .err()
        .expect("boot must reject conflicting required_paths")
        .to_string();
        assert!(
            boot_err.contains(conflict_path) && boot_err.contains("auth.required_paths"),
            "{conflict_path}: {boot_err}"
        );
    }
}
