//! 只有 Fly 自己挂载的账户路由匿名可达：默认 `required` 下不写配置也能打开登录页，前缀下与账户路由之下应用的路由仍要求登录，未登录的页面导航被送到带 `return_to` 的登录页；显式配置把账户路由重新收紧或 AuthorizationPlugin 没有公开它们时，预检与启动给出同一个错误。

use super::service::Directory;
use crate::auth::{AuthGuards, AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::session::SessionPlugin;
use axum::{body::Body, http::Request, http::StatusCode, routing::get, Router};
use kxed_core::plugin::{PluginId, PluginRegistry, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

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
    router.clone().oneshot(request).await.unwrap().status()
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
    let response = router.clone().oneshot(navigation).await.unwrap();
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
    assert_eq!(guards.requires_identity("/account"), Some(true));
    assert_eq!(guards.requires_identity("/admin"), Some(true));
    running.shutdown().await.unwrap();

    let required = [("auth.required_paths", json!(["/account"]))];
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

#[cfg(any(
    feature = "livecell-authz",
    all(feature = "livecell", feature = "authz")
))]
#[tokio::test]
async fn authorization_must_list_every_account_route_as_public() {
    use crate::authz::AuthorizationPlugin;
    let registered = || vec![PluginId::of::<AuthorizationPlugin>()];
    let checked = preflight(&[], registered()).expect_err("authorization keeps it protected");
    assert!(checked.contains("authorization.public_paths"), "{checked}");
    let booted = harness(accounts(), &[])
        .plugin(AuthorizationPlugin::new())
        .boot()
        .await
        .err()
        .expect("the boot rejects it");
    assert!(booted.is_configuration(), "{booted}");
    let booted = booted.to_string();
    assert!(booted.contains("authorization.public_paths"), "{booted}");

    let entries_only = [(
        "authorization.public_paths",
        json!(["/account/login", "/account/challenge"]),
    )];
    let checked = preflight(&entries_only, registered()).expect_err("profile stays protected");
    assert!(checked.contains("/account/profile"), "{checked}");

    let public = [("authorization.public_paths", json!(["/account"]))];
    preflight(&public, registered()).expect("the account prefix is public");
    let mut running = harness(accounts(), &public)
        .plugin(AuthorizationPlugin::new())
        .boot()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}
