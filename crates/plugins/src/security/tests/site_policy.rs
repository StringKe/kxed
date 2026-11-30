use super::support::{repository, secured};
use crate::security::{SecurityMetrics, SecurityRejectReason};
use axum::body::Body;
use axum::http::header::{CONTENT_SECURITY_POLICY, HOST};
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use kxed_core::{SiteCsrfPolicy, SitePolicy};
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
