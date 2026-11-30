mod poisoning;

use crate::cache::{response_cache, Cache, CachePlugin, ResponseCache, ResponseCacheConfig};
use axum::body::Body;
use axum::http::header::{ETAG, HOST, IF_NONE_MATCH};
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceExt;

pub(super) async fn boot_cache() -> (kxed_core::testing::RunningPluginHarness, Cache) {
    let running = PluginHarness::new()
        .plugin(CachePlugin::new())
        .boot()
        .await
        .expect("boot cache");
    let cache = running.require_state::<Cache>().expect("cache handle");
    (running, (*cache).clone())
}

pub(super) async fn send(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).expect("request"))
        .await
        .expect("service call");
    let status = response.status();
    let map = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        map,
        String::from_utf8(bytes.to_vec()).expect("utf8"),
    )
}

#[tokio::test]
async fn anonymous_get_caches_response_and_revalidates_with_etag_304() {
    let (mut running, cache) = boot_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    let post_hits = Arc::clone(&hits);
    let layer = response_cache(cache, ResponseCacheConfig::new(Duration::from_secs(60)));
    let app = Router::new()
        .route(
            "/articles",
            get(move || {
                let count = Arc::clone(&count);
                async move { format!("article-v{}", count.fetch_add(1, Ordering::SeqCst) + 1) }
            })
            .post(move || {
                let post_hits = Arc::clone(&post_hits);
                async move { format!("posted-{}", post_hits.fetch_add(1, Ordering::SeqCst) + 1) }
            }),
        )
        .layer(layer);

    let (status, headers, body) = send(
        &app,
        Method::GET,
        "/articles",
        &[(HOST.as_str(), "site.test")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "article-v1");
    assert_eq!(headers["x-cache"], "MISS");
    let etag = headers[ETAG].to_str().expect("etag").to_owned();

    let (status, headers, body) = send(
        &app,
        Method::GET,
        "/articles",
        &[(HOST.as_str(), "site.test")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "article-v1");
    assert_eq!(headers["x-cache"], "HIT");
    assert_eq!(headers[ETAG], etag.as_str());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let (status, headers, body) = send(
        &app,
        Method::GET,
        "/articles",
        &[
            (HOST.as_str(), "site.test"),
            (IF_NONE_MATCH.as_str(), &etag),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert!(body.is_empty());
    assert_eq!(headers["x-cache"], "HIT");
    assert_eq!(headers[ETAG], etag.as_str());
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let (status, headers, body) = send(
        &app,
        Method::HEAD,
        "/articles",
        &[(HOST.as_str(), "site.test")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    assert_eq!(headers["x-cache"], "HIT");
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let (status, headers, _) = send(
        &app,
        Method::POST,
        "/articles",
        &[(HOST.as_str(), "site.test")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-cache"], "BYPASS");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn concurrent_misses_coalesce_into_single_origin_call_via_singleflight() {
    let (mut running, cache) = boot_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let handler_hits = Arc::clone(&hits);
    let handler_entered = Arc::clone(&entered);
    let handler_release = Arc::clone(&release);
    let app = Router::new()
        .route(
            "/heavy",
            get(move || {
                let handler_hits = Arc::clone(&handler_hits);
                let handler_entered = Arc::clone(&handler_entered);
                let handler_release = Arc::clone(&handler_release);
                async move {
                    let n = handler_hits.fetch_add(1, Ordering::SeqCst) + 1;
                    handler_entered.notify_one();
                    handler_release.notified().await;
                    format!("computed-{n}")
                }
            }),
        )
        .layer(response_cache(
            cache,
            ResponseCacheConfig::new(Duration::from_secs(60)),
        ));

    let mut tasks = Vec::with_capacity(16);
    for _ in 0..16 {
        let app = app.clone();
        tasks.push(tokio::spawn(async move {
            send(&app, Method::GET, "/heavy", &[(HOST.as_str(), "site.test")]).await
        }));
    }

    tokio::time::timeout(EVENT_LIMIT, entered.notified())
        .await
        .expect("leader entered handler");
    tokio::task::yield_now().await;
    release.notify_waiters();

    let mut miss_count = 0usize;
    let mut hit_count = 0usize;
    for task in tasks {
        let (status, headers, body) = tokio::time::timeout(EVENT_LIMIT, task)
            .await
            .expect("request completed within EVENT_LIMIT")
            .expect("join");
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "computed-1");
        match headers["x-cache"].to_str().expect("x-cache") {
            "MISS" => miss_count += 1,
            "HIT" => hit_count += 1,
            other => panic!("unexpected x-cache: {other}"),
        }
    }
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(miss_count, 1);
    assert_eq!(hit_count, 15);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn generation_and_tag_invalidation_evict_entries_without_scanning() {
    let (mut running, cache) = boot_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    let controller = ResponseCache::new(
        cache,
        ResponseCacheConfig::new(Duration::from_secs(60))
            .namespace("editorial")
            .tags(["news"]),
    );
    let app = Router::new()
        .route(
            "/news",
            get(move || {
                let count = Arc::clone(&count);
                async move { format!("edition-{}", count.fetch_add(1, Ordering::SeqCst) + 1) }
            }),
        )
        .route("/noop", post(|| async { "ok" }))
        .layer(controller.layer());

    let (_, h1, b1) = send(&app, Method::GET, "/news", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(
        (h1["x-cache"].as_bytes(), b1.as_str()),
        (b"MISS".as_slice(), "edition-1")
    );

    let (_, h2, b2) = send(&app, Method::GET, "/news", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(
        (h2["x-cache"].as_bytes(), b2.as_str()),
        (b"HIT".as_slice(), "edition-1")
    );

    controller
        .invalidate_tag("news")
        .await
        .expect("invalidate tag");
    let (_, h3, b3) = send(&app, Method::GET, "/news", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(
        (h3["x-cache"].as_bytes(), b3.as_str()),
        (b"MISS".as_slice(), "edition-2")
    );

    controller.invalidate_all().await.expect("invalidate all");
    let (_, h4, b4) = send(&app, Method::GET, "/news", &[(HOST.as_str(), "site.test")]).await;
    assert_eq!(
        (h4["x-cache"].as_bytes(), b4.as_str()),
        (b"MISS".as_slice(), "edition-3")
    );
    running.shutdown().await.expect("shutdown");
}
