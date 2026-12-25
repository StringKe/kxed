use crate::support::{boot, serve_router, with_test_context};
use crate::{AddInput, EchoInput, NOTIFY_HITS};
use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use kxed_plugins::http_client::{
    FakeResponse, HttpClient, HttpClientConfig, HttpClientError, HttpFake, Method,
};
use kxed_plugins::rpc::jsonrpc::{
    JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient, JsonRpcClientError, JsonRpcId,
    JsonRpcPlugin,
};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn jsonrpc_client_works_with_http_fake_for_calls_batches_and_errors() {
    let fake = HttpFake::new().route(Method::POST, "https://rpc.example.com/jsonrpc", |request| {
        let body: Value = serde_json::from_slice(request.body()).unwrap();
        if let Some(items) = body.as_array() {
            // 故意反序返回批量结果以验证客户端按 id 对齐顺序
            let mut replies: Vec<Value> = items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id")?.clone();
                    let method = item["method"].as_str().unwrap();
                    if method == "fail.me" {
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32009, "message": "already exists", "data": { "code": "rpc_conflict" } }
                        }))
                    } else {
                        Some(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "echo": method }
                        }))
                    }
                })
                .collect();
            replies.reverse();
            return FakeResponse::json(&replies);
        }
        if body.get("id").is_none() {
            return FakeResponse::status(204);
        }
        let id = body["id"].clone();
        match body["method"].as_str().unwrap() {
            "math.add" => {
                let sum = body["params"]["left"].as_i64().unwrap()
                    + body["params"]["right"].as_i64().unwrap();
                FakeResponse::json(&json!({ "jsonrpc": "2.0", "id": id, "result": sum }))
            }
            "void.op" => {
                FakeResponse::json(&json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }))
            }
            "remote.err" => FakeResponse::json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32001, "message": "unauthorized", "data": { "code": "unauthorized", "status": 401 } }
            })),
            "slow.timeout" => FakeResponse::timeout(),
            "bad.id" => FakeResponse::json(&json!({ "jsonrpc": "2.0", "id": 999999, "result": 1 })),
            _ => FakeResponse::json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "method not found" }
            })),
        }
    });

    let client = JsonRpcClient::new(HttpClient::fake(&fake), "https://rpc.example.com/jsonrpc")
        .with_bearer_token("tok-123")
        .with_header("x-tenant", "acme")
        .with_timeout(Duration::from_secs(5));

    let sum: i64 = client
        .call("math.add", &AddInput { left: 7, right: 35 })
        .await
        .unwrap();
    assert_eq!(sum, 42);

    // 验证 result: null 正确反序列化为 ()
    let unit: () = client.call("void.op", &()).await.unwrap();
    assert_eq!(unit, ());

    // call_raw
    let raw = client
        .call_raw("math.add", json!({ "left": 1, "right": 2 }))
        .await
        .unwrap();
    assert_eq!(raw, json!(3));

    // notify
    client
        .notify("audit.log", &EchoInput { text: "ok".into() })
        .await
        .unwrap();

    // 批量调用 + 混合 notification + 乱序还原
    let outcomes = client
        .batch(&[
            JsonRpcBatchItem::call("first.op", json!({})),
            JsonRpcBatchItem::notification("notify.op", json!({ "k": 1 })),
            JsonRpcBatchItem::call("fail.me", json!({})),
            JsonRpcBatchItem::call("last.op", json!({})),
        ])
        .await
        .unwrap();
    assert_eq!(outcomes.len(), 4);
    assert_eq!(
        outcomes[0],
        JsonRpcBatchOutcome::Result(json!({ "echo": "first.op" }))
    );
    assert_eq!(outcomes[1], JsonRpcBatchOutcome::Notified);
    match &outcomes[2] {
        JsonRpcBatchOutcome::Error(error) => assert_eq!(error.code, -32009),
        other => panic!("expected remote error, got {other:?}"),
    }
    assert_eq!(
        outcomes[3],
        JsonRpcBatchOutcome::Result(json!({ "echo": "last.op" }))
    );

    // 远端业务错误区分
    let remote = client
        .call_raw("remote.err", Value::Null)
        .await
        .unwrap_err();
    assert!(remote.is_remote());
    assert_eq!(remote.remote_error().unwrap().code, -32001);

    // 超时传输错误区分
    let timeout = client
        .call_raw("slow.timeout", Value::Null)
        .await
        .unwrap_err();
    assert!(timeout.is_timeout());
    assert!(matches!(
        timeout.transport_error(),
        Some(HttpClientError::Timeout { .. })
    ));

    // 响应 id 不匹配 -> Protocol 错误
    let mismatched = client.call_raw("bad.id", Value::Null).await.unwrap_err();
    assert!(matches!(mismatched, JsonRpcClientError::Protocol { .. }));

    // 请求头已正确发出
    fake.assert_sent(|recorded| {
        recorded.header("authorization") == Some("Bearer tok-123")
            && recorded.header("x-tenant") == Some("acme")
    });
}

#[tokio::test]
async fn jsonrpc_client_inherits_http_client_ssrf_protection() {
    let http = HttpClient::new(&HttpClientConfig::default()).unwrap();
    let client = JsonRpcClient::new(http, "http://127.0.0.1:9/jsonrpc").only_public_targets();
    let error = client.call_raw("jrpc.ping", Value::Null).await.unwrap_err();
    assert!(matches!(
        error,
        JsonRpcClientError::Transport(HttpClientError::PrivateTarget { .. })
    ));
}

#[tokio::test]
async fn jsonrpc_client_and_server_complete_end_to_end_round_trip() {
    let mut running =
        boot(JsonRpcPlugin::new().with_method_alias("report.fact.list", "jrpc.fact_list")).await;
    let router = with_test_context(running.http().unwrap(), running.app_state());
    let base = serve_router(router).await;

    let http = HttpClient::new(&HttpClientConfig::default()).unwrap();
    let client = JsonRpcClient::new(http, format!("{base}/jsonrpc"));

    let facts: Vec<String> = client.call("report.fact.list", &()).await.unwrap();
    assert_eq!(facts, vec!["f1", "f2"]);

    let before = NOTIFY_HITS.load(Ordering::SeqCst);
    let outcomes = client
        .batch(&[
            JsonRpcBatchItem::call_typed("jrpc.add", &AddInput { left: 10, right: 5 }).unwrap(),
            JsonRpcBatchItem::notification("jrpc.record_notify", json!({ "text": "e2e" })),
            JsonRpcBatchItem::call("jrpc.fail_business", json!({ "text": "conflict" })),
        ])
        .await
        .unwrap();
    assert_eq!(NOTIFY_HITS.load(Ordering::SeqCst), before + 1);
    assert_eq!(outcomes[0], JsonRpcBatchOutcome::Result(json!(15)));
    assert_eq!(outcomes[1], JsonRpcBatchOutcome::Notified);
    match &outcomes[2] {
        JsonRpcBatchOutcome::Error(err) => {
            assert_eq!(err.code, -32009);
            assert_eq!(err.data.as_ref().unwrap()["code"], "rpc_conflict");
        }
        other => panic!("expected error, got {other:?}"),
    }

    running.shutdown().await.unwrap();
}

#[test]
fn jsonrpc_client_debug_redacts_bearer_token() {
    let token = "tok_live_super_secret_rpc_token";
    let http = HttpClient::new(&HttpClientConfig::default()).expect("http client");
    let client = JsonRpcClient::new(http, "https://rpc.example").with_bearer_token(token);
    let debug = format!("{client:?}");
    assert!(!debug.contains(token), "{debug}");
    assert!(debug.contains("[redacted]"), "{debug}");
}

#[tokio::test]
async fn jsonrpc_client_explicit_id_supports_string_idempotency_key_and_rejects_mismatch() {
    let fake = HttpFake::new().route(Method::POST, "https://rpc.example.com/jsonrpc", |request| {
        let body: Value = serde_json::from_slice(request.body()).unwrap();
        let id = body["id"].clone();
        match body["method"].as_str().unwrap() {
            "wallet.debit" => FakeResponse::json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "settled": true, "echo_id": body["id"] }
            })),
            "math.add" => {
                let sum = body["params"]["left"].as_i64().unwrap()
                    + body["params"]["right"].as_i64().unwrap();
                FakeResponse::json(&json!({ "jsonrpc": "2.0", "id": id, "result": sum }))
            }
            "wallet.wrong_id" => FakeResponse::json(&json!({
                "jsonrpc": "2.0",
                "id": "idem-other-999",
                "result": { "settled": true }
            })),
            _ => FakeResponse::status(404),
        }
    });

    let client = JsonRpcClient::new(HttpClient::fake(&fake), "https://rpc.example.com/jsonrpc");

    // 显式字符串幂等号 id
    let raw = client
        .call_raw_with_id(
            "idem-bet-20261217-001",
            "wallet.debit",
            json!({ "amount": 100 }),
        )
        .await
        .unwrap();
    assert_eq!(raw["settled"], true);
    assert_eq!(raw["echo_id"], "idem-bet-20261217-001");

    // 显式数值 id + 强类型返回
    let sum: i64 = client
        .call_with_id(
            JsonRpcId::from(7001_u64),
            "math.add",
            &AddInput {
                left: 19,
                right: 23,
            },
        )
        .await
        .unwrap();
    assert_eq!(sum, 42);

    // 服务端返回不匹配的 id 必须被严格拒绝
    let mismatched = client
        .call_raw_with_id("idem-bet-expected", "wallet.wrong_id", json!({}))
        .await
        .unwrap_err();
    assert!(matches!(mismatched, JsonRpcClientError::Protocol { .. }));

    fake.assert_sent(|recorded| {
        let body: Value = serde_json::from_slice(recorded.body()).unwrap();
        body["method"] == "wallet.debit" && body["id"] == "idem-bet-20261217-001"
    });
}

#[tokio::test]
async fn jsonrpc_client_non_2xx_structured_errors_expose_http_status_and_platform_code() {
    let fake = HttpFake::new().route(Method::POST, "https://rpc.example.com/jsonrpc", |request| {
        let body: Value = serde_json::from_slice(request.body()).unwrap();
        let id = body["id"].clone();
        match body["method"].as_str().unwrap() {
            "err.408" => FakeResponse::json(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32054,
                    "message": "request timeout",
                    "data": { "platform_code": "PLAT_TIMEOUT_408" }
                }
            }))
            .with_status(408),
            "err.429" => FakeResponse::json(&json!({
                "error": "rate_limited",
                "message": "too many requests",
                "platform_code": "PLAT_RATE_LIMIT_429"
            }))
            .with_status(429)
            .header("retry-after", "3"),
            "err.503" => FakeResponse::json(&json!({
                "status": 503,
                "error": "unavailable",
                "message": "maintenance",
                "details": { "platform_code": "PLAT_MAINTENANCE_503" }
            }))
            .with_status(503),
            _ => FakeResponse::status(500),
        }
    });

    let client = JsonRpcClient::new(HttpClient::fake(&fake), "https://rpc.example.com/jsonrpc");

    // 408：带 JSON-RPC 错误信封与 error.data.platform_code
    let err_408 = client
        .call_raw_with_id("idem-408", "err.408", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err_408.http_status(), Some(StatusCode::REQUEST_TIMEOUT));
    assert_eq!(err_408.platform_code().as_deref(), Some("PLAT_TIMEOUT_408"));
    assert_eq!(err_408.remote_error().unwrap().code, -32054);
    assert!(err_408.is_remote());
    assert_eq!(
        AppErr::from(err_408).status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    // 429：带平铺结构化 JSON 与 Retry-After 头
    let err_429 = client
        .call_raw_with_id("idem-429", "err.429", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err_429.http_status(), Some(StatusCode::TOO_MANY_REQUESTS));
    assert_eq!(
        err_429.platform_code().as_deref(),
        Some("PLAT_RATE_LIMIT_429")
    );
    assert_eq!(err_429.retry_after(), Some(Duration::from_secs(3)));
    assert_eq!(err_429.error_body().unwrap()["error"], "rate_limited");
    assert!(matches!(
        err_429.transport_error(),
        Some(HttpClientError::Status { .. })
    ));

    // 503：带 details.platform_code 结构化错误体
    let err_503 = client
        .call_raw_with_id("idem-503", "err.503", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err_503.http_status(), Some(StatusCode::SERVICE_UNAVAILABLE));
    assert_eq!(
        err_503.platform_code().as_deref(),
        Some("PLAT_MAINTENANCE_503")
    );
    assert_eq!(err_503.error_body().unwrap()["error"], "unavailable");
    assert_eq!(
        AppErr::from(err_503).status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}
