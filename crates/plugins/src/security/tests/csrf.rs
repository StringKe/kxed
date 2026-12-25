use super::support::{TestApp, repository, secured};
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::Router;
use axum::body::Body;
use axum::http::header::HOST;
use axum::http::{Method, Request, StatusCode};
use axum::routing::post;
use serde_json::{Value, json};
use tower::ServiceExt;

const HOST_NAME: &str = "app.example:8080";
const EVIL: &str = "https://evil.example";

async fn app(overrides: &[(&str, Value)]) -> TestApp {
    let routes = Router::new().route("/", post(|| async { "written" }).get(|| async { "read" }));
    secured(repository(overrides), routes, None).await
}

fn request(method: Method, headers: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri("/")
        .header(HOST, HOST_NAME);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::empty()).unwrap()
}

async fn status(app: &TestApp, request: Request<Body>) -> StatusCode {
    app.http.clone().oneshot(request).await.unwrap().status()
}

fn csrf_rejects(app: &TestApp) -> u64 {
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();
    metrics.reject_total(SecurityRejectReason::Csrf)
}

#[tokio::test]
async fn cross_site_writes_are_rejected_and_counted() {
    let mut app = app(&[]).await;
    let evil = request(Method::POST, &[("origin", EVIL)]);
    assert_eq!(status(&app, evil).await, StatusCode::FORBIDDEN);
    assert_eq!(csrf_rejects(&app), 1);
    let fetch_metadata = request(Method::POST, &[("sec-fetch-site", "cross-site")]);
    assert_eq!(status(&app, fetch_metadata).await, StatusCode::FORBIDDEN);
    assert_eq!(csrf_rejects(&app), 2);
    let response = app
        .http
        .clone()
        .oneshot(request(Method::POST, &[("origin", EVIL)]))
        .await
        .unwrap();
    assert!(response.headers().contains_key("x-content-type-options"));
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();
    assert!(
        metrics
            .render_metrics()
            .contains("kxed_security_reject_total{reason=\"csrf\"} 3\n")
    );
    assert!(
        SecurityMetrics::idle_metrics().contains("kxed_security_reject_total{reason=\"csrf\"} 0\n")
    );
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn same_origin_listed_and_non_browser_writes_pass() {
    let mut app = app(&[(
        "security.cors.allow_origins",
        json!(["https://client.example"]),
    )])
    .await;
    let same_origin = format!("http://{HOST_NAME}");
    let terminated_tls = format!("https://{HOST_NAME}");
    for headers in [
        vec![("origin", same_origin.as_str())],
        vec![("origin", terminated_tls.as_str())],
        vec![],
        vec![("sec-fetch-site", "same-origin")],
        vec![("sec-fetch-site", "none")],
        vec![("origin", "https://client.example")],
        vec![
            ("sec-fetch-site", "cross-site"),
            ("origin", "https://client.example"),
        ],
    ] {
        let response = status(&app, request(Method::POST, &headers)).await;
        assert_eq!(response, StatusCode::OK, "{headers:?}");
    }
    let read = request(
        Method::GET,
        &[("origin", EVIL), ("sec-fetch-site", "cross-site")],
    );
    assert_eq!(status(&app, read).await, StatusCode::OK);
    let cookie_read = request(Method::GET, &[("cookie", "id=x")]);
    assert_eq!(status(&app, cookie_read).await, StatusCode::OK);
    let same_origin_cookie = request(
        Method::POST,
        &[("cookie", "id=x"), ("origin", same_origin.as_str())],
    );
    assert_eq!(status(&app, same_origin_cookie).await, StatusCode::OK);
    assert_eq!(csrf_rejects(&app), 0);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_writes_without_origin_or_fetch_metadata_are_rejected() {
    let mut app = app(&[]).await;
    let cookie_write = request(Method::POST, &[("cookie", "id=x")]);
    assert_eq!(status(&app, cookie_write).await, StatusCode::FORBIDDEN);
    assert_eq!(csrf_rejects(&app), 1);
    let bearer_write = request(Method::POST, &[("authorization", "Bearer token")]);
    assert_eq!(status(&app, bearer_write).await, StatusCode::OK);
    assert_eq!(csrf_rejects(&app), 1);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_wildcard_origin_does_not_allow_cross_site_writes() {
    let mut app = app(&[("security.cors.allow_origins", json!(["*"]))]).await;
    let evil = request(Method::POST, &[("origin", EVIL)]);
    assert_eq!(status(&app, evil).await, StatusCode::FORBIDDEN);
    let read = app
        .http
        .clone()
        .oneshot(request(Method::GET, &[("origin", EVIL)]))
        .await
        .unwrap();
    assert_eq!(read.headers()["access-control-allow-origin"], "*");
    assert!(!read.headers().contains_key("vary"));
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn disabling_csrf_lets_cross_site_writes_through() {
    let mut app = app(&[("security.csrf.enabled", json!(false))]).await;
    let evil = request(
        Method::POST,
        &[("origin", EVIL), ("sec-fetch-site", "cross-site")],
    );
    assert_eq!(status(&app, evil).await, StatusCode::OK);
    let cookie_write = request(Method::POST, &[("cookie", "id=x")]);
    assert_eq!(status(&app, cookie_write).await, StatusCode::OK);
    assert_eq!(csrf_rejects(&app), 0);
    app.manager.shutdown().await.unwrap();
}
