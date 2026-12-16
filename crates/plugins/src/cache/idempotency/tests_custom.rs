use super::{idempotency, IdempotencyConfig, IdempotencyConflict, IdempotencyKey};
use crate::cache::Cache;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Extension, Json, Router};
use http_body_util::BodyExt;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;
use tower::ServiceExt;

#[derive(Clone)]
struct CallerScope(String);

#[tokio::test]
async fn custom_key_scope_extractor_isolates_without_mutating_identity_and_blocks_collisions() {
    let cache = Cache::in_memory();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);

    let config = IdempotencyConfig::new()
        .with_namespace("ig_api")
        .with_key_scope_extractor(|parts| {
            parts.extensions.get::<CallerScope>().map(|s| s.0.clone())
        });

    let app = Router::new()
        .route(
            "/transfer",
            post(move |Extension(key): Extension<IdempotencyKey>| {
                let c = Arc::clone(&calls_ref);
                async move {
                    let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                    Json(json!({ "call": n, "scoped": key.scoped() }))
                }
            }),
        )
        .layer(idempotency(cache, config));

    let send = |scope: Option<&str>, idem_key: &str| {
        let mut builder = Request::builder()
            .method(Method::POST)
            .uri("/transfer")
            .header("idempotency-key", idem_key);
        if let Some(s) = scope {
            builder = builder.extension(CallerScope(s.to_owned()));
        }
        builder.body(Body::from(r#"{"amount":100}"#)).unwrap()
    };

    // 不同业务 scope 相同 Idempotency-Key 必须各自执行
    let r1 = app
        .clone()
        .oneshot(send(Some("cli1:platA:t1"), "k1"))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let r2 = app
        .clone()
        .oneshot(send(Some("cli2:platA:t1"), "k1"))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // 相同 scope 相同 Idempotency-Key 命中重放
    let r3 = app
        .clone()
        .oneshot(send(Some("cli1:platA:t1"), "k1"))
        .await
        .unwrap();
    assert_eq!(r3.headers().get("idempotency-replayed").unwrap(), "true");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // 长度前缀防定界符碰撞：("a:b", "c") 与 ("a", "b:c") 不能撞键
    let _ = app.clone().oneshot(send(Some("a:b"), "c")).await.unwrap();
    let _ = app.clone().oneshot(send(Some("a"), "b:c")).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 4);

    // 空作用域或含控制字符必须 fail-closed 400
    let bad = app
        .clone()
        .oneshot(send(Some("   "), "k-bad"))
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_ctrl = app
        .clone()
        .oneshot(send(Some("cli\n1"), "k-bad2"))
        .await
        .unwrap();
    assert_eq!(bad_ctrl.status(), StatusCode::BAD_REQUEST);

    // 提取器返回 None 时回退默认 RequestContext 作用域
    let fallback = app.clone().oneshot(send(None, "k-fallback")).await.unwrap();
    assert_eq!(fallback.status(), StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn custom_conflict_formatter_handles_mismatch_and_in_flight() {
    let cache = Cache::in_memory();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let entered_ref = Arc::clone(&entered);
    let release_ref = Arc::clone(&release);

    let config = IdempotencyConfig::new()
        .with_namespace("custom_envelope")
        .with_conflict_formatter(|conflict| match conflict {
            IdempotencyConflict::InFlight {
                raw_key,
                operation_id,
            } => (
                StatusCode::CONFLICT,
                Json(json!({
                    "class": "in_progress",
                    "retryable": true,
                    "key": raw_key,
                    "operation_id": operation_id,
                })),
            )
                .into_response(),
            IdempotencyConflict::PayloadMismatch { raw_key } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({
                    "class": "payload_mismatch",
                    "retryable": false,
                    "key": raw_key,
                })),
            )
                .into_response(),
        });

    let app = Router::new()
        .route(
            "/slow",
            post(move || {
                let e = Arc::clone(&entered_ref);
                let r = Arc::clone(&release_ref);
                async move {
                    e.notify_one();
                    r.notified().await;
                    Json(json!({ "ok": true }))
                }
            }),
        )
        .layer(idempotency(cache, config));

    let svc = app.clone();
    let first_task = tokio::spawn(async move {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/slow")
            .header("idempotency-key", "op-1")
            .body(Body::from(r#"{"v":1}"#))
            .unwrap();
        svc.oneshot(req).await.unwrap()
    });

    entered.notified().await;

    // 1. 在途同指纹冲突触发自定义 InFlight formatter
    let in_flight_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/slow")
                .header("idempotency-key", "op-1")
                .body(Body::from(r#"{"v":1}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(in_flight_resp.status(), StatusCode::CONFLICT);
    let in_flight_body: serde_json::Value = serde_json::from_slice(
        &in_flight_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(in_flight_body["class"], "in_progress");
    assert_eq!(in_flight_body["retryable"], true);
    assert_eq!(in_flight_body["key"], "op-1");
    assert!(in_flight_body["operation_id"].as_str().is_some());

    release.notify_one();
    assert_eq!(first_task.await.unwrap().status(), StatusCode::OK);

    // 2. 完成后不同指纹触发自定义 PayloadMismatch formatter
    let mismatch_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/slow")
                .header("idempotency-key", "op-1")
                .body(Body::from(r#"{"v":2}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mismatch_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let mismatch_body: serde_json::Value = serde_json::from_slice(
        &mismatch_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(mismatch_body["class"], "payload_mismatch");
    assert_eq!(mismatch_body["retryable"], false);
    assert_eq!(mismatch_body["key"], "op-1");
}
