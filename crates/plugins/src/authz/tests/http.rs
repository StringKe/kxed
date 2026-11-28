use super::support::{boot, config, policy, request, response, send};
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{Method, StatusCode};
use serde_json::json;

const ALICE: Option<(&str, Option<&str>)> = Some(("alice", Some("tenant-a")));

#[tokio::test]
async fn direct_grouping_domain_deny_and_handler_authorization_are_enforced() {
    let mut harness = boot(config()).await;
    let status = |method: Method, path: &'static str, identity| {
        let http = harness.http();
        async move { send(http, request(method, path, identity)).await.status() }
    };

    for _ in 0..2 {
        assert_eq!(status(Method::GET, "/direct", ALICE).await, StatusCode::OK);
    }
    assert_eq!(
        status(Method::GET, "/admin/users", ALICE).await,
        StatusCode::OK
    );
    assert_eq!(status(Method::GET, "/admin", ALICE).await, StatusCode::OK);

    let denied = send(
        harness.http(),
        request(Method::GET, "/admin/blocked", ALICE),
    )
    .await;
    assert_eq!(
        response(denied).await,
        (
            StatusCode::FORBIDDEN,
            r#"{"error":"forbidden","message":"forbidden","status":403}"#.into()
        )
    );

    let bob = Some(("bob", Some("tenant-b")));
    assert_eq!(
        status(Method::GET, "/admin/users", bob).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(Method::GET, "/unknown", ALICE).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(Method::POST, "/direct", ALICE).await,
        StatusCode::FORBIDDEN
    );

    let handler = send(harness.http(), request(Method::GET, "/handler", ALICE)).await;
    assert_eq!(
        response(handler).await,
        (StatusCode::OK, "handler-allowed".into())
    );
    harness.shutdown().await.unwrap();
}

#[tokio::test]
async fn head_requests_are_bound_by_get_policies() {
    let mut rules = config();
    rules["policies"] = json!([
        policy("identity", "alice", "tenant-a", "/docs", "prefix", "*", "allow"),
        policy(
            "identity",
            "alice",
            "tenant-a",
            "/docs/export",
            "exact",
            "GET",
            "deny"
        ),
        policy("identity", "alice", "tenant-a", "/direct", "exact", "GET", "allow")
    ]);
    let mut harness = boot(rules).await;
    let status = |method: Method, path: &'static str| {
        let http = harness.http();
        async move { send(http, request(method, path, ALICE)).await.status() }
    };

    assert_eq!(
        status(Method::GET, "/docs/export").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(Method::HEAD, "/docs/export").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(status(Method::HEAD, "/docs/other").await, StatusCode::OK);
    assert_eq!(status(Method::HEAD, "/direct").await, StatusCode::OK);
    assert_eq!(status(Method::POST, "/direct").await, StatusCode::FORBIDDEN);
    harness.shutdown().await.unwrap();
}

#[tokio::test]
async fn public_longest_match_missing_identity_and_websocket_graph_are_enforced() {
    let mut harness = boot(config()).await;
    let status = |path: &'static str, identity| {
        let http = harness.http();
        async move {
            send(http, request(Method::GET, path, identity))
                .await
                .status()
        }
    };

    assert_eq!(status("/public/info", None).await, StatusCode::OK);

    let protected = send(
        harness.http(),
        request(Method::GET, "/public/private", None),
    )
    .await;
    assert_eq!(protected.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        protected.headers().get(WWW_AUTHENTICATE).unwrap(),
        "Bearer realm=\"kxed\""
    );

    assert_eq!(status("/direct", None).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        status("/direct", Some(("alice", None))).await,
        StatusCode::FORBIDDEN
    );

    let websocket = send(harness.websocket(), request(Method::GET, "/socket", ALICE)).await;
    assert_eq!(websocket.status(), StatusCode::OK);
    let missing = send(harness.websocket(), request(Method::GET, "/socket", None)).await;
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    harness.shutdown().await.unwrap();
}
