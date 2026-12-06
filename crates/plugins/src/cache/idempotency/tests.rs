use super::{idempotency, IdempotencyConfig, DEFAULT_IDEMPOTENCY_TTL, DEFAULT_IN_FLIGHT_TTL};
use crate::cache::{Cache, CachePlugin};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{GuardName, Identity, RequestContext};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceExt;

async fn memory_cache() -> (Cache, kxed_core::testing::RunningPluginHarness) {
    let running = PluginHarness::new()
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let cache = (*running.state::<Cache>().unwrap()).clone();
    (cache, running)
}

fn post_req(path: &str, key: Option<&str>, body: &str, subject: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key);
    }
    let mut req = builder.body(Body::from(body.to_owned())).unwrap();
    if let Some(subject) = subject {
        let ctx = RequestContext::new("req", AppState::default());
        let id = Identity::new(GuardName::new("user").unwrap(), subject, "token").unwrap();
        ctx.set_identity(Arc::new(id)).unwrap();
        req.extensions_mut().insert(ctx);
    }
    req
}

async fn send(router: &Router, req: Request<Body>) -> (StatusCode, Option<String>, String) {
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let replayed = resp
        .headers()
        .get("idempotency-replayed")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, replayed, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn replays_completed_response_and_detects_payload_or_route_mismatch() {
    let (cache, mut running) = memory_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let h1 = hits.clone();
    let h2 = hits.clone();
    let router = Router::new()
        .route(
            "/orders",
            post(move |body: String| {
                let hits = h1.clone();
                async move {
                    let n = hits.fetch_add(1, Ordering::SeqCst) + 1;
                    (StatusCode::CREATED, format!("order-{n}:{body}"))
                }
            }),
        )
        .route(
            "/refunds",
            post(move |body: String| {
                let hits = h2.clone();
                async move {
                    let n = hits.fetch_add(1, Ordering::SeqCst) + 1;
                    (StatusCode::OK, format!("refund-{n}:{body}"))
                }
            }),
        )
        .layer(idempotency(
            cache,
            IdempotencyConfig::new()
                .with_ttl(DEFAULT_IDEMPOTENCY_TTL)
                .with_in_flight_ttl(DEFAULT_IN_FLIGHT_TTL),
        ));

    // 首次执行。
    let first = send(
        &router,
        post_req("/orders", Some("k1"), r#"{"a":1}"#, Some("alice")),
    )
    .await;
    assert_eq!(
        first,
        (
            StatusCode::CREATED,
            Some("false".into()),
            r#"order-1:{"a":1}"#.into()
        )
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 相同载荷重放：不再次执行 handler，返回字节级一致响应 + Idempotency-Replayed: true。
    let replay = send(
        &router,
        post_req("/orders", Some("k1"), r#"{"a":1}"#, Some("alice")),
    )
    .await;
    assert_eq!(
        replay,
        (
            StatusCode::CREATED,
            Some("true".into()),
            r#"order-1:{"a":1}"#.into()
        )
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 同 Key 不同 body -> 409 cache_idempotency_payload_mismatch。
    let diff_body = send(
        &router,
        post_req("/orders", Some("k1"), r#"{"a":2}"#, Some("alice")),
    )
    .await;
    assert_eq!(diff_body.0, StatusCode::CONFLICT);
    assert!(diff_body.2.contains("cache_idempotency_payload_mismatch"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 同 Key 不同路径 -> 409 cache_idempotency_payload_mismatch。
    let diff_route = send(
        &router,
        post_req("/refunds", Some("k1"), r#"{"a":1}"#, Some("alice")),
    )
    .await;
    assert_eq!(diff_route.0, StatusCode::CONFLICT);
    assert!(diff_route.2.contains("cache_idempotency_payload_mismatch"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 不同用户使用相同 Key 互相隔离。
    let bob = send(
        &router,
        post_req("/orders", Some("k1"), r#"{"a":1}"#, Some("bob")),
    )
    .await;
    assert_eq!(
        bob,
        (
            StatusCode::CREATED,
            Some("false".into()),
            r#"order-2:{"a":1}"#.into()
        )
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn concurrent_in_flight_returns_409_and_single_execution() {
    let (cache, mut running) = memory_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let (h, e, r) = (hits.clone(), entered.clone(), release.clone());
    let router = Router::new()
        .route(
            "/charge",
            post(move || {
                let (h, e, r) = (h.clone(), e.clone(), r.clone());
                async move {
                    let n = h.fetch_add(1, Ordering::SeqCst) + 1;
                    e.notify_one();
                    r.notified().await;
                    (StatusCode::OK, format!("charged-{n}"))
                }
            }),
        )
        .layer(idempotency(
            cache,
            IdempotencyConfig::new().with_require_key(true),
        ));

    // 缺失 Key 时 400 cache_idempotency_key_required。
    let missing = send(&router, post_req("/charge", None, "{}", Some("alice"))).await;
    assert_eq!(missing.0, StatusCode::BAD_REQUEST);
    assert!(missing.2.contains("cache_idempotency_key_required"));

    let r1 = router.clone();
    let first = tokio::spawn(async move {
        send(&r1, post_req("/charge", Some("pay-1"), "{}", Some("alice"))).await
    });
    entered.notified().await;

    // 执行中同 Key 并发请求立即返回 409 cache_idempotency_in_flight_conflict。
    let in_flight = send(
        &router,
        post_req("/charge", Some("pay-1"), "{}", Some("alice")),
    )
    .await;
    assert_eq!(in_flight.0, StatusCode::CONFLICT);
    assert!(in_flight.2.contains("cache_idempotency_in_flight_conflict"));

    // 执行中同 Key 不同载荷立即返回 409 cache_idempotency_payload_mismatch。
    let mismatch = send(
        &router,
        post_req("/charge", Some("pay-1"), "{\"x\":1}", Some("alice")),
    )
    .await;
    assert_eq!(mismatch.0, StatusCode::CONFLICT);
    assert!(mismatch.2.contains("cache_idempotency_payload_mismatch"));

    release.notify_one();
    assert_eq!(
        first.await.unwrap(),
        (StatusCode::OK, Some("false".into()), "charged-1".into())
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 完成后重放返回首次结果。
    let replay = send(
        &router,
        post_req("/charge", Some("pay-1"), "{}", Some("alice")),
    )
    .await;
    assert_eq!(
        replay,
        (StatusCode::OK, Some("true".into()), "charged-1".into())
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn releases_in_flight_on_5xx_and_on_cancelled_future() {
    let (cache, mut running) = memory_cache().await;
    let attempt = Arc::new(AtomicUsize::new(0));
    let a = attempt.clone();
    let router = Router::new()
        .route(
            "/flaky",
            post(move || {
                let a = a.clone();
                async move {
                    let n = a.fetch_add(1, Ordering::SeqCst) + 1;
                    if n == 1 {
                        StatusCode::INTERNAL_SERVER_ERROR.into_response()
                    } else {
                        (StatusCode::OK, format!("ok-{n}")).into_response()
                    }
                }
            }),
        )
        .layer(idempotency(cache.clone(), IdempotencyConfig::new()));

    let first = send(
        &router,
        post_req("/flaky", Some("retry-1"), "x", Some("alice")),
    )
    .await;
    assert_eq!(first.0, StatusCode::INTERNAL_SERVER_ERROR);

    // 5xx 不缓存，同 Key 重试成功。
    let second = send(
        &router,
        post_req("/flaky", Some("retry-1"), "x", Some("alice")),
    )
    .await;
    assert_eq!(
        second,
        (StatusCode::OK, Some("false".into()), "ok-2".into())
    );

    // 验证取消 future 后 Drop 守卫释放占坑。
    let entered = Arc::new(Notify::new());
    let e = entered.clone();
    let slow_router = Router::new()
        .route(
            "/slow",
            post(move || {
                let e = e.clone();
                async move {
                    e.notify_one();
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    StatusCode::OK
                }
            }),
        )
        .layer(idempotency(cache, IdempotencyConfig::new()));

    let task = tokio::spawn(async move {
        slow_router
            .oneshot(post_req("/slow", Some("drop-1"), "x", Some("alice")))
            .await
    });
    entered.notified().await;
    task.abort();
    let _ = task.await;
    // 给 Drop 派生的释放 task 一个调度轮次，随后同 Key 应可重新占坑。
    tokio::task::yield_now().await;
    let recovered = send(
        &router,
        post_req("/flaky", Some("drop-1"), "x", Some("alice")),
    )
    .await;
    assert_eq!(recovered.0, StatusCode::OK);

    running.shutdown().await.unwrap();
}
