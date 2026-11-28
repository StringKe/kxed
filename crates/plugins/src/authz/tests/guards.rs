use super::support::{boot, config, policy, request, response, send, GUARD};
use crate::auth::{AuthGuard, AuthPlugin};
use crate::authz::AuthorizationPlugin;
use axum::http::{HeaderValue, Method, StatusCode};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde_json::json;

async fn status(
    harness: &RunningPluginHarness,
    guard: &str,
    subject: &str,
    tenant: Option<&str>,
    path: &str,
) -> StatusCode {
    let mut request = request(Method::GET, path, Some((subject, tenant)));
    request
        .headers_mut()
        .insert(&GUARD, HeaderValue::from_str(guard).unwrap());
    response(send(harness.http(), request).await).await.0
}

#[tokio::test]
async fn each_guard_is_decided_by_its_own_policies_and_grants() {
    let mut harness = boot(config()).await;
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
    let cases = [
        ("1", None, "/ops/deploy", StatusCode::OK),
        ("1", tenant, "/ops/deploy", StatusCode::OK),
        ("1", None, "/reports", StatusCode::OK),
        ("2", None, "/ops/deploy", StatusCode::FORBIDDEN),
        ("2", None, "/reports", StatusCode::FORBIDDEN),
        ("4", None, "/reports", StatusCode::FORBIDDEN),
        ("3", None, "/reports", StatusCode::SERVICE_UNAVAILABLE),
    ];
    for (subject, tenant, path, expected) in cases {
        let actual = status(&harness, "admin", subject, tenant, path).await;
        assert_eq!(actual, expected, "{subject} {path}");
    }
    assert_eq!(
        status(&harness, "user", "alice", None, "/direct").await,
        StatusCode::FORBIDDEN
    );
    harness.shutdown().await.unwrap();
}

/// subject 恰好与角色同名时，GuardAccess 明确给出的该角色仍然生效。
#[tokio::test]
async fn a_granted_role_applies_even_when_the_subject_has_the_same_name() {
    let mut harness = boot(config()).await;
    assert_eq!(
        status(&harness, "admin", "ops", None, "/ops/deploy").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "ops", None, "/reports").await,
        StatusCode::FORBIDDEN
    );
    harness.shutdown().await.unwrap();
}

/// guard 只有 identity policy 时裁决与 grants 无关，GuardAccess 故障不能把它变成 503。
#[tokio::test]
async fn identity_only_guards_are_decided_without_fetching_grants() {
    let mut rule = policy("identity", "3", "*", "/reports", "exact", "GET", "allow");
    rule["guard"] = json!("admin");
    let mut harness = boot(json!({ "policies": [rule] })).await;
    assert_eq!(
        status(&harness, "admin", "3", None, "/reports").await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, "admin", "3", None, "/ops/deploy").await,
        StatusCode::FORBIDDEN
    );
    harness.shutdown().await.unwrap();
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
    let admin = AuthGuard::new("admin").unwrap();
    let result = PluginHarness::new()
        .config_override("authorization.policies", rule)
        .plugin(AuthPlugin::new().guard(admin))
        .plugin(AuthorizationPlugin::new())
        .boot()
        .await;
    let Err(error) = result else {
        panic!("undeclared guard must fail startup");
    };
    assert!(error.is_configuration(), "{error}");
    let error = error.to_string();
    assert!(error.contains("undeclared guard ops"), "{error}");
}
