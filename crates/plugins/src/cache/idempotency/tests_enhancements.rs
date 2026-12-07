use super::{idempotency, IdempotencyConfig, IdempotencyKey, IDEMPOTENCY_OPERATION_ID_HEADER};
use crate::cache::{Cache, CachePlugin};
use axum::body::Body;
use axum::extract::Extension;
use axum::http::{Method, Request, StatusCode};
use axum::routing::post;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{GuardName, IdempotencyKeyHeader, Identity, RequestContext};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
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

fn post_req(
    path: &str,
    key: &str,
    body: &str,
    subject: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("content-type", "application/json")
        .header("idempotency-key", key);
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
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

async fn send_full(
    router: &Router,
    req: Request<Body>,
) -> (StatusCode, Option<String>, Option<String>, String) {
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let replayed = resp
        .headers()
        .get("idempotency-replayed")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let op_id = resp
        .headers()
        .get(IDEMPOTENCY_OPERATION_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        replayed,
        op_id,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn passes_idempotency_key_via_extensions_and_replays_operation_id() {
    let (cache, mut running) = memory_cache().await;
    let router = Router::new()
        .route(
            "/payments",
            post(
                |Extension(key): Extension<IdempotencyKey>, header: IdempotencyKeyHeader| async move {
                    assert_eq!(key.scoped(), header.as_str());
                    format!("{}|{}|{}", key.as_str(), key.scoped(), key.operation_id())
                },
            ),
        )
        .layer(idempotency(cache, IdempotencyConfig::new()));

    let first = send_full(
        &router,
        post_req(
            "/payments",
            "pay-ext-1",
            r#"{"amount":100}"#,
            Some("alice"),
            &[],
        ),
    )
    .await;
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(first.1.as_deref(), Some("false"));
    let op_id = first
        .2
        .clone()
        .expect("operation_id header must be present");
    assert!(
        op_id.parse::<i64>().is_ok(),
        "operation_id should be 64-bit numeric: {op_id}"
    );
    assert_eq!(first.3, format!("pay-ext-1|user:5:alice:pay-ext-1|{op_id}"));

    let replay = send_full(
        &router,
        post_req(
            "/payments",
            "pay-ext-1",
            r#"{"amount":100}"#,
            Some("alice"),
            &[],
        ),
    )
    .await;
    assert_eq!(replay.0, StatusCode::OK);
    assert_eq!(replay.1.as_deref(), Some("true"));
    assert_eq!(replay.2.as_deref(), Some(op_id.as_str()));
    assert_eq!(replay.3, first.3);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn custom_fingerprinter_returns_409_idempotency_conflict_on_mismatch() {
    let (cache, mut running) = memory_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let config = IdempotencyConfig::new().with_fingerprinter(|req| {
        let tenant = req
            .headers()
            .get("x-tenant")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let order_no = serde_json::from_slice::<Value>(req.body())
            .ok()
            .and_then(|v| v.get("order_no").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        format!("{}:{tenant}:{order_no}", req.uri().path())
    });

    let router = Router::new()
        .route(
            "/checkout",
            post(move || {
                let h = h.clone();
                async move {
                    let n = h.fetch_add(1, Ordering::SeqCst) + 1;
                    (StatusCode::CREATED, format!("checked-out-{n}"))
                }
            }),
        )
        .layer(idempotency(cache, config));

    let first = send_full(
        &router,
        post_req(
            "/checkout",
            "chk-1",
            r#"{"order_no":"ORD-1","trace":"t1"}"#,
            Some("alice"),
            &[("x-tenant", "t-a")],
        ),
    )
    .await;
    assert_eq!(first.0, StatusCode::CREATED);
    assert_eq!(first.3, "checked-out-1");

    // 非业务字段 trace 变化但自定义指纹一致 -> 命中重放
    let replay = send_full(
        &router,
        post_req(
            "/checkout",
            "chk-1",
            r#"{"order_no":"ORD-1","trace":"t2"}"#,
            Some("alice"),
            &[("x-tenant", "t-a")],
        ),
    )
    .await;
    assert_eq!(replay.0, StatusCode::CREATED);
    assert_eq!(replay.1.as_deref(), Some("true"));
    assert_eq!(replay.3, "checked-out-1");
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 业务头 x-tenant 变化导致指纹不一致 -> 409 idempotency_conflict
    let conflict = send_full(
        &router,
        post_req(
            "/checkout",
            "chk-1",
            r#"{"order_no":"ORD-1","trace":"t2"}"#,
            Some("alice"),
            &[("x-tenant", "t-b")],
        ),
    )
    .await;
    assert_eq!(conflict.0, StatusCode::CONFLICT);
    let parsed: Value = serde_json::from_str(&conflict.3).unwrap();
    assert_eq!(parsed["error"], "idempotency_conflict");
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn in_flight_conflict_exposes_operation_id_in_header_and_json_body() {
    let (cache, mut running) = memory_cache().await;
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (e, r) = (entered.clone(), release.clone());

    let router = Router::new()
        .route(
            "/transfer",
            post(move |Extension(key): Extension<IdempotencyKey>| {
                let (e, r) = (e.clone(), r.clone());
                async move {
                    e.notify_one();
                    r.notified().await;
                    (StatusCode::OK, format!("op:{}", key.operation_id()))
                }
            }),
        )
        .layer(idempotency(cache, IdempotencyConfig::new()));

    let r1 = router.clone();
    let first_handle = tokio::spawn(async move {
        send_full(
            &r1,
            post_req("/transfer", "tx-99", r#"{"cents":500}"#, Some("alice"), &[]),
        )
        .await
    });
    entered.notified().await;

    let in_flight = send_full(
        &router,
        post_req("/transfer", "tx-99", r#"{"cents":500}"#, Some("alice"), &[]),
    )
    .await;
    assert_eq!(in_flight.0, StatusCode::CONFLICT);
    let header_op_id = in_flight
        .2
        .clone()
        .expect("in-flight 409 must carry idempotency-operation-id header");
    let body_json: Value = serde_json::from_str(&in_flight.3).unwrap();
    assert_eq!(body_json["error"], "cache_idempotency_in_flight_conflict");
    assert_eq!(body_json["details"]["operation_id"], header_op_id);

    release.notify_one();
    let first = first_handle.await.unwrap();
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(first.2.as_deref(), Some(header_op_id.as_str()));
    assert_eq!(first.3, format!("op:{header_op_id}"));

    let replay = send_full(
        &router,
        post_req("/transfer", "tx-99", r#"{"cents":500}"#, Some("alice"), &[]),
    )
    .await;
    assert_eq!(replay.0, StatusCode::OK);
    assert_eq!(replay.1.as_deref(), Some("true"));
    assert_eq!(replay.2.as_deref(), Some(header_op_id.as_str()));
    assert_eq!(replay.3, first.3);

    running.shutdown().await.unwrap();
}
