use super::store::{decode_entry, request_fingerprint, storage_key, StoredEntry};
use super::{idempotency, IdempotencyConfig, IdempotencyKey, IDEMPOTENCY_OPERATION_ID_HEADER};
use crate::cache::{Cache, CachePlugin};
use crate::proptest_support::run_cases;
use axum::body::Body;
use axum::http::{HeaderValue, Method, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

async fn send_resp(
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
async fn idempotency_key_supports_direct_and_optional_extractors() {
    let (cache, mut running) = memory_cache().await;
    let router = Router::new()
        .route(
            "/required",
            post(|key: IdempotencyKey| async move {
                format!("{}|{}|{}", key.raw(), key.scoped(), key.operation_id())
            }),
        )
        .route(
            "/optional",
            post(|key: Option<IdempotencyKey>| async move {
                match key {
                    Some(k) => format!("some:{}", k.raw()),
                    None => "none".to_owned(),
                }
            }),
        )
        .layer(idempotency(cache, IdempotencyConfig::new()));

    let req = Request::builder()
        .method(Method::POST)
        .uri("/required")
        .header("idempotency-key", "direct-1")
        .body(Body::empty())
        .unwrap();
    let ok = send_resp(&router, req).await;
    assert_eq!(ok.0, StatusCode::OK);
    let op_id = ok.2.expect("operation_id header");
    assert_eq!(ok.3, format!("direct-1|-:direct-1|{op_id}"));

    let missing_req = Request::builder()
        .method(Method::POST)
        .uri("/required")
        .body(Body::empty())
        .unwrap();
    let missing = send_resp(&router, missing_req).await;
    assert_eq!(missing.0, StatusCode::BAD_REQUEST);
    assert!(missing.3.contains("cache_idempotency_key_required"));

    let opt_none_req = Request::builder()
        .method(Method::POST)
        .uri("/optional")
        .body(Body::empty())
        .unwrap();
    let opt_none = send_resp(&router, opt_none_req).await;
    assert_eq!(opt_none.0, StatusCode::OK);
    assert_eq!(opt_none.3, "none");

    let opt_some_req = Request::builder()
        .method(Method::POST)
        .uri("/optional")
        .header("idempotency-key", "opt-1")
        .body(Body::empty())
        .unwrap();
    let opt_some = send_resp(&router, opt_some_req).await;
    assert_eq!(opt_some.0, StatusCode::OK);
    assert_eq!(opt_some.3, "some:opt-1");

    running.shutdown().await.unwrap();
}

#[test]
fn proptest_decode_entry_handles_arbitrary_bytes_and_v1_compat() {
    run_cases(256, 0x1de0_5101, |rng, seed| {
        let random = rng.bytes(128);
        let _ = decode_entry(&random);

        let owner = rng.ident(4, 16);
        let fp = rng.ident(8, 32);
        let ts = rng.next_u64();
        let v1_in_flight = format!("in_flight:v1:{owner}:{fp}:{ts}");
        match decode_entry(v1_in_flight.as_bytes()) {
            StoredEntry::InFlight {
                fingerprint,
                operation_id,
            } => {
                assert_eq!(fingerprint, fp, "seed={seed}");
                assert_eq!(operation_id, None, "seed={seed}");
            }
            _ => panic!("expected v1 InFlight, seed={seed}"),
        }

        let body = rng.bytes(32);
        let status = *rng.choose(&[200u16, 201, 202, 400, 422]);
        let v1_done = format!(
            "done:v1:{}",
            json!({
                "fingerprint": fp,
                "status": status,
                "headers": [["content-type", b"text/plain".to_vec()]],
                "body": body,
            })
        );
        match decode_entry(v1_done.as_bytes()) {
            StoredEntry::Completed(record) => {
                assert_eq!(record.fingerprint, fp, "seed={seed}");
                assert_eq!(record.operation_id, None, "seed={seed}");
                assert_eq!(record.status, status, "seed={seed}");
                let resp = record.to_http_response(true);
                assert_eq!(resp.status().as_u16(), status, "seed={seed}");
                assert_eq!(
                    resp.headers()
                        .get("idempotency-replayed")
                        .and_then(|v| v.to_str().ok()),
                    Some("true"),
                    "seed={seed}"
                );
                assert!(
                    resp.headers()
                        .get(IDEMPOTENCY_OPERATION_ID_HEADER)
                        .is_none(),
                    "v1 record without operation_id must omit header, seed={seed}"
                );
            }
            _ => panic!("expected v1 Completed, seed={seed}"),
        }
    });
}

#[tokio::test]
async fn proptest_idempotency_state_machine_covers_replay_conflict_5xx_v1_and_bad_headers() {
    let (cache, mut running) = memory_cache().await;
    let hits = Arc::new(AtomicUsize::new(0));
    let fail_next = Arc::new(AtomicBool::new(false));
    let h = hits.clone();
    let f = fail_next.clone();
    let router = Router::new()
        .route(
            "/ops",
            post(move |key: IdempotencyKey, body: String| {
                let (h, f) = (h.clone(), f.clone());
                async move {
                    let n = h.fetch_add(1, Ordering::SeqCst) + 1;
                    if f.swap(false, Ordering::SeqCst) {
                        return (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response();
                    }
                    (StatusCode::CREATED, format!("n={n}|{}|{body}", key.raw())).into_response()
                }
            }),
        )
        .layer(idempotency(cache.clone(), IdempotencyConfig::new()));

    let mut cases = Vec::new();
    run_cases(24, 0x1de0_5102, |rng, seed| {
        cases.push((
            seed,
            format!("k-{seed:x}-{}", rng.ident(3, 12)),
            rng.ident(4, 20),
            rng.ident(4, 20),
            rng.bool(),
        ));
    });

    for (seed, key, payload_a, mut payload_b, test_5xx) in cases {
        if payload_a == payload_b {
            payload_b.push('x');
        }
        let before_hits = hits.load(Ordering::SeqCst);

        // 1. 重复头与纯空白头必须返回 400 且不触发 handler。
        let mut dup = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .body(Body::from(payload_a.clone()))
            .unwrap();
        dup.headers_mut()
            .append("idempotency-key", HeaderValue::from_str(&key).unwrap());
        dup.headers_mut()
            .append("idempotency-key", HeaderValue::from_str(&key).unwrap());
        let dup_resp = send_resp(&router, dup).await;
        assert_eq!(dup_resp.0, StatusCode::BAD_REQUEST, "seed={seed}");
        assert!(dup_resp.3.contains("task_invalid_idempotency_key"));

        let blank_req = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .header("idempotency-key", "   ")
            .body(Body::from(payload_a.clone()))
            .unwrap();
        let blank_resp = send_resp(&router, blank_req).await;
        assert_eq!(blank_resp.0, StatusCode::BAD_REQUEST, "seed={seed}");
        assert_eq!(hits.load(Ordering::SeqCst), before_hits, "seed={seed}");

        // 2. 5xx 旁路释放占坑，随后同键重试成功。
        if test_5xx {
            fail_next.store(true, Ordering::SeqCst);
            let req = Request::builder()
                .method(Method::POST)
                .uri("/ops")
                .header("idempotency-key", &key)
                .body(Body::from(payload_a.clone()))
                .unwrap();
            let err_resp = send_resp(&router, req).await;
            assert_eq!(err_resp.0, StatusCode::INTERNAL_SERVER_ERROR, "seed={seed}");
            assert_eq!(hits.load(Ordering::SeqCst), before_hits + 1, "seed={seed}");
        }
        let expected_after_first = hits.load(Ordering::SeqCst) + 1;

        // 3. 首次成功执行 + 完成重放 + 指纹冲突 409。
        let first_req = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .header("idempotency-key", &key)
            .body(Body::from(payload_a.clone()))
            .unwrap();
        let first = send_resp(&router, first_req).await;
        assert_eq!(first.0, StatusCode::CREATED, "seed={seed}");
        assert_eq!(first.1.as_deref(), Some("false"), "seed={seed}");
        let op_id = first.2.clone().expect("operation_id must be emitted");
        assert_eq!(hits.load(Ordering::SeqCst), expected_after_first);

        let replay_req = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .header("idempotency-key", &key)
            .body(Body::from(payload_a.clone()))
            .unwrap();
        let replay = send_resp(&router, replay_req).await;
        assert_eq!(replay.0, StatusCode::CREATED, "seed={seed}");
        assert_eq!(replay.1.as_deref(), Some("true"), "seed={seed}");
        assert_eq!(replay.2.as_deref(), Some(op_id.as_str()), "seed={seed}");
        assert_eq!(replay.3, first.3, "seed={seed}");
        assert_eq!(hits.load(Ordering::SeqCst), expected_after_first);

        let conflict_req = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .header("idempotency-key", &key)
            .body(Body::from(payload_b.clone()))
            .unwrap();
        let conflict = send_resp(&router, conflict_req).await;
        assert_eq!(conflict.0, StatusCode::CONFLICT, "seed={seed}");
        assert!(conflict.3.contains("idempotency_conflict"), "seed={seed}");
        assert_eq!(hits.load(Ordering::SeqCst), expected_after_first);

        // 4. 预写入 v1 缓存记录（in_flight:v1: 与 done:v1:），滚动升级期间绝不返回 503 且省略 operation_id 头。
        let v1_in_flight_key = format!("v1-in-{seed:x}");
        let fp = request_fingerprint(&Method::POST, "/ops", payload_a.as_bytes());
        cache
            .insert_with_ttl(
                storage_key("default", &format!("-:{v1_in_flight_key}")),
                format!("in_flight:v1:owner01:{fp}:1700000000000").into_bytes(),
                Duration::from_secs(60),
            )
            .await
            .unwrap();
        let v1_in_req = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .header("idempotency-key", &v1_in_flight_key)
            .body(Body::from(payload_a.clone()))
            .unwrap();
        let v1_in_resp = send_resp(&router, v1_in_req).await;
        assert_eq!(v1_in_resp.0, StatusCode::CONFLICT, "seed={seed}");
        assert!(v1_in_resp
            .3
            .contains("cache_idempotency_in_flight_conflict"));
        assert!(v1_in_resp.2.is_none(), "v1 in_flight has no operation_id");

        let v1_done_key = format!("v1-done-{seed:x}");
        let v1_done_raw = format!(
            "done:v1:{}",
            json!({
                "fingerprint": fp,
                "status": 200,
                "headers": [["content-type", b"text/plain".to_vec()]],
                "body": b"legacy-v1".to_vec(),
            })
        );
        cache
            .insert_with_ttl(
                storage_key("default", &format!("-:{v1_done_key}")),
                v1_done_raw.into_bytes(),
                Duration::from_secs(60),
            )
            .await
            .unwrap();
        let v1_done_req = Request::builder()
            .method(Method::POST)
            .uri("/ops")
            .header("idempotency-key", &v1_done_key)
            .body(Body::from(payload_a))
            .unwrap();
        let v1_done_resp = send_resp(&router, v1_done_req).await;
        assert_eq!(v1_done_resp.0, StatusCode::OK, "seed={seed}");
        assert_eq!(v1_done_resp.1.as_deref(), Some("true"), "seed={seed}");
        assert!(v1_done_resp.2.is_none(), "v1 done omits operation_id");
        assert_eq!(v1_done_resp.3, "legacy-v1", "seed={seed}");
    }

    // 5. 并发在途占坑：第二个请求收到 409 与同一 operation_id。
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (e, r) = (entered.clone(), release.clone());
    let conc_router = Router::new()
        .route(
            "/slow",
            post(move |key: IdempotencyKey| {
                let (e, r) = (e.clone(), r.clone());
                async move {
                    e.notify_one();
                    r.notified().await;
                    (StatusCode::OK, key.operation_id().to_owned())
                }
            }),
        )
        .layer(idempotency(cache, IdempotencyConfig::new()));

    let r1 = conc_router.clone();
    let handle = tokio::spawn(async move {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/slow")
            .header("idempotency-key", "conc-prop-1")
            .body(Body::from("body"))
            .unwrap();
        send_resp(&r1, req).await
    });
    entered.notified().await;

    let second_req = Request::builder()
        .method(Method::POST)
        .uri("/slow")
        .header("idempotency-key", "conc-prop-1")
        .body(Body::from("body"))
        .unwrap();
    let second = send_resp(&conc_router, second_req).await;
    assert_eq!(second.0, StatusCode::CONFLICT);
    let in_flight_op = second.2.expect("in-flight 409 carries operation_id");

    release.notify_one();
    let first = handle.await.unwrap();
    assert_eq!(first.0, StatusCode::OK);
    assert_eq!(first.2.as_deref(), Some(in_flight_op.as_str()));
    assert_eq!(first.3, in_flight_op);

    running.shutdown().await.unwrap();
}
