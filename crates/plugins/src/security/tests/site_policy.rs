use super::support::{repository, secured};
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::body::Body;
use axum::http::header::{CONTENT_SECURITY_POLICY, HOST};
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use kxed_web_site::{SiteCsrfPolicy, SitePolicy};
use std::sync::Arc;
use tower::ServiceExt;

const HOST_NAME: &str = "app.example:8080";

fn post_with_policy(headers: &[(&str, &str)], policy: SitePolicy) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(HOST, HOST_NAME);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let mut request = builder.body(Body::empty()).unwrap();
    request.extensions_mut().insert(Arc::new(policy));
    request
}

#[tokio::test]
async fn edge_merges_site_frame_ancestors_into_default_and_custom_csp() {
    let routes = Router::new()
        .route("/default", get(|| async { "ok" }))
        .route(
            "/custom",
            get(|| async {
                (
                    [(
                        CONTENT_SECURITY_POLICY,
                        "default-src 'self'; img-src https:",
                    )],
                    "ok",
                )
            }),
        )
        .route(
            "/existing",
            get(|| async {
                (
                    [(
                        CONTENT_SECURITY_POLICY,
                        "default-src 'self'; frame-ancestors 'self' https://a.test",
                    )],
                    "ok",
                )
            }),
        );
    let mut app = secured(repository(&[]), routes, None).await;
    let policy = Arc::new(SitePolicy::new().with_frame_ancestors([
        "https://a.test",
        "https://b.test",
        "https://bad.test; script-src 'unsafe-inline'",
    ]));

    let fetch_csp = |path: &'static str| {
        let http = app.http.clone();
        let policy = Arc::clone(&policy);
        async move {
            let mut request = Request::builder().uri(path).body(Body::empty()).unwrap();
            request.extensions_mut().insert(policy);
            let response = http.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            response.headers()[CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .to_owned()
        }
    };

    assert_eq!(
        fetch_csp("/default").await,
        "default-src 'none'; frame-ancestors 'self' https://a.test https://b.test; base-uri 'none'"
    );
    assert_eq!(
        fetch_csp("/custom").await,
        "default-src 'self'; img-src https:; frame-ancestors 'self' https://a.test https://b.test"
    );
    assert_eq!(
        fetch_csp("/existing").await,
        "default-src 'self'; frame-ancestors 'self' https://a.test https://b.test"
    );
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn csrf_respects_site_policy_and_fails_closed_without_session_plugin() {
    let routes = Router::new().route("/", post(|| async { "written" }));
    let mut app = secured(repository(&[]), routes, None).await;
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();

    let disabled = post_with_policy(
        &[
            ("origin", "https://evil.example"),
            ("sec-fetch-site", "cross-site"),
        ],
        SitePolicy::new().with_csrf(SiteCsrfPolicy::Disabled),
    );
    let response = app.http.clone().oneshot(disabled).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(metrics.reject_total(SecurityRejectReason::Csrf), 0);

    let sync_without_session = post_with_policy(
        &[
            ("origin", "https://app.example:8080"),
            ("sec-fetch-site", "cross-site"),
        ],
        SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken),
    );
    let response = app
        .http
        .clone()
        .oneshot(sync_without_session)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(metrics.reject_total(SecurityRejectReason::Csrf), 1);

    app.manager.shutdown().await.unwrap();
}

#[cfg(feature = "session")]
#[tokio::test]
async fn csrf_synchronizer_token_detects_registered_session_plugin() {
    use crate::security::SecurityPlugin;
    use crate::session::{MemorySessionStore, SessionPlugin};
    use kxed_core::testing::PluginHarness;

    let routes = Router::new().route("/", post(|| async { "written" }));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(MemorySessionStore::new(16, 16)))
        .plugin(SecurityPlugin::new())
        .boot_http(routes, None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let metrics = running.state::<SecurityMetrics>().unwrap();

    let same_origin_cross_site = post_with_policy(
        &[
            ("origin", "https://app.example:8080"),
            ("sec-fetch-site", "cross-site"),
        ],
        SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken),
    );
    let _ = http.clone().oneshot(same_origin_cross_site).await.unwrap();
    assert_eq!(metrics.reject_total(SecurityRejectReason::Csrf), 0);

    let cross_origin = post_with_policy(
        &[
            ("origin", "https://evil.example"),
            ("sec-fetch-site", "cross-site"),
        ],
        SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken),
    );
    let rejected = http.clone().oneshot(cross_origin).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    assert_eq!(metrics.reject_total(SecurityRejectReason::Csrf), 1);

    let duplicate_origin = post_with_policy(
        &[
            ("origin", "https://app.example:8080"),
            ("origin", "https://app.example:8080"),
            ("sec-fetch-site", "cross-site"),
        ],
        SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken),
    );
    let rejected = http.clone().oneshot(duplicate_origin).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    assert_eq!(metrics.reject_total(SecurityRejectReason::Csrf), 2);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn body_limit_honors_site_policy_override_without_relaxing_global_default() {
    use axum::body::Bytes;
    use axum::http::header::CONTENT_LENGTH;

    const GLOBAL_LIMIT: usize = 2 * 1024 * 1024;
    const UPLOAD_LIMIT: usize = 4 * 1024 * 1024;
    const OVER_GLOBAL: usize = GLOBAL_LIMIT + 64 * 1024;

    let routes = Router::new()
        .route(
            "/admin/save",
            post(|body: Bytes| async move { body.len().to_string() }),
        )
        .route(
            "/upload/media",
            post(|body: Bytes| async move { body.len().to_string() }),
        );
    let mut app = secured(repository(&[]), routes, None).await;
    let metrics = app.manager.app_state().get::<SecurityMetrics>().unwrap();

    let make_post = |uri: &str, len: usize, policy: Option<SitePolicy>| {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(HOST, HOST_NAME)
            .header(CONTENT_LENGTH, len.to_string())
            .body(Body::from(vec![b'x'; len]))
            .unwrap();
        if let Some(policy) = policy {
            req.extensions_mut().insert(Arc::new(policy));
        }
        req
    };

    // 未命中 SitePolicy 的 /admin 路由保持全局 2 MiB 上限：超限被 413 拦截。
    let admin_over = app
        .http
        .clone()
        .oneshot(make_post("/admin/save", OVER_GLOBAL, None))
        .await
        .unwrap();
    assert_eq!(admin_over.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(metrics.reject_total(SecurityRejectReason::BodyLimit), 1);

    // 命中 SitePolicy::with_max_body_bytes(4 MiB) 的上传路由放行超 2 MiB 的请求体。
    let upload_policy = SitePolicy::new().with_max_body_bytes(UPLOAD_LIMIT);
    let upload_ok = app
        .http
        .clone()
        .oneshot(make_post(
            "/upload/media",
            OVER_GLOBAL,
            Some(upload_policy.clone()),
        ))
        .await
        .unwrap();
    assert_eq!(upload_ok.status(), StatusCode::OK);
    assert_eq!(metrics.reject_total(SecurityRejectReason::BodyLimit), 1);

    // 上传路由自身超过 4 MiB 时仍按覆写上限拦截。
    let upload_over = app
        .http
        .clone()
        .oneshot(make_post(
            "/upload/media",
            UPLOAD_LIMIT + 1,
            Some(upload_policy),
        ))
        .await
        .unwrap();
    assert_eq!(upload_over.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(metrics.reject_total(SecurityRejectReason::BodyLimit), 2);

    // 未命中覆写的路由不受影响，依旧按全局 2 MiB 拦截。
    let admin_still_limited = app
        .http
        .clone()
        .oneshot(make_post(
            "/admin/save",
            OVER_GLOBAL,
            Some(SitePolicy::new()),
        ))
        .await
        .unwrap();
    assert_eq!(admin_still_limited.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(metrics.reject_total(SecurityRejectReason::BodyLimit), 3);

    app.manager.shutdown().await.unwrap();
}
