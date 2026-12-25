use super::support::{TestApp, from_peer, repository, secured};
use crate::security::rate::{ClientKey, RateKeyFn};
use crate::security::route_rate::{self, RouteLimits};
use crate::security::{
    RouteRateLimitConfig, SecurityMetrics, SecurityRejectReason, TrustedProxyConfig,
    TrustedProxyPolicy,
};
use kxed_core::http::Body;
use kxed_core::http::Router;
use kxed_core::http::get;
use kxed_core::http::header::RETRY_AFTER;
use kxed_core::http::{HeaderMap, Request, Response, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;

const ALICE: [u8; 4] = [198, 51, 100, 1];
const BOB: [u8; 4] = [198, 51, 100, 2];

async fn app(overrides: &[(&str, Value)]) -> TestApp {
    let ok = || async { "ok" };
    let routes = Router::new()
        .route("/login", get(ok))
        .route("/login/totp", get(ok))
        .route("/loginx", get(ok))
        .route("/api/{section}", get(ok))
        .route("/api/{section}/{*rest}", get(ok))
        .route("/other", get(ok));
    secured(repository(overrides), routes, None).await
}

fn get_path(path: &str) -> Request<Body> {
    Request::builder().uri(path).body(Body::empty()).unwrap()
}

async fn send(app: &TestApp, path: &str, peer: [u8; 4]) -> Response<Body> {
    app.http.call_oneshot(from_peer(get_path(path), peer)).await
}

fn rate_rejects(app: &TestApp) -> u64 {
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();
    metrics.reject_total(SecurityRejectReason::RateLimit)
}

#[tokio::test]
async fn the_global_limit_is_keyed_by_the_connection_peer() {
    let mut app = app(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
    ])
    .await;
    assert_eq!(send(&app, "/other", ALICE).await.status(), StatusCode::OK);
    let limited = send(&app, "/other", ALICE).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    // bucket 按进程随机 hash 分配，65536 个 bucket 下两个对端撞到同一 bucket 的概率是 1/65536。
    assert_eq!(send(&app, "/other", BOB).await.status(), StatusCode::OK);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn requests_without_connect_info_share_one_key() {
    let mut app = app(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ])
    .await;
    let first = app.http.call_oneshot(get_path("/other")).await;
    assert_eq!(first.status(), StatusCode::OK);
    let second = app.http.call_oneshot(get_path("/login")).await;
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_route_tier_limits_its_prefix_per_peer_on_top_of_the_global_limit() {
    let mut app = app(&[
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
        (
            "security.rate_limit.routes",
            json!([{"path_prefix": "/login", "requests_per_second": 1, "burst": 1}]),
        ),
    ])
    .await;
    assert_eq!(send(&app, "/login", ALICE).await.status(), StatusCode::OK);
    let limited = send(&app, "/login", ALICE).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.headers()[RETRY_AFTER], "1");
    assert_eq!(limited.headers()["x-ratelimit-after"], "1");
    assert!(limited.headers().contains_key("x-content-type-options"));
    let nested = send(&app, "/login/totp", ALICE).await;
    assert_eq!(nested.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(rate_rejects(&app), 2);

    for path in ["/loginx", "/other", "/other", "/loginx"] {
        assert_eq!(
            send(&app, path, ALICE).await.status(),
            StatusCode::OK,
            "{path}"
        );
    }
    assert_eq!(send(&app, "/login", BOB).await.status(), StatusCode::OK);
    assert_eq!(rate_rejects(&app), 2);
    app.manager.shutdown().await.unwrap();
}

/// 每分钟一档的限额：用完后 `Retry-After` 是周期量级，而不是每秒档的 1 秒。
#[tokio::test]
async fn a_per_minute_route_tier_waits_for_its_period() {
    let mut app = app(&[(
        "security.rate_limit.routes",
        json!([{"path_prefix": "/login", "requests_per_minute": 1, "burst": 1}]),
    )])
    .await;
    assert_eq!(send(&app, "/login", ALICE).await.status(), StatusCode::OK);
    let limited = send(&app, "/login", ALICE).await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = limited.headers()[RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(wait > 30, "{wait}");
    app.manager.shutdown().await.unwrap();
}

/// `rate_key_buckets` 只约束全局档：只有一个 bucket 时全局额度共用，分档仍按来源各自计数。
#[tokio::test]
async fn route_tiers_count_each_source_even_when_global_buckets_collide() {
    let mut app = app(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(2)),
        ("security.trusted_proxy.rate_key_buckets", json!(1)),
        (
            "security.rate_limit.routes",
            json!([{"path_prefix": "/login", "requests_per_hour": 1, "burst": 1}]),
        ),
    ])
    .await;
    assert_eq!(send(&app, "/login", ALICE).await.status(), StatusCode::OK);
    assert_eq!(send(&app, "/login", BOB).await.status(), StatusCode::OK);
    assert_eq!(
        send(&app, "/other", ALICE).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the single global bucket is shared"
    );
    app.manager.shutdown().await.unwrap();
}

/// 主表与溢出表各只容一个 key，每分钟 2 次的 `/login` 档。
fn single_key_tier(metrics: &SecurityMetrics, custom: Option<Arc<RateKeyFn>>) -> Router {
    let route = json!({"path_prefix": "/login", "requests_per_minute": 2, "burst": 2});
    let route: RouteRateLimitConfig = serde_json::from_value(route).unwrap();
    let proxy = TrustedProxyConfig {
        policy: TrustedProxyPolicy::Peer,
        rate_key_buckets: 4096,
        cidrs: Vec::new(),
        client_ip_header: None,
        trust_forwarded_host: false,
        origin_secret_header: None,
        origin_secret: None,
        origin_secrets: Vec::new(),
    };
    let limits =
        RouteLimits::with_capacity(&[route], ClientKey::new(&proxy, custom), metrics.clone(), 1)
            .unwrap()
            .unwrap();
    Router::new().route("/login", get(|| async { "ok" })).layer(
        crate::security::guards::GuardLayer::new(route_rate::RouteRate(limits)),
    )
}

/// 主表满时新来源按 /48 共用同额度的溢出计数；溢出表也满时才回 503，已在主表的来源照常计数。
#[tokio::test]
async fn a_full_route_tier_counts_new_ipv6_sources_by_their_48() {
    const FIRST: [u16; 8] = [0x2001, 0xdb8, 0, 1, 0, 0, 0, 1];
    const NEIGHBOUR: [u16; 8] = [0x2001, 0xdb8, 0, 2, 0, 0, 0, 1];
    const SAME_48: [u16; 8] = [0x2001, 0xdb8, 0, 3, 0, 0, 0, 1];
    const OTHER_48: [u16; 8] = [0x2001, 0xdb8, 1, 1, 0, 0, 0, 1];
    let metrics = SecurityMetrics::default();
    let router = single_key_tier(&metrics, None);
    let send = |peer: [u16; 8]| {
        let router = router.clone();
        async move {
            router
                .call_oneshot(from_peer(get_path("/login"), peer))
                .await
        }
    };
    assert_eq!(send(FIRST).await.status(), StatusCode::OK);
    assert_eq!(send(NEIGHBOUR).await.status(), StatusCode::OK);
    assert_eq!(send(SAME_48).await.status(), StatusCode::OK);
    assert_eq!(
        send(NEIGHBOUR).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "one /48 shares the overflow quota"
    );
    let full = send(OTHER_48).await;
    assert_eq!(full.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(full.headers()[RETRY_AFTER], "1");
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 1);
    assert_eq!(send(FIRST).await.status(), StatusCode::OK);
    assert_eq!(send(FIRST).await.status(), StatusCode::TOO_MANY_REQUESTS);
}

/// IPv4 的溢出口径是 /24：同一 /24 的新来源共用一份溢出额度，按 /32 聚合时第三个地址会因溢出表满回 503。
#[tokio::test]
async fn a_full_route_tier_counts_new_ipv4_sources_by_their_24() {
    const SAME_24: [u8; 4] = [198, 51, 100, 3];
    const ANOTHER_SAME_24: [u8; 4] = [198, 51, 100, 4];
    let metrics = SecurityMetrics::default();
    let router = single_key_tier(&metrics, None);
    let send = |peer: [u8; 4]| {
        let router = router.clone();
        async move {
            router
                .call_oneshot(from_peer(get_path("/login"), peer))
                .await
        }
    };
    assert_eq!(send(ALICE).await.status(), StatusCode::OK);
    assert_eq!(send(BOB).await.status(), StatusCode::OK);
    assert_eq!(send(SAME_24).await.status(), StatusCode::OK);
    assert_eq!(
        send(ANOTHER_SAME_24).await.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "one /24 shares the overflow quota"
    );
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 0);
    let full = send([203, 0, 113, 1]).await;
    assert_eq!(full.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 1);
}

/// `with_rate_limit_key` 给的 key 没有网段，不进溢出表：主表满时新 key 直接回 503，已在主表的 key 照常计数。
#[tokio::test]
async fn a_full_route_tier_rejects_new_custom_keys_with_503() {
    let user: Arc<RateKeyFn> = Arc::new(|headers: &HeaderMap| {
        headers
            .get("x-user")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    });
    let metrics = SecurityMetrics::default();
    let router = single_key_tier(&metrics, Some(user));
    let send = |user: &'static str| {
        let router = router.clone();
        async move {
            let request = Request::builder()
                .uri("/login")
                .header("x-user", user)
                .body(Body::empty())
                .unwrap();
            router.call_oneshot(request).await
        }
    };
    assert_eq!(send("alice").await.status(), StatusCode::OK);
    let full = send("bob").await;
    assert_eq!(full.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(full.headers()[RETRY_AFTER], "1");
    assert_eq!(metrics.reject_total(SecurityRejectReason::RateBackend), 1);
    assert_eq!(send("alice").await.status(), StatusCode::OK);
    assert_eq!(send("alice").await.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_route_tier_matches_the_decoded_path_like_auth_and_authz() {
    let mut app = app(&[
        ("security.trusted_proxy.rate_key_buckets", json!(65_536)),
        (
            "security.rate_limit.routes",
            json!([{"path_prefix": "/api/admin", "requests_per_second": 1, "burst": 1}]),
        ),
    ])
    .await;
    assert_eq!(
        send(&app, "/api/admin", ALICE).await.status(),
        StatusCode::OK
    );
    for path in ["/api/%61dmin", "/api/admi%6E"] {
        let limited = send(&app, path, ALICE).await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS, "{path}");
    }
    assert_eq!(
        send(&app, "/api/%61dmin", BOB).await.status(),
        StatusCode::OK
    );
    let undecodable = send(&app, "/api/admin/%2e%2e", ALICE).await;
    assert_eq!(undecodable.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        send(&app, "/api/%61dminx", ALICE).await.status(),
        StatusCode::OK
    );
    assert_eq!(rate_rejects(&app), 3);
    app.manager.shutdown().await.unwrap();
}
