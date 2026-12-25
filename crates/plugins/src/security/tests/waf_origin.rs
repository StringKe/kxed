use super::support::{TestApp, body_text, from_peer, repository, secured};
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::get;
use kxed_core::ClientIp;
use serde_json::json;
use std::net::IpAddr;
use tower::ServiceExt;

const TEST_SECRET: &str = "origin-secret-token-2026-abcdef";

fn echo_ip() -> Router {
    Router::new().route(
        "/",
        get(|ClientIp(ip): ClientIp| async move { ip.to_string() }),
    )
}

async fn call(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (status, body_text(response.into_body()).await)
}

fn metrics(app: &TestApp) -> std::sync::Arc<SecurityMetrics> {
    app.manager
        .app_state()
        .require::<SecurityMetrics>()
        .unwrap()
}

/// 可信代理携带 `CF-Connecting-IP` 时解析该头并用于限流；缺失该头但携带其他转发头时 fail-closed 返回 503。
#[tokio::test]
async fn trusted_proxy_enforces_custom_client_ip_header_and_fails_closed_when_absent() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        (
            "security.trusted_proxy.client_ip_header",
            json!("CF-Connecting-IP"),
        ),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ]);
    let mut app = secured(config, echo_ip(), None).await;

    // 即使 X-Forwarded-For 带有不同地址，仍优先读取 CF-Connecting-IP。
    let first = from_peer(
        Request::get("/")
            .header("cf-connecting-ip", "203.0.113.42")
            .header("x-forwarded-for", "198.51.100.9, 10.0.0.5")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([10, 0, 0, 2]),
    );
    assert_eq!(
        call(&app.http, first).await,
        (StatusCode::OK, "203.0.113.42".into())
    );

    // 同一真实客户端再次请求命中限流。
    let repeat = from_peer(
        Request::get("/")
            .header("CF-Connecting-IP", "203.0.113.42")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([10, 0, 0, 3]),
    );
    assert_eq!(
        call(&app.http, repeat).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );

    // 配置了 client_ip_header 但仅携带 X-Forwarded-For 时严格 fail-closed，不回退到 XFF。
    let missing = from_peer(
        Request::get("/")
            .header("x-forwarded-for", "198.51.100.77, 10.0.0.5")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([10, 0, 0, 2]),
    );
    assert_eq!(
        call(&app.http, missing).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        metrics(&app).reject_total(SecurityRejectReason::ForwardedHeader),
        1
    );

    // 未配 cidrs（单跳可信代理）同样支持自定义客户端 IP 头与 IPv6。
    app.manager.shutdown().await.unwrap();
    let single_hop = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        (
            "security.trusted_proxy.client_ip_header",
            json!("Ali-CDN-Real-IP"),
        ),
    ]);
    let mut app = secured(single_hop, echo_ip(), None).await;
    let ipv6_req = from_peer(
        Request::get("/")
            .header("Ali-CDN-Real-IP", "2001:db8::1")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([10, 0, 0, 9]),
    );
    assert_eq!(
        call(&app.http, ipv6_req).await,
        (StatusCode::OK, "2001:db8::1".into())
    );
    app.manager.shutdown().await.unwrap();
}

/// 可信代理携带格式非法或多值 `client_ip_header` 时 fail-closed 返回 503，不回退到 XFF。
#[tokio::test]
async fn malformed_or_duplicate_custom_client_ip_header_fails_closed() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        (
            "security.trusted_proxy.client_ip_header",
            json!("EO-Connecting-IP"),
        ),
    ]);
    let mut app = secured(config, echo_ip(), None).await;

    let malformed = from_peer(
        Request::get("/")
            .header("eo-connecting-ip", "203.0.113.1, 203.0.113.2")
            .header("x-forwarded-for", "198.51.100.5")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([10, 0, 0, 2]),
    );
    assert_eq!(
        call(&app.http, malformed).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );

    let duplicate = from_peer(
        Request::get("/")
            .header("eo-connecting-ip", "203.0.113.1")
            .header("eo-connecting-ip", "203.0.113.2")
            .header("x-forwarded-for", "198.51.100.5")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([10, 0, 0, 2]),
    );
    assert_eq!(
        call(&app.http, duplicate).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        metrics(&app).reject_total(SecurityRejectReason::ForwardedHeader),
        2
    );
    app.manager.shutdown().await.unwrap();
}

/// 非可信对端伪造 `CF-Connecting-IP` 被完全忽略，按连接对端 IP 识别并计数告警。
#[tokio::test]
async fn untrusted_peer_spoofing_custom_client_ip_header_is_ignored() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        (
            "security.trusted_proxy.client_ip_header",
            json!("CF-Connecting-IP"),
        ),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ]);
    let mut app = secured(config, echo_ip(), None).await;

    let spoofed_a = from_peer(
        Request::get("/")
            .header("CF-Connecting-IP", "203.0.113.10")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([192, 0, 2, 9]),
    );
    assert_eq!(
        call(&app.http, spoofed_a).await,
        (StatusCode::OK, "192.0.2.9".into())
    );

    // 换一个伪造 IP 仍然命中对端 192.0.2.9 的限流。
    let spoofed_b = from_peer(
        Request::get("/")
            .header("CF-Connecting-IP", "203.0.113.11")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from([192, 0, 2, 9]),
    );
    assert_eq!(
        call(&app.http, spoofed_b).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(metrics(&app).forwarded_header_ignore_total(), 2);
    app.manager.shutdown().await.unwrap();
}

/// 回源秘钥正确时放行并在进入 handler 前剥离敏感请求头；缺失、错误或多值均返回 403 且不泄露秘钥原文。
#[tokio::test]
async fn origin_secret_allows_matching_header_and_rejects_missing_or_wrong_without_leaking() {
    let config = repository(&[
        (
            "security.trusted_proxy.origin_secret_header",
            json!("X-Origin-Verify"),
        ),
        ("security.trusted_proxy.origin_secret", json!(TEST_SECRET)),
    ]);
    let routes = Router::new().route(
        "/",
        get(|headers: HeaderMap| async move {
            if headers.contains_key("x-origin-verify") {
                "leaked-header"
            } else {
                "stripped-ok"
            }
        }),
    );
    let mut app = secured(config, routes, None).await;

    let valid = Request::get("/")
        .header("x-origin-verify", TEST_SECRET)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        call(&app.http, valid).await,
        (StatusCode::OK, "stripped-ok".into())
    );

    for (label, request) in [
        ("missing", Request::get("/").body(Body::empty()).unwrap()),
        (
            "wrong",
            Request::get("/")
                .header("x-origin-verify", "wrong-secret-token-2026-abcdef")
                .body(Body::empty())
                .unwrap(),
        ),
        (
            "short",
            Request::get("/")
                .header("x-origin-verify", "short")
                .body(Body::empty())
                .unwrap(),
        ),
        (
            "duplicate",
            Request::get("/")
                .header("x-origin-verify", TEST_SECRET)
                .header("x-origin-verify", TEST_SECRET)
                .body(Body::empty())
                .unwrap(),
        ),
    ] {
        let response = app.http.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{label}");
        assert!(
            response.headers().contains_key("x-content-type-options"),
            "{label}: rejection must keep security response headers"
        );
        let body = body_text(response.into_body()).await;
        assert!(
            body.contains("\"http_origin_verification_failed\""),
            "{label}: {body}"
        );
        assert!(
            !body.contains(TEST_SECRET),
            "{label}: response must not leak origin_secret"
        );
    }

    let m = metrics(&app);
    assert_eq!(m.reject_total(SecurityRejectReason::OriginSecret), 4);
    assert!(
        m.render_metrics()
            .contains("kxed_security_reject_total{reason=\"origin_secret\"} 4\n")
    );
    app.manager.shutdown().await.unwrap();
}

/// 多值 `origin_secrets` 零停机双密钥轮换（以及与 `origin_secret` 并存合并去重）：新旧均通、第三值拒绝，且放行前剥离敏感头。
#[tokio::test]
async fn origin_secrets_support_zero_downtime_rotation_and_strip_header() {
    let old_secret = "old-origin-secret-2026-aaaaaa";
    let new_secret = "new-origin-secret-2026-bbbbbb";
    let third_secret = "third-origin-secret-2026-cccc";

    let routes = || {
        Router::new().route(
            "/",
            get(|headers: HeaderMap| async move {
                if headers.contains_key("x-origin-verify") {
                    "leaked"
                } else {
                    "ok"
                }
            }),
        )
    };

    // 仅配置 origin_secrets 双值轮换。
    let rotation_cfg = repository(&[
        (
            "security.trusted_proxy.origin_secret_header",
            json!("X-Origin-Verify"),
        ),
        (
            "security.trusted_proxy.origin_secrets",
            json!([old_secret, new_secret]),
        ),
    ]);
    let mut app = secured(rotation_cfg, routes(), None).await;
    for secret in [old_secret, new_secret] {
        let req = Request::get("/")
            .header("x-origin-verify", secret)
            .body(Body::empty())
            .unwrap();
        assert_eq!(call(&app.http, req).await, (StatusCode::OK, "ok".into()));
    }
    let rejected = Request::get("/")
        .header("x-origin-verify", third_secret)
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&app.http, rejected).await.0, StatusCode::FORBIDDEN);
    app.manager.shutdown().await.unwrap();

    // origin_secret 与 origin_secrets 并存时合并去重校验。
    let mixed_cfg = repository(&[
        (
            "security.trusted_proxy.origin_secret_header",
            json!("X-Origin-Verify"),
        ),
        ("security.trusted_proxy.origin_secret", json!(old_secret)),
        (
            "security.trusted_proxy.origin_secrets",
            json!([old_secret, new_secret]),
        ),
    ]);
    let mut app = secured(mixed_cfg, routes(), None).await;
    for secret in [old_secret, new_secret] {
        let req = Request::get("/")
            .header("x-origin-verify", secret)
            .body(Body::empty())
            .unwrap();
        assert_eq!(call(&app.http, req).await, (StatusCode::OK, "ok".into()));
    }
    let rejected = Request::get("/")
        .header("x-origin-verify", third_secret)
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&app.http, rejected).await.0, StatusCode::FORBIDDEN);
    app.manager.shutdown().await.unwrap();
}
