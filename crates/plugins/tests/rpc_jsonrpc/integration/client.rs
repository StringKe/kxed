use crate::support::{boot, serve_router, with_test_context};
use crate::{AddInput, EchoInput, NOTIFY_HITS};
use kxed_plugins::http_client::{
    FakeResponse, HttpClient, HttpClientConfig, HttpClientError, HttpFake, Method,
};
use kxed_plugins::rpc::jsonrpc::{
    JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient, JsonRpcClientError, JsonRpcPlugin,
};
use serde_json::{json, Value};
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
