use super::support::{repository, secured};
use crate::{SecurityConfig, SecurityMetrics, SecurityRejectReason};
use axum::body::{Body, Bytes};
use axum::http::header::CONTENT_LENGTH;
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use serde_json::json;
use tower::ServiceExt;

const MAX_BODY_LIMIT: u64 = 1 << 30;
const MAX_FORWARDED_BYTES: usize = kxed_core::MAX_FORWARDED_HEADER_BYTES;
const MAX_RATE_KEY_BUCKETS: u64 = 65_536;

#[test]
fn configured_limits_accept_their_upper_bounds_and_reject_one_more() {
    for (path, max) in [
        ("security.max_body_bytes", MAX_BODY_LIMIT),
        (
            "security.trusted_proxy.rate_key_buckets",
            MAX_RATE_KEY_BUCKETS,
        ),
    ] {
        assert!(
            repository(&[(path, json!(max))])
                .config::<SecurityConfig>()
                .is_ok(),
            "{path} = {max}"
        );
        let error = repository(&[(path, json!(max + 1))])
            .config::<SecurityConfig>()
            .err()
            .expect("one above the bound fails");
        assert!(error.to_string().contains("must be between"), "{error}");
    }
}

fn post_body(bytes: usize) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(CONTENT_LENGTH, bytes.to_string())
        .body(Body::from(vec![b'b'; bytes]))
        .unwrap()
}

#[tokio::test]
async fn a_body_of_exactly_the_limit_reaches_the_handler() {
    let mut app = secured(
        repository(&[("security.max_body_bytes", json!(4))]),
        Router::new().route(
            "/",
            post(|body: Bytes| async move { body.len().to_string() }),
        ),
        None,
    )
    .await;
    let exact = app.http.clone().oneshot(post_body(4)).await.unwrap();
    assert_eq!(exact.status(), StatusCode::OK);
    let over = app.http.clone().oneshot(post_body(5)).await.unwrap();
    assert_eq!(over.status(), StatusCode::PAYLOAD_TOO_LARGE);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn extractors_follow_a_body_limit_above_the_axum_default() {
    const LIMIT: usize = 3 * 1024 * 1024;
    let mut app = secured(
        repository(&[("security.max_body_bytes", json!(LIMIT))]),
        Router::new().route(
            "/",
            post(|body: Bytes| async move { body.len().to_string() }),
        ),
        None,
    )
    .await;
    let large = app
        .http
        .clone()
        .oneshot(post_body(LIMIT * 5 / 6))
        .await
        .unwrap();
    assert_eq!(large.status(), StatusCode::OK);
    let over = app
        .http
        .clone()
        .oneshot(post_body(LIMIT + 1))
        .await
        .unwrap();
    assert_eq!(over.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();
    assert_eq!(metrics.reject_total(SecurityRejectReason::BodyLimit), 1);
    app.manager.shutdown().await.unwrap();
}

/// 只信任一层代理：左侧各项由客户端控制，换掉它们不能换出新的限流 key。
#[tokio::test]
async fn forwarded_keys_use_the_rightmost_x_forwarded_for_entry() {
    let mut app = secured(
        repository(&[
            ("security.rate_limit.requests_per_second", json!(1)),
            ("security.rate_limit.burst", json!(1)),
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            (
                "security.trusted_proxy.rate_key_buckets",
                json!(MAX_RATE_KEY_BUCKETS),
            ),
        ]),
        Router::new().route("/", get(|| async { "ok" })),
        None,
    )
    .await;
    let forwarded = |chain: &str| {
        Request::builder()
            .uri("/")
            .header("x-forwarded-for", chain)
            .body(Body::empty())
            .unwrap()
    };
    let first = app
        .http
        .clone()
        .oneshot(forwarded("192.0.2.1, 203.0.113.10"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let spoofed = app
        .http
        .clone()
        .oneshot(forwarded("192.0.2.99, 203.0.113.10"))
        .await
        .unwrap();
    assert_eq!(spoofed.status(), StatusCode::TOO_MANY_REQUESTS);
    let other = app
        .http
        .clone()
        .oneshot(forwarded("203.0.113.10, 198.51.100.20"))
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::OK);
    app.manager.shutdown().await.unwrap();
}

/// 字节预算覆盖全部来源 header 之和：`x-forwarded-for` 决定 key，`forwarded` 只用来补满预算。
fn forwarded_total(total: usize) -> Request<Body> {
    let address = "203.0.113.10";
    let prefix = "for=192.0.2.1;by=";
    let padding = "p".repeat(total - address.len() - prefix.len());
    Request::builder()
        .uri("/")
        .header("x-forwarded-for", address)
        .header("forwarded", format!("{prefix}{padding}"))
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn forwarded_headers_of_exactly_the_byte_budget_are_keyed_with_the_largest_bucket_table() {
    let mut app = secured(
        repository(&[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            (
                "security.trusted_proxy.rate_key_buckets",
                json!(MAX_RATE_KEY_BUCKETS),
            ),
        ]),
        Router::new().route("/", get(|| async { "ok" })),
        None,
    )
    .await;
    let exact = app
        .http
        .clone()
        .oneshot(forwarded_total(MAX_FORWARDED_BYTES))
        .await
        .unwrap();
    assert_eq!(exact.status(), StatusCode::OK);
    let over = app
        .http
        .clone()
        .oneshot(forwarded_total(MAX_FORWARDED_BYTES + 1))
        .await
        .unwrap();
    assert_eq!(over.status(), StatusCode::SERVICE_UNAVAILABLE);
    app.manager.shutdown().await.unwrap();
}
