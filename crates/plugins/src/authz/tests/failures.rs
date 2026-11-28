use super::support::{boot, config, harness, request, send, GUARD};
use crate::authz::layer::AuthorizeLayer;
use crate::authz::{AuthorizationMetrics, AuthorizationOutcome, AuthorizationService};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::EVENT_LIMIT;

#[tokio::test]
async fn hanging_guard_access_returns_unavailable_within_operation_timeout() {
    let main = Router::new().route("/reports", get(|| async { "ok" }));
    let mut harness = harness(config())
        .config_override("auth.stateful.operation_timeout", "1s")
        .boot_http(main, None)
        .await
        .unwrap();
    let metrics = harness.require_state::<AuthorizationMetrics>().unwrap();
    let mut hanging = request(Method::GET, "/reports", Some(("hang", None)));
    hanging
        .headers_mut()
        .insert(&GUARD, HeaderValue::from_static("admin"));
    let response = tokio::time::timeout(EVENT_LIMIT, send(harness.http(), hanging))
        .await
        .expect("authorization must not wait on a hanging GuardAccess");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()["retry-after"], "1");
    assert_eq!(
        metrics.decisions_total("admin", AuthorizationOutcome::Unavailable),
        1
    );
    harness.shutdown().await.unwrap();
}

#[tokio::test]
async fn oversized_object_and_missing_request_context_are_rejected_and_counted() {
    let mut harness = boot(config()).await;
    let metrics = harness.require_state::<AuthorizationMetrics>().unwrap();
    let service = harness.require_state::<AuthorizationService>().unwrap();

    let oversized = format!("/docs/{}", "a".repeat(600));
    let alice = Some(("alice", Some("tenant-a")));
    let response = send(harness.http(), request(Method::GET, &oversized, alice)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        metrics.decisions_total("user", AuthorizationOutcome::BadRequest),
        1
    );

    let bare = Router::new()
        .route("/direct", get(|| async { "ok" }))
        .layer(AuthorizeLayer {
            service,
            metrics: metrics.clone(),
        });
    let response = send(Some(bare), request(Method::GET, "/direct", alice)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        metrics.decisions_total("user", AuthorizationOutcome::Unavailable),
        1
    );
    harness.shutdown().await.unwrap();
}
