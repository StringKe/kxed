use super::support::{body_text, from_peer, repository, secured};
use crate::security::SecurityMetrics;
use axum::Router;
use axum::body::Body;
use axum::http::header::{CONNECTION, COOKIE, HOST, LOCATION, ORIGIN, UPGRADE};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use kxed_core::RequestOrigin;
use serde_json::json;
use std::net::IpAddr;
use tower::ServiceExt;

const TRUSTED_PEER: [u8; 4] = [10, 0, 0, 2];
const UNTRUSTED_PEER: [u8; 4] = [192, 0, 2, 9];
const ORIGIN_SECRET: &str = "trusted-edge-origin-secret-2026";

fn test_router() -> Router {
    Router::new()
        .route(
            "/origin",
            get(|origin: RequestOrigin| async move { origin.resolve_path("/callback") }),
        )
        .route("/_livecell", post(|| async { "livecell-ok" }))
        .route("/form", post(|| async { "form-ok" }))
        .route("/ws", get(|| async { "ws-ok" }))
}

fn ws_request(
    peer: [u8; 4],
    host: &str,
    forwarded_host: Option<&str>,
    origin: &str,
) -> Request<Body> {
    let mut builder = Request::get("/ws")
        .header(HOST, host)
        .header("x-forwarded-for", "203.0.113.7")
        .header("x-forwarded-proto", "https")
        .header(ORIGIN, origin)
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket");
    if let Some(fh) = forwarded_host {
        builder = builder.header("x-forwarded-host", fh);
    }
    from_peer(builder.body(Body::empty()).unwrap(), IpAddr::from(peer))
}

fn post_request(
    uri: &str,
    peer: [u8; 4],
    host: &str,
    forwarded_host: Option<&str>,
    origin: &str,
) -> Request<Body> {
    let mut builder = Request::post(uri)
        .header(HOST, host)
        .header("x-forwarded-for", "203.0.113.7")
        .header("x-forwarded-proto", "https")
        .header(COOKIE, "sid=1")
        .header(ORIGIN, origin);
    if let Some(fh) = forwarded_host {
        builder = builder.header("x-forwarded-host", fh);
    }
    from_peer(builder.body(Body::empty()).unwrap(), IpAddr::from(peer))
}

/// 默认关闭 `trust_forwarded_host` 时绝不采信 `X-Forwarded-Host`（RequestOrigin、POST 与 WS 握手均按 Host 判定）。
#[tokio::test]
async fn default_disabled_ignores_x_forwarded_host_across_origin_csrf_and_ws() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
    ]);
    let mut app = secured(config, test_router(), None).await;

    let origin_req = from_peer(
        Request::get("/origin")
            .header(HOST, "origin.internal:8080")
            .header("x-forwarded-for", "203.0.113.7")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-host", "app.example.com")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from(TRUSTED_PEER),
    );
    let resp = app.http.clone().oneshot(origin_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        body_text(resp.into_body()).await,
        "https://origin.internal:8080/callback"
    );

    let post_req = post_request(
        "/_livecell",
        TRUSTED_PEER,
        "origin.internal:8080",
        Some("app.example.com"),
        "https://app.example.com",
    );
    assert_eq!(
        app.http.clone().oneshot(post_req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let ws_req = ws_request(
        TRUSTED_PEER,
        "origin.internal:8080",
        Some("app.example.com"),
        "https://app.example.com",
    );
    assert_eq!(
        app.http.clone().oneshot(ws_req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    app.manager.shutdown().await.unwrap();
}

/// 未授信 IP 伪造 `X-Forwarded-Host` 时绝不采信：POST/WS 拒绝（403），`RequestOrigin` 仍读 `Host` 并计入忽略指标。
#[tokio::test]
async fn untrusted_peer_spoofing_x_forwarded_host_is_refused() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        ("security.trusted_proxy.trust_forwarded_host", json!(true)),
    ]);
    let mut app = secured(config, test_router(), None).await;

    let origin_req = from_peer(
        Request::get("/origin")
            .header(HOST, "origin.internal")
            .header("x-forwarded-host", "evil.example.com")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from(UNTRUSTED_PEER),
    );
    let resp = app.http.clone().oneshot(origin_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        body_text(resp.into_body()).await,
        "http://origin.internal/callback"
    );
    let metrics = app
        .manager
        .app_state()
        .require::<SecurityMetrics>()
        .unwrap();
    assert_eq!(metrics.forwarded_header_ignore_total(), 1);

    let post_req = post_request(
        "/_livecell",
        UNTRUSTED_PEER,
        "origin.internal",
        Some("app.example.com"),
        "https://app.example.com",
    );
    assert_eq!(
        app.http.clone().oneshot(post_req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let ws_req = ws_request(
        UNTRUSTED_PEER,
        "origin.internal",
        Some("app.example.com"),
        "https://app.example.com",
    );
    assert_eq!(
        app.http.clone().oneshot(ws_req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    app.manager.shutdown().await.unwrap();
}

/// 授信代理（含 `origin_secrets` 校验通过）下采信 `X-Forwarded-Host`，统一贯通 `RequestOrigin`、表单/`/_livecell` POST、WS CSWSH 与 HTTPS 重定向；重复或畸形头 fail-closed 返回 400 `http_invalid_host`。
#[tokio::test]
async fn trusted_proxy_accepts_valid_forwarded_host_and_rejects_malformed_or_cswsh() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        ("security.trusted_proxy.trust_forwarded_host", json!(true)),
        (
            "security.trusted_proxy.origin_secret_header",
            json!("X-Origin-Verify"),
        ),
        (
            "security.trusted_proxy.origin_secrets",
            json!([ORIGIN_SECRET]),
        ),
        ("security.trusted_hosts", json!(["app.example.com"])),
        ("security.https_redirect.enabled", json!(true)),
    ]);
    let mut app = secured(config, test_router(), None).await;

    // 1. RequestOrigin 采信 X-Forwarded-Host 生成链接。
    let origin_req = from_peer(
        Request::get("/origin")
            .header(HOST, "origin.internal:8080")
            .header("x-origin-verify", ORIGIN_SECRET)
            .header("x-forwarded-for", "203.0.113.7")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-host", "app.example.com")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from(TRUSTED_PEER),
    );
    let resp = app.http.clone().oneshot(origin_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        body_text(resp.into_body()).await,
        "https://app.example.com/callback"
    );

    // 2. HTTPS 重定向同样使用受信任的 X-Forwarded-Host。
    let redirect_req = from_peer(
        Request::get("/origin?next=1")
            .header(HOST, "origin.internal:8080")
            .header("x-origin-verify", ORIGIN_SECRET)
            .header("x-forwarded-proto", "http")
            .header("x-forwarded-host", "app.example.com")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from(TRUSTED_PEER),
    );
    let resp = app.http.clone().oneshot(redirect_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(
        resp.headers().get(LOCATION).unwrap(),
        "https://app.example.com/origin?next=1"
    );

    // 3. 表单与 /_livecell POST 在 Origin 与 X-Forwarded-Host 匹配时放行，跨站拒绝。
    for path in ["/form", "/_livecell"] {
        let mut ok_req = post_request(
            path,
            TRUSTED_PEER,
            "origin.internal:8080",
            Some("app.example.com"),
            "https://app.example.com",
        );
        ok_req
            .headers_mut()
            .insert("x-origin-verify", ORIGIN_SECRET.parse().unwrap());
        assert_eq!(
            app.http.clone().oneshot(ok_req).await.unwrap().status(),
            StatusCode::OK,
            "{path}"
        );

        let mut evil_req = post_request(
            path,
            TRUSTED_PEER,
            "origin.internal:8080",
            Some("app.example.com"),
            "https://evil.example",
        );
        evil_req
            .headers_mut()
            .insert("x-origin-verify", ORIGIN_SECRET.parse().unwrap());
        assert_eq!(
            app.http.clone().oneshot(evil_req).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }

    // 4. WebSocket 握手（CSWSH 回归）：同源放行，跨站与 HTTP 降级拒绝。
    let mut ws_ok = ws_request(
        TRUSTED_PEER,
        "origin.internal:8080",
        Some("app.example.com"),
        "https://app.example.com",
    );
    ws_ok
        .headers_mut()
        .insert("x-origin-verify", ORIGIN_SECRET.parse().unwrap());
    assert_eq!(
        app.http.clone().oneshot(ws_ok).await.unwrap().status(),
        StatusCode::OK
    );

    for bad_origin in ["https://evil.example", "http://app.example.com"] {
        let mut ws_bad = ws_request(
            TRUSTED_PEER,
            "origin.internal:8080",
            Some("app.example.com"),
            bad_origin,
        );
        ws_bad
            .headers_mut()
            .insert("x-origin-verify", ORIGIN_SECRET.parse().unwrap());
        assert_eq!(
            app.http.clone().oneshot(ws_bad).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "{bad_origin}"
        );
    }

    // 5. 未通过 origin_secret 校验时直接 403，不采信 X-Forwarded-Host。
    let unverified = from_peer(
        Request::get("/origin")
            .header(HOST, "origin.internal:8080")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-host", "app.example.com")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from(TRUSTED_PEER),
    );
    assert_eq!(
        app.http.clone().oneshot(unverified).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // 6. 重复或畸形 X-Forwarded-Host 一律 fail-closed 返回 400 http_invalid_host。
    let dup_req = from_peer(
        Request::get("/origin")
            .header(HOST, "origin.internal:8080")
            .header("x-origin-verify", ORIGIN_SECRET)
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-host", "app.example.com")
            .header("x-forwarded-host", "other.example.com")
            .body(Body::empty())
            .unwrap(),
        IpAddr::from(TRUSTED_PEER),
    );
    let resp = app.http.clone().oneshot(dup_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert!(
        body_text(resp.into_body())
            .await
            .contains("http_invalid_host")
    );

    for bad_host in [
        "app.example.com, other.example.com",
        " app.example.com",
        "evil@app.example.com",
        "app.example.com:0",
    ] {
        let bad_req = from_peer(
            Request::get("/origin")
                .header(HOST, "origin.internal:8080")
                .header("x-origin-verify", ORIGIN_SECRET)
                .header("x-forwarded-proto", "https")
                .header("x-forwarded-host", bad_host)
                .body(Body::empty())
                .unwrap(),
            IpAddr::from(TRUSTED_PEER),
        );
        let resp = app.http.clone().oneshot(bad_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{bad_host:?}");
        assert!(
            body_text(resp.into_body())
                .await
                .contains("http_invalid_host"),
            "{bad_host:?}"
        );
    }

    app.manager.shutdown().await.unwrap();
}
