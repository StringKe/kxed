//! 通用安全豁免注册表、组合插件 Session CSRF 检测、结构化 `AppErr` 拒绝与 `SecurityTraceContributor` 回归测试。

use super::support::{body_text, repository, secured};
#[cfg(feature = "session")]
use crate::security::SecurityRejectReason;
use crate::security::{
    CorsExemptPaths, CsrfExemptPaths, SecurityCapability, SecurityMetrics, SecurityPlugin,
    WsOriginExemptPaths,
};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
#[cfg(feature = "session")]
use axum::http::Method;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN, CONNECTION, COOKIE, HOST, ORIGIN, RETRY_AFTER, UPGRADE, VARY,
};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use kxed_core::debug_trace::{
    DebugTraceLimits, DebugTraceSession, TraceRegistry, TraceSeverity, TraceThresholds, scope,
};
use kxed_core::plugin::{Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

struct ExemptRegisterPlugin;

impl Plugin for ExemptRegisterPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<SecurityCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.require_state::<CorsExemptPaths>()?
            .register_prefix("/static")?;
        ctx.require_state::<CorsExemptPaths>()?
            .register_exact("/manifest.json")?;
        ctx.require_state::<WsOriginExemptPaths>()?
            .register_exact("/ws/server-bridge")?;
        ctx.require_state::<CsrfExemptPaths>()?
            .register_prefix("/webhooks")?;
        ctx.require_state::<CsrfExemptPaths>()?
            .register_exact("/oauth/token")?;
        Ok(())
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Ok(())
    }
}

#[tokio::test]
async fn generic_exempt_registries_cover_cors_ws_origin_and_csrf_without_encoding_bypass() {
    let routes = Router::new()
        .route("/static/app.js", get(|| async { "js" }))
        .route("/manifest.json", get(|| async { "{}" }))
        .route("/api/ping", get(|| async { "pong" }))
        .route("/ws/server-bridge", get(|| async { "ws-exempt" }))
        .route("/ws/browser", get(|| async { "ws-guard" }))
        .route("/webhooks/stripe", post(|| async { "hook-ok" }))
        .route("/oauth/token", post(|| async { "token-ok" }))
        .route("/api/write", post(|| async { "write-ok" }));

    let mut running = PluginHarness::new()
        .config_override(
            "security.cors.allow_origins",
            json!(["https://app.example"]),
        )
        .plugin(SecurityPlugin::new())
        .plugin(ExemptRegisterPlugin)
        .boot_http(routes, None)
        .await
        .unwrap();
    let http = running.http().unwrap();

    // 封存后再登记必须拒绝。
    assert!(
        running
            .state::<CorsExemptPaths>()
            .unwrap()
            .register_exact("/late")
            .is_err()
    );
    assert!(
        running
            .state::<WsOriginExemptPaths>()
            .unwrap()
            .register_exact("/late")
            .is_err()
    );
    assert!(
        running
            .state::<CsrfExemptPaths>()
            .unwrap()
            .register_exact("/late")
            .is_err()
    );

    // 1. CORS 豁免前缀与精确路径不注入 Vary: Origin 与 ACAO；普通 API 照常生效。
    for path in ["/static/app.js", "/manifest.json"] {
        let resp = http
            .clone()
            .oneshot(
                Request::get(path)
                    .header(ORIGIN, "https://app.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert!(!resp.headers().contains_key(VARY), "{path}");
        assert!(
            !resp.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN),
            "{path}"
        );
    }
    let api = http
        .clone()
        .oneshot(
            Request::get("/api/ping")
                .header(ORIGIN, "https://app.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(api.status(), StatusCode::OK);
    assert_eq!(
        api.headers().get(ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
        "https://app.example"
    );

    // 2. WS Origin 豁免精确路径放行跨站握手；未豁免路径返回结构化 AppErr 403。
    let ws_exempt = http
        .clone()
        .oneshot(
            Request::get("/ws/server-bridge")
                .header(HOST, "api.example")
                .header(CONNECTION, "Upgrade")
                .header(UPGRADE, "websocket")
                .header(ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ws_exempt.status(), StatusCode::OK);

    let ws_blocked = http
        .clone()
        .oneshot(
            Request::get("/ws/browser")
                .header(HOST, "api.example")
                .header(CONNECTION, "Upgrade")
                .header(UPGRADE, "websocket")
                .header(ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ws_blocked.status(), StatusCode::FORBIDDEN);
    let ws_body = body_text(ws_blocked.into_body()).await;
    assert!(
        ws_body.contains("\"http_websocket_origin_denied\""),
        "{ws_body}"
    );

    // 3. CSRF 豁免前缀与精确路径放行跨站 POST；编码伪装与未豁免路径返回结构化 AppErr 403。
    for path in ["/webhooks/stripe", "/oauth/token"] {
        let resp = http
            .clone()
            .oneshot(
                Request::post(path)
                    .header(HOST, "api.example")
                    .header(ORIGIN, "https://evil.example")
                    .header("sec-fetch-site", "cross-site")
                    .header(COOKIE, "sid=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
    }
    for blocked in ["/api/write", "/%77ebhooks/stripe"] {
        let resp = http
            .clone()
            .oneshot(
                Request::post(blocked)
                    .header(HOST, "api.example")
                    .header(ORIGIN, "https://evil.example")
                    .header("sec-fetch-site", "cross-site")
                    .header(COOKIE, "sid=1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{blocked}");
        let body = body_text(resp.into_body()).await;
        assert!(body.contains("\"http_csrf_rejected\""), "{blocked}: {body}");
    }

    running.shutdown().await.unwrap();
}

#[cfg(feature = "session")]
#[tokio::test]
async fn csrf_synchronizer_token_detects_session_from_composite_plugin_after_security() {
    use crate::session::{MemorySessionStore, SessionPlugin};
    use kxed_web_site::{SiteCsrfPolicy, SitePolicy};

    struct CompositeSessionPlugin {
        inner: SessionPlugin,
    }

    impl Plugin for CompositeSessionPlugin {
        fn declare(&self, dependencies: &mut PluginDeclaration) {
            self.inner.declare(dependencies);
        }

        fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
            self.inner.build(ctx)
        }

        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            self.inner.start(ctx).await
        }
    }

    let routes = Router::new().route("/submit", post(|| async { "ok" }));
    // SecurityPlugin 注册在组合插件之前，且组合插件隐藏了 SessionPlugin 类型。
    let mut running = PluginHarness::new()
        .plugin(SecurityPlugin::new())
        .plugin(CompositeSessionPlugin {
            inner: SessionPlugin::backend(MemorySessionStore::new(16, 16)),
        })
        .boot_http(routes, None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let metrics = running.state::<SecurityMetrics>().unwrap();

    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/submit")
        .header(HOST, "mini.example:8443")
        .header(ORIGIN, "https://mini.example:8443")
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(Arc::new(
        SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken),
    ));
    let _ = http.clone().oneshot(req).await.unwrap();
    assert_eq!(
        metrics.reject_total(SecurityRejectReason::Csrf),
        0,
        "composite plugin providing Session must not cause SynchronizerToken fail-closed 403"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rate_and_forwarded_503_rejections_return_structured_app_err_and_trace_records() {
    let config = repository(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
        (
            "security.rate_limit.routes",
            json!([{ "path_prefix": "/login", "requests_per_second": 1, "burst": 1 }]),
        ),
    ]);
    let routes = Router::new()
        .route("/login", post(|| async { "ok" }))
        .route("/", get(|| async { "ok" }));
    let mut app = secured(config, routes, None).await;

    let registry = TraceRegistry::for_state(&app.manager.app_state()).unwrap();
    assert!(
        registry.panels().iter().any(|p| p.id == "security"),
        "SecurityPlugin must register `security` trace panel"
    );

    let session = Arc::new(DebugTraceSession::new(
        "trace-sec".into(),
        "dev".into(),
        "/_debug_bar".into(),
        "en".into(),
        "POST".into(),
        "/login".into(),
        "req-sec".into(),
        DebugTraceLimits::default(),
        TraceThresholds::default(),
    ));

    let resp = scope(Arc::clone(&session), async {
        // 缺少可信转发头 -> 503 AppErr（http_invalid_forwarded_header）。
        let mut req = Request::get("/").body(Body::empty()).unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 443))));
        app.http.clone().oneshot(req).await.unwrap()
    })
    .await;
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = body_text(resp.into_body()).await;
    assert!(body.contains("\"http_invalid_forwarded_header\""), "{body}");

    // 触发限流 429 与 CSRF 403，确认 trace 面板完整采集安全决策。
    scope(Arc::clone(&session), async {
        let csrf_req = Request::post("/login")
            .header(HOST, "app.example")
            .header("x-forwarded-for", "203.0.113.10")
            .header(ORIGIN, "https://evil.example")
            .body(Body::empty())
            .unwrap();
        let csrf_resp = app.http.clone().oneshot(csrf_req).await.unwrap();
        assert_eq!(csrf_resp.status(), StatusCode::FORBIDDEN);
        let csrf_body = body_text(csrf_resp.into_body()).await;
        assert!(csrf_body.contains("\"http_csrf_rejected\""), "{csrf_body}");

        for expected in [StatusCode::OK, StatusCode::TOO_MANY_REQUESTS] {
            let req = Request::get("/")
                .header("x-forwarded-for", "203.0.113.11")
                .body(Body::empty())
                .unwrap();
            let resp = app.http.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), expected);
        }
    })
    .await;

    let snapshot = session.snapshot();
    let entries = snapshot
        .panels
        .get("security")
        .expect("security panel entries recorded");
    assert!(entries.len() >= 3, "{entries:?}");
    let panel = registry.summarize_panel("security", entries, &TraceThresholds::default());
    assert_eq!(panel.severity, TraceSeverity::Warn);
    assert!(
        panel
            .warnings
            .iter()
            .any(|w| w.code == "security_forwarded_header")
    );
    assert!(panel.warnings.iter().any(|w| w.code == "security_csrf"));
    assert!(
        panel
            .warnings
            .iter()
            .any(|w| w.code == "security_rate_limit")
    );

    // 校验 rate_backend_unavailable 返回结构化 AppErr + Retry-After: 1。
    let metrics = SecurityMetrics::default();
    let unavailable = crate::security::reject::rate_backend_unavailable(&metrics);
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.headers()[RETRY_AFTER], "1");
    let body = body_text(unavailable.into_body()).await;
    assert!(body.contains("\"rate_limit_unavailable\""), "{body}");

    app.manager.shutdown().await.unwrap();
}
