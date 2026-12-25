use super::support::{from_peer, repository, secured};
use crate::security::{SecurityConfig, SecurityMetrics, TrustedProxyPolicy};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use kxed_core::ConfigLoader;
use serde_json::json;
use tower::ServiceExt;

const CSP: &str = "content-security-policy";
const FORWARDED_HEADER_IGNORE: &str = "kxed_security_forwarded_header_ignore_total";

#[test]
fn trusted_proxy_policy_defaults_to_unset_and_accepts_only_the_three_values() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.config::<SecurityConfig>().unwrap();
    assert_eq!(config.trusted_proxy.policy, TrustedProxyPolicy::Unset);
    for (value, policy) in [
        ("unset", TrustedProxyPolicy::Unset),
        ("peer", TrustedProxyPolicy::Peer),
        ("forwarded_headers", TrustedProxyPolicy::ForwardedHeaders),
    ] {
        let config = repository(&[("security.trusted_proxy.policy", json!(value))]);
        let section = config.config::<SecurityConfig>().unwrap();
        assert_eq!(section.trusted_proxy.policy, policy, "{value}");
    }
    let error = ConfigLoader::testing()
        .with_override("security.trusted_proxy.policy", "disabled")
        .unwrap()
        .load()
        .unwrap()
        .config::<SecurityConfig>()
        .err()
        .expect("an unsupported policy must fail closed")
        .to_string();
    for choice in ["unset", "peer", "forwarded_headers"] {
        assert!(error.contains(choice), "{error}");
    }
}

fn forwarded(header: &str, value: &str) -> Request<Body> {
    let request = Request::get("/").header(header, value).body(Body::empty());
    from_peer(request.unwrap(), [192, 0, 2, 9])
}

/// 按连接对端计 key 时转发头不改变限流 key：请求照常放行，只计数。
#[tokio::test]
async fn peer_keyed_policies_count_requests_that_carry_forwarded_headers() {
    for policy in ["unset", "peer"] {
        let config = repository(&[("security.trusted_proxy.policy", json!(policy))]);
        let routes = Router::new().route("/", get(|| async { "ok" }));
        let mut app = secured(config, routes, None).await;
        for (header, value) in [
            ("x-forwarded-for", "198.51.100.7"),
            ("x-real-ip", "198.51.100.7"),
            ("forwarded", "for=198.51.100.7"),
        ] {
            let response = app.http.clone().oneshot(forwarded(header, value)).await;
            assert_eq!(response.unwrap().status(), StatusCode::OK);
        }
        let plain = from_peer(
            Request::get("/").body(Body::empty()).unwrap(),
            [192, 0, 2, 9],
        );
        app.http.clone().oneshot(plain).await.unwrap();
        let metrics = app
            .manager
            .app_state()
            .require::<SecurityMetrics>()
            .unwrap();
        assert_eq!(metrics.forwarded_header_ignore_total(), 3, "{policy}");
        assert!(
            metrics
                .render_metrics()
                .contains(&format!("{FORWARDED_HEADER_IGNORE} 3\n"))
        );
        app.manager.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn forwarded_headers_policy_does_not_count_the_headers_it_trusts() {
    let config = repository(&[("security.trusted_proxy.policy", json!("forwarded_headers"))]);
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let mut app = secured(config, routes, None).await;
    let response = app
        .http
        .clone()
        .oneshot(forwarded("x-forwarded-for", "198.51.100.7"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let metrics = app
        .manager
        .app_state()
        .require::<SecurityMetrics>()
        .unwrap();
    assert_eq!(metrics.forwarded_header_ignore_total(), 0);
    assert!(SecurityMetrics::idle_metrics().contains(&format!("{FORWARDED_HEADER_IGNORE} 0\n")));
    app.manager.shutdown().await.unwrap();
}

/// 页面路由自带的 CSP（如 Livecell 放开脚本与 WebSocket）不被全局默认值覆盖，其他响应仍拿到全局值。
#[tokio::test]
async fn a_route_content_security_policy_is_kept_over_the_global_default() {
    let page = || async { ([(CSP, "default-src 'self'")], "page") };
    let routes = Router::new()
        .route("/page", get(page))
        .route("/", get(|| async { "ok" }));
    let mut app = secured(repository(&[]), routes, None).await;
    let request = |uri: &str| Request::get(uri).body(Body::empty()).unwrap();
    let page = app.http.clone().oneshot(request("/page")).await.unwrap();
    assert_eq!(page.headers()[CSP], "default-src 'self'");
    let plain = app.http.clone().oneshot(request("/")).await.unwrap();
    assert_eq!(
        plain.headers()[CSP],
        "default-src 'none'; frame-ancestors 'none'; base-uri 'none'"
    );
    app.manager.shutdown().await.unwrap();
}
