//! 真实 `SecurityPlugin` 在 `Security` stage 拒绝的 429、CSRF 403 与请求体超限 413，经外层 `ErrorPages` 换成模板页，`Retry-After` 保留。

use crate::support::Fixture;
use axum::body::Body;
use axum::http::header::{ACCEPT, CONTENT_TYPE, HOST, ORIGIN, RETRY_AFTER};
use axum::http::{Method, Request, Response, StatusCode};
use axum::routing::get;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::RunningPluginHarness;
use kxed_plugins::security::SecurityPlugin;
use kxed_plugins::templates::TemplatesPlugin;
use serde_json::json;
use tower::ServiceExt;

const BROWSER: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

async fn boot(overrides: &[(&str, serde_json::Value)]) -> (Fixture, RunningPluginHarness) {
    let fixture = Fixture::new(&[]);
    std::fs::create_dir(fixture.dir().join("errors")).unwrap();
    fixture.write(
        "errors/4xx.html",
        "<h1>{{ status }} page</h1><p>{{ code }}</p>",
    );
    let mut harness = fixture.harness();
    for (path, value) in overrides {
        harness = harness.config_override(path, value.clone());
    }
    let routes = Router::new().route(
        "/",
        get(|| async { "read" }).post(|body: String| async move { body }),
    );
    let running = harness
        .plugin(SecurityPlugin::new())
        .plugin(TemplatesPlugin::new().with_error_pages("errors"))
        .boot_http(routes, None)
        .await
        .unwrap();
    (fixture, running)
}

async fn send(running: &RunningPluginHarness, request: Request<Body>) -> Response<Body> {
    running.http().unwrap().oneshot(request).await.unwrap()
}

fn browser(method: Method) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri("/")
        .header(HOST, "app.example:8080")
        .header(ACCEPT, BROWSER)
}

async fn body(response: Response<Body>) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn a_security_rate_limit_rejection_renders_the_page_and_keeps_retry_after() {
    let (_fixture, mut running) = boot(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ])
    .await;

    let first = send(&running, browser(Method::GET).body(Body::empty()).unwrap()).await;
    let limited = send(&running, browser(Method::GET).body(Body::empty()).unwrap()).await;
    let first_status = first.status();
    let (status, headers) = (limited.status(), limited.headers().clone());
    let page = body(limited).await;
    running.shutdown().await.unwrap();

    assert_eq!(first_status, StatusCode::OK);
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
    assert!(headers.contains_key(RETRY_AFTER), "{headers:?}");
    assert!(page.starts_with("<h1>429 page</h1>"), "{page}");
}

#[tokio::test]
async fn a_security_csrf_rejection_renders_the_page() {
    let (_fixture, mut running) = boot(&[]).await;

    let request = browser(Method::POST)
        .header(ORIGIN, "https://evil.example")
        .body(Body::empty())
        .unwrap();
    let rejected = send(&running, request).await;
    let (status, headers) = (rejected.status(), rejected.headers().clone());
    let page = body(rejected).await;
    running.shutdown().await.unwrap();

    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
    assert!(page.starts_with("<h1>403 page</h1>"), "{page}");
}

/// `security.max_body_bytes` 的 413 出自 Security stage 之内，与 host 准入层的 413 不同，同样换页。
#[tokio::test]
async fn a_security_body_limit_rejection_renders_the_page() {
    let (_fixture, mut running) = boot(&[("security.max_body_bytes", json!(8))]).await;

    let request = browser(Method::POST)
        .body(Body::from("a body longer than eight bytes"))
        .unwrap();
    let rejected = send(&running, request).await;
    let (status, headers) = (rejected.status(), rejected.headers().clone());
    let page = body(rejected).await;
    running.shutdown().await.unwrap();

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
    assert!(page.starts_with("<h1>413 page</h1>"), "{page}");
}
