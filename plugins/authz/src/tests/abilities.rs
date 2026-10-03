//! 有状态 token 的 abilities 是账户权限的上限：受限 token 只认被 abilities 覆盖的
//! permission allow，identity 与 role allow 不生效，deny 照常；session 与 `*` token 不受影响。

use super::support::{policy, send};
use crate::{AuthorizationPlugin, AuthorizationService};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, StatusCode};
use axum::routing::any;
use axum::Router;
use kxed_core::access::{AccessError, AccessFuture, Grants, GuardAccess};
use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, GuardName, Identity};
use kxed_plugin_auth::{
    AuthFuture, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use serde_json::json;
use std::sync::Arc;

/// 被测对象是 abilities 上限，账户本身总是有效。
struct Anyone;

impl AuthSessionValidator for Anyone {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}

struct ReportAccess;

impl GuardAccess for ReportAccess {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
        Box::pin(async move {
            match identity.subject() {
                "9" => Err(AccessError::Unavailable),
                _ => Ok(Grants::new(["staff"], ["report.view", "report.edit"]).unwrap()),
            }
        })
    }
}

fn config() -> serde_json::Value {
    json!({
        "policies": [
            policy("permission", "report.view", "*", "/reports", "prefix", "GET", "allow"),
            policy("permission", "report.edit", "*", "/reports", "exact", "POST", "allow"),
            policy("role", "staff", "*", "/staff", "exact", "GET", "allow"),
            policy("identity", "7", "*", "/me", "exact", "GET", "allow"),
            policy("permission", "report.view", "*", "/reports/secret", "exact", "GET", "deny")
        ]
    })
}

fn request(method: Method, path: &str, token: &str) -> Request {
    Request::builder()
        .method(method)
        .uri(path)
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn options(abilities: &[&str]) -> LoginOptions {
    LoginOptions {
        abilities: abilities.iter().map(|value| value.to_string()).collect(),
        ..LoginOptions::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn token_abilities_narrow_authorization_decisions() {
    let routes = Router::new()
        .route("/reports", any(|| async { "ok" }))
        .route("/reports/secret", any(|| async { "ok" }))
        .route("/staff", any(|| async { "ok" }))
        .route("/me", any(|| async { "ok" }));
    let mut running = PluginHarness::new()
        .config_override("authorization", config())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    Arc::new(Anyone),
                )
                .with_access(Arc::new(ReportAccess)),
        )
        .plugin(AuthorizationPlugin::new())
        .boot_http(routes, None)
        .await
        .unwrap();
    let sessions = running
        .require_state::<AuthGuards>()
        .unwrap()
        .get("user")
        .unwrap()
        .clone();
    let issue = |subject: &'static str, abilities: &'static [&'static str]| {
        let sessions = sessions.clone();
        async move {
            let issued = sessions
                .issue_token(AuthPrincipal::new(subject), options(abilities))
                .await
                .unwrap();
            issued.token.expose_secret().to_string()
        }
    };
    let status = |method: Method, path: &'static str, token: String| {
        let router = running.http();
        async move { send(router, request(method, path, &token)).await.status() }
    };

    let limited = issue("7", &["report.view"]).await;
    let full = issue("7", &["*"]).await;
    let cases = [
        (Method::GET, "/reports", StatusCode::OK, StatusCode::OK),
        (
            Method::POST,
            "/reports",
            StatusCode::FORBIDDEN,
            StatusCode::OK,
        ),
        (Method::GET, "/staff", StatusCode::FORBIDDEN, StatusCode::OK),
        (Method::GET, "/me", StatusCode::FORBIDDEN, StatusCode::OK),
        (
            Method::GET,
            "/reports/secret",
            StatusCode::FORBIDDEN,
            StatusCode::FORBIDDEN,
        ),
    ];
    for (method, path, restricted, account) in cases {
        let got = status(method.clone(), path, limited.clone()).await;
        assert_eq!(got, restricted, "limited {method} {path}");
        let got = status(method.clone(), path, full.clone()).await;
        assert_eq!(got, account, "full {method} {path}");
    }

    let service = running.require_state::<AuthorizationService>().unwrap();
    let session = Identity::new(GuardName::new("user").unwrap(), "7", "session")
        .unwrap()
        .with_auth_session("_00000000000000000000000000000000")
        .unwrap();
    assert_eq!(service.authorize(&session, "/staff", "GET").await, Ok(true));

    sessions
        .revoke("7", RevokeScope::All)
        .await
        .expect("revoke every token of subject 7");
    let got = status(Method::GET, "/reports", limited).await;
    assert_eq!(got, StatusCode::UNAUTHORIZED);

    let failing = issue("9", &["*"]).await;
    let got = status(Method::GET, "/reports", failing).await;
    assert_eq!(got, StatusCode::SERVICE_UNAVAILABLE);
    running.shutdown().await.unwrap();
}
