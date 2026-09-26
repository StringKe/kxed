use super::support::{boot, repository, request, response, GUARD};
use crate::AuthorizationPlugin;
use axum::http::{HeaderValue, Method, StatusCode};
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use kxed_plugin_auth::{AuthGuard, AuthPlugin};
use serde_json::json;
use tower::ServiceExt;

async fn status(
    harness: &super::support::Harness,
    guard: &str,
    subject: &str,
    tenant: Option<&str>,
    path: &str,
) -> StatusCode {
    let mut request = request(Method::GET, path, Some((subject, tenant)));
    request
        .headers_mut()
        .insert(&GUARD, HeaderValue::from_str(guard).unwrap());
    response(harness.http.clone().oneshot(request).await.unwrap())
        .await
        .0
}

#[tokio::test]
async fn each_guard_is_decided_by_its_own_policies_and_grants() {
    let mut harness = boot(repository()).await;
    let tenant = Some("tenant-a");
    // 同名 subject 在另一个 guard 下是另一个人，user guard 的策略与 grouping 不适用。
    assert_eq!(
        status(&harness, "user", "alice", tenant, "/direct").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "alice", tenant, "/direct").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&harness, "user", "alice", tenant, "/admin/users").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "alice", tenant, "/admin/users").await,
        StatusCode::FORBIDDEN
    );

    // 角色与权限来自 GuardAccess；`domain = "*"` 的策略也约束没有租户的身份。
    assert_eq!(
        status(&harness, "admin", "1", None, "/ops/deploy").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "1", tenant, "/ops/deploy").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "1", None, "/reports").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "2", None, "/ops/deploy").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&harness, "admin", "2", None, "/reports").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&harness, "admin", "4", None, "/reports").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&harness, "admin", "3", None, "/reports").await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        status(&harness, "user", "alice", None, "/direct").await,
        StatusCode::FORBIDDEN
    );
    harness.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn policies_naming_an_undeclared_guard_fail_startup() {
    let rule = json!([{
        "guard": "ops",
        "principal": {"kind": "role", "name": "admin"},
        "domain": "*",
        "object": "/ops",
        "action": "GET",
        "effect": "allow"
    }]);
    let repository = ConfigLoader::testing()
        .with_override("authorization.policies", rule)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    let admin = AuthGuard::new("admin").unwrap();
    manager.register(AuthPlugin::new().guard(admin)).unwrap();
    manager.register(AuthorizationPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err().to_string();
    assert!(error.contains("undeclared guard ops"), "{error}");
}
