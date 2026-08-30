use super::support::{boot, repository, request, response};
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{Method, StatusCode};
use tower::ServiceExt;

#[tokio::test]
async fn direct_grouping_domain_deny_and_handler_authorization_are_enforced() {
    let mut harness = boot(repository()).await;

    for _ in 0..2 {
        let result = harness
            .http
            .clone()
            .oneshot(request(
                Method::GET,
                "/direct",
                Some(("alice", Some("tenant-a"))),
            ))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
    }

    let grouped = harness
        .http
        .clone()
        .oneshot(request(
            Method::GET,
            "/admin/users",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(grouped.status(), StatusCode::OK);

    let root = harness
        .http
        .clone()
        .oneshot(request(
            Method::GET,
            "/admin",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(root.status(), StatusCode::OK);

    let denied = harness
        .http
        .clone()
        .oneshot(request(
            Method::GET,
            "/admin/blocked",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(
        response(denied).await,
        (StatusCode::FORBIDDEN, "forbidden".into())
    );

    let isolated = harness
        .http
        .clone()
        .oneshot(request(
            Method::GET,
            "/admin/users",
            Some(("bob", Some("tenant-b"))),
        ))
        .await
        .unwrap();
    assert_eq!(isolated.status(), StatusCode::FORBIDDEN);

    let default_deny = harness
        .http
        .clone()
        .oneshot(request(
            Method::GET,
            "/unknown",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(default_deny.status(), StatusCode::FORBIDDEN);

    let wrong_action = harness
        .http
        .clone()
        .oneshot(request(
            Method::POST,
            "/direct",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(wrong_action.status(), StatusCode::FORBIDDEN);

    let handler = harness
        .http
        .clone()
        .oneshot(request(
            Method::GET,
            "/handler",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(
        response(handler).await,
        (StatusCode::OK, "handler-allowed".into())
    );
    harness.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn public_longest_match_missing_identity_and_websocket_graph_are_enforced() {
    let mut harness = boot(repository()).await;

    let public = harness
        .http
        .clone()
        .oneshot(request(Method::GET, "/public/info", None))
        .await
        .unwrap();
    assert_eq!(public.status(), StatusCode::OK);

    let protected = harness
        .http
        .clone()
        .oneshot(request(Method::GET, "/public/private", None))
        .await
        .unwrap();
    assert_eq!(protected.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        protected.headers().get(WWW_AUTHENTICATE).unwrap(),
        "Bearer realm=\"kxed\""
    );

    let missing = harness
        .http
        .clone()
        .oneshot(request(Method::GET, "/direct", None))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    let missing_domain = harness
        .http
        .clone()
        .oneshot(request(Method::GET, "/direct", Some(("alice", None))))
        .await
        .unwrap();
    assert_eq!(missing_domain.status(), StatusCode::FORBIDDEN);

    let websocket = harness
        .websocket
        .clone()
        .oneshot(request(
            Method::GET,
            "/socket",
            Some(("alice", Some("tenant-a"))),
        ))
        .await
        .unwrap();
    assert_eq!(websocket.status(), StatusCode::OK);

    let websocket_missing = harness
        .websocket
        .clone()
        .oneshot(request(Method::GET, "/socket", None))
        .await
        .unwrap();
    assert_eq!(websocket_missing.status(), StatusCode::UNAUTHORIZED);
    harness.manager.shutdown().await.unwrap();
}
