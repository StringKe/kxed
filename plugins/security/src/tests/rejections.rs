use super::support::{repository, secured, TestApp};
use crate::{SecurityMetrics, SecurityReject};
use axum::body::{Body, Bytes};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ConnectInfo;
use axum::http::header::{CONNECTION, CONTENT_LENGTH, ORIGIN, UPGRADE};
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;
use tower::ServiceExt;

fn metrics(app: &TestApp) -> std::sync::Arc<SecurityMetrics> {
    app.manager.app_state().get::<SecurityMetrics>().unwrap()
}

fn counts(metrics: &SecurityMetrics) -> BTreeMap<&'static str, u64> {
    SecurityReject::ALL
        .into_iter()
        .map(|reason| (reason.as_str(), metrics.rejects(reason)))
        .filter(|(_, count)| *count > 0)
        .collect()
}

fn only(reason: &'static str) -> BTreeMap<&'static str, u64> {
    BTreeMap::from([(reason, 1)])
}

async fn expect_status(
    overrides: &[(&str, Value)],
    routes: Router,
    request: Request<Body>,
    status: StatusCode,
) -> BTreeMap<&'static str, u64> {
    let mut app = secured(repository(overrides), routes, None).await;
    let response = app.http.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), status);
    let counts = counts(&metrics(&app));
    app.manager.shutdown().await.unwrap();
    counts
}

fn get_root() -> Request<Body> {
    Request::builder().uri("/").body(Body::empty()).unwrap()
}

fn ok_routes() -> Router {
    Router::new().route("/", get(|| async { "ok" }))
}

#[tokio::test]
async fn every_reason_renders_at_zero_before_the_first_rejection() {
    let mut app = secured(repository(&[]), ok_routes(), None).await;
    let metrics = metrics(&app);
    assert_eq!(metrics.render_metrics(), SecurityMetrics::idle_metrics());
    let text = metrics.render_metrics();
    for reason in SecurityReject::ALL {
        let series = format!(
            "kxed_security_reject_total{{reason=\"{}\"}} 0\n",
            reason.as_str()
        );
        assert!(text.contains(&series), "{series} missing from\n{text}");
    }
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn rate_limit_rejections_are_counted() {
    let overrides = [
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ];
    let mut app = secured(repository(&overrides), ok_routes(), None).await;
    let first = app.http.clone().oneshot(get_root()).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let limited = app.http.clone().oneshot(get_root()).await.unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    let metrics = metrics(&app);
    assert_eq!(counts(&metrics), only("rate_limit"));
    let text = metrics.render_metrics();
    assert!(
        text.contains("kxed_security_reject_total{reason=\"rate_limit\"} 1\n"),
        "{text}"
    );
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn body_limit_rejections_are_counted() {
    let routes = Router::new().route("/", post(|_: Bytes| async { "accepted" }));
    let oversized = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(CONTENT_LENGTH, "5")
        .body(Body::from("12345"))
        .unwrap();
    let counts = expect_status(
        &[("security.body_limit_bytes", json!(4))],
        routes,
        oversized,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(counts, only("body_limit"));
}

#[tokio::test]
async fn body_limit_hit_while_reading_an_unsized_body_is_counted() {
    let routes = Router::new().route("/", post(|_: Bytes| async { "accepted" }));
    let unsized_body = Request::builder()
        .method(Method::POST)
        .uri("/")
        .body(Body::from("12345"))
        .unwrap();
    let counts = expect_status(
        &[("security.body_limit_bytes", json!(4))],
        routes,
        unsized_body,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(counts, only("body_limit"));
}

#[tokio::test]
async fn handler_payload_too_large_is_not_a_security_rejection() {
    let routes = Router::new().route(
        "/",
        post(|_: Bytes| async { (StatusCode::PAYLOAD_TOO_LARGE, "task payload too large") }),
    );
    let within_limit = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(CONTENT_LENGTH, "3")
        .body(Body::from("123"))
        .unwrap();
    let counts = expect_status(
        &[("security.body_limit_bytes", json!(4))],
        routes,
        within_limit,
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert_eq!(counts, BTreeMap::new());
}

#[tokio::test]
async fn handler_timeouts_are_counted() {
    let routes = Router::new().route(
        "/",
        get(|| async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            "late"
        }),
    );
    let counts = expect_status(
        &[("security.request_timeout_ms", json!(1))],
        routes,
        get_root(),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_eq!(counts, only("timeout"));
}

#[tokio::test]
async fn unusable_forwarded_headers_are_counted_even_with_a_proxy_peer_address() {
    let overrides = [("security.trusted_proxy.policy", json!("forwarded_headers"))];
    for forwarded_for in [None, Some("unknown"), Some("proxy.internal")] {
        let mut request = get_root();
        if let Some(value) = forwarded_for {
            request
                .headers_mut()
                .insert("x-forwarded-for", value.parse().unwrap());
        }
        let peer = SocketAddr::from(([10, 0, 0, 1], 443));
        request.extensions_mut().insert(ConnectInfo(peer));
        let counts = expect_status(
            &overrides,
            ok_routes(),
            request,
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
        assert_eq!(counts, only("forwarded_header"), "{forwarded_for:?}");
    }
}

#[tokio::test]
async fn cross_origin_websocket_upgrades_are_counted() {
    let overrides = [
        (
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        ),
        ("security.cors.enforce_websocket_origin", json!(true)),
    ];
    let websocket = Router::new().route(
        "/ws",
        get(|upgrade: WebSocketUpgrade| async move { upgrade.on_upgrade(|_| async {}) }),
    );
    let mut app = secured(repository(&overrides), Router::new(), Some(websocket)).await;
    let upgrade = Request::builder()
        .uri("/ws")
        .header(CONNECTION, "upgrade")
        .header(UPGRADE, "websocket")
        .header(ORIGIN, "https://evil.example")
        .body(Body::empty())
        .unwrap();
    let response = app
        .websocket
        .take()
        .unwrap()
        .oneshot(upgrade)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(counts(&metrics(&app)), only("websocket_origin"));
    app.manager.shutdown().await.unwrap();
}
