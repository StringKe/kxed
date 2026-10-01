use super::support::{body_text, repository, secured};
use axum::body::{Body, Bytes};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_REQUEST_METHOD, AUTHORIZATION, CONTENT_LENGTH, ORIGIN, RETRY_AFTER, SET_COOKIE,
};
use axum::http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use serde_json::json;
use std::time::Duration;
use tower::ServiceExt;

const HSTS: &str = "strict-transport-security";
const CSP: &str = "content-security-policy";
const XCTO: &str = "x-content-type-options";
const REFERRER: &str = "referrer-policy";

async fn sensitive_headers(headers: HeaderMap) -> Response<Body> {
    let marked = headers
        .get(AUTHORIZATION)
        .is_some_and(HeaderValue::is_sensitive);
    let mut response = Response::new(Body::from(marked.to_string()));
    response
        .headers_mut()
        .insert(SET_COOKIE, HeaderValue::from_static("id=secret"));
    response
        .headers_mut()
        .insert(HSTS, HeaderValue::from_static("max-age=0"));
    response
}

#[tokio::test]
async fn response_policy_overrides_handlers_and_marks_secrets() {
    let mut app = secured(
        repository(&[]),
        Router::new().route("/", get(sensitive_headers)),
        None,
    )
    .await;
    let request = Request::builder()
        .uri("/")
        .header(AUTHORIZATION, "Bearer secret")
        .body(Body::empty())
        .unwrap();
    let response = app.http.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[HSTS],
        "max-age=31536000; includeSubDomains"
    );
    assert_eq!(
        response.headers()[CSP],
        "default-src 'none'; frame-ancestors 'none'; base-uri 'none'"
    );
    assert_eq!(response.headers()[XCTO], "nosniff");
    assert_eq!(response.headers()[REFERRER], "no-referrer");
    assert!(response.headers()[SET_COOKIE].is_sensitive());
    assert_eq!(body_text(response.into_body()).await, "true");
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn route_referrer_policy_takes_precedence_over_the_global_default() {
    let repository = repository(&[(
        "security.headers.referrer_policy",
        json!("strict-origin-when-cross-origin"),
    )]);
    let strict = || async { ([(REFERRER, "no-referrer")], "account") };
    let mut app = secured(
        repository,
        Router::new()
            .route("/account", get(strict))
            .route("/", get(|| async { "ok" })),
        None,
    )
    .await;
    let account = app.http.clone().oneshot(request("/account")).await.unwrap();
    assert_eq!(account.headers()[REFERRER], "no-referrer");
    let plain = app.http.oneshot(request("/")).await.unwrap();
    assert_eq!(plain.headers()[REFERRER], "strict-origin-when-cross-origin");
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn body_limit_and_timeout_return_framework_responses() {
    let mut body_app = secured(
        repository(&[("security.body_limit_bytes", json!(4))]),
        Router::new().route("/", post(|_: Bytes| async { "accepted" })),
        None,
    )
    .await;
    let oversized = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(CONTENT_LENGTH, "5")
        .body(Body::from("12345"))
        .unwrap();
    let response = body_app.http.oneshot(oversized).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(response.headers().contains_key(HSTS));
    body_app.manager.shutdown().await.unwrap();

    let mut timeout_app = secured(
        repository(&[("security.request_timeout_ms", json!(1))]),
        Router::new().route(
            "/",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                "late"
            }),
        ),
        None,
    )
    .await;
    let response = timeout_app
        .http
        .oneshot(Request::new(Body::empty()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.headers().contains_key(HSTS));
    timeout_app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn cors_allows_only_the_configured_origin() {
    let repository = repository(&[
        (
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        ),
        ("security.cors.allow_credentials", json!(true)),
    ]);
    let mut app = secured(
        repository,
        Router::new().route("/", get(|| async { "ok" })),
        None,
    )
    .await;

    let allowed = app
        .http
        .clone()
        .oneshot(origin_request(Method::GET, "https://client.example"))
        .await
        .unwrap();
    assert_eq!(
        allowed.headers()[ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    assert_eq!(allowed.headers()[ACCESS_CONTROL_ALLOW_CREDENTIALS], "true");

    let denied = app
        .http
        .clone()
        .oneshot(origin_request(Method::GET, "https://attacker.example"))
        .await
        .unwrap();
    assert!(!denied.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN));

    let preflight = Request::builder()
        .method(Method::OPTIONS)
        .uri("/")
        .header(ORIGIN, "https://client.example")
        .header(ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .body(Body::empty())
        .unwrap();
    let preflight = app.http.oneshot(preflight).await.unwrap();
    assert!(preflight.status().is_success());
    assert_eq!(
        preflight.headers()[ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    assert!(preflight.headers()[ACCESS_CONTROL_ALLOW_METHODS]
        .to_str()
        .unwrap()
        .contains("POST"));
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn rate_limit_is_bounded_and_operations_bypass_the_public_graph() {
    let repository = repository(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ]);
    let mut app = secured(
        repository,
        Router::new().route("/business", get(|| async { "business" })),
        None,
    )
    .await;
    let router = app
        .http
        .merge(Router::new().route("/healthz", get(|| async { "ok" })));
    for _ in 0..2 {
        let response = router.clone().oneshot(request("/healthz")).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key(HSTS));
    }
    let first = router.clone().oneshot(request("/business")).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let limited = router.oneshot(request("/business")).await.unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.headers()[RETRY_AFTER], "1");
    assert!(limited.headers().contains_key(HSTS));
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_sub_second_rate_limit_wait_is_rounded_up_to_one_second() {
    let repository = repository(&[
        ("security.rate_limit.requests_per_second", json!(10)),
        ("security.rate_limit.burst", json!(1)),
    ]);
    let mut app = secured(
        repository,
        Router::new().route("/", get(|| async { "ok" })),
        None,
    )
    .await;
    let first = app.http.clone().oneshot(request("/")).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let limited = app.http.clone().oneshot(request("/")).await.unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.headers()[RETRY_AFTER], "1");
    assert_eq!(limited.headers()["x-ratelimit-after"], "1");
    assert_eq!(
        body_text(limited.into_body()).await,
        "Too Many Requests! Wait for 1s"
    );
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn forwarded_rate_keys_fail_closed_and_have_a_fixed_bucket_bound() {
    let repository = repository(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.rate_key_buckets", json!(1)),
    ]);
    let mut app = secured(
        repository,
        Router::new().route("/", get(|| async { "ok" })),
        None,
    )
    .await;
    let unavailable = app.http.clone().oneshot(request("/")).await.unwrap();
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);

    let oversized = forwarded_request(&"1".repeat(2_049));
    assert_eq!(
        app.http.clone().oneshot(oversized).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let first = forwarded_request("203.0.113.10");
    assert_eq!(
        app.http.clone().oneshot(first).await.unwrap().status(),
        StatusCode::OK
    );
    let second = forwarded_request("198.51.100.20");
    assert_eq!(
        app.http.clone().oneshot(second).await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    app.manager.shutdown().await.unwrap();
}

fn request(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn origin_request(method: Method, origin: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri("/")
        .header(ORIGIN, origin)
        .body(Body::empty())
        .unwrap()
}

fn forwarded_request(address: &str) -> Request<Body> {
    Request::builder()
        .uri("/")
        .header("x-forwarded-for", address)
        .body(Body::empty())
        .unwrap()
}
