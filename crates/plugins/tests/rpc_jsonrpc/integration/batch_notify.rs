use crate::EchoInput;
use crate::support::{boot, serve_router, with_test_context};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::http_client::{FakeResponse, HttpClient, HttpClientConfig, HttpFake, Method};
use kxed_plugins::rpc::jsonrpc::{
    INVALID_REQUEST, JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient, JsonRpcClientError,
    JsonRpcPlugin,
};
use kxed_runtime::procedure::mutation;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

static BATCH_NOTIFY_HITS: AtomicUsize = AtomicUsize::new(0);

#[mutation(name = "jrpc.batch_notify_probe", public)]
async fn batch_notify_probe(_ctx: &AppCtx, input: EchoInput) -> Result<String, AppErr> {
    BATCH_NOTIFY_HITS.fetch_add(1, Ordering::SeqCst);
    Ok(input.text)
}

fn build_batch(count: usize, call_index: Option<usize>) -> Vec<JsonRpcBatchItem> {
    (0..count)
        .map(|index| {
            let params = json!({ "text": "sample" });
            if Some(index) == call_index {
                JsonRpcBatchItem::call("jrpc.batch_notify_probe", params)
            } else {
                JsonRpcBatchItem::notification("jrpc.batch_notify_probe", params)
            }
        })
        .collect()
}

#[tokio::test]
async fn jsonrpc_client_batch_surfaces_server_rejection_for_notification_only_batches() {
    // 默认上限 32：32 条纯通知成功返回 Notified，33 条纯通知与混合批均返回 Remote(-32600) 且零执行。
    {
        let mut running = boot(JsonRpcPlugin::new()).await;
        let base = serve_router(with_test_context(
            running.http().unwrap(),
            running.app_state(),
        ))
        .await;
        let client = JsonRpcClient::new(
            HttpClient::new(&HttpClientConfig::default()).unwrap(),
            format!("{base}/jsonrpc"),
        );

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let ok_32 = client.batch(&build_batch(32, None)).await.unwrap();
        assert_eq!(ok_32, vec![JsonRpcBatchOutcome::Notified; 32]);
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 32);

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let err_33_notify = client.batch(&build_batch(33, None)).await.unwrap_err();
        assert_eq!(
            err_33_notify.remote_error().map(|e| e.code),
            Some(INVALID_REQUEST)
        );
        assert!(matches!(err_33_notify, JsonRpcClientError::Remote(_)));
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 0);

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let err_33_mixed = client.batch(&build_batch(33, Some(32))).await.unwrap_err();
        assert_eq!(
            err_33_mixed.remote_error().map(|e| e.code),
            Some(INVALID_REQUEST)
        );
        assert!(matches!(err_33_mixed, JsonRpcClientError::Remote(_)));
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 0);

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let mixed_ok = client.batch(&build_batch(2, Some(0))).await.unwrap();
        assert_eq!(
            mixed_ok,
            vec![
                JsonRpcBatchOutcome::Result(json!("sample")),
                JsonRpcBatchOutcome::Notified,
            ]
        );
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 2);

        running.shutdown().await.unwrap();
    }

    // 上限 1：1 条通知成功，2 条纯通知与两种顺序的混合批均返回 Remote(-32600) 且零执行。
    {
        let mut running = boot(JsonRpcPlugin::new().with_max_batch_size(1)).await;
        let base = serve_router(with_test_context(
            running.http().unwrap(),
            running.app_state(),
        ))
        .await;
        let client = JsonRpcClient::new(
            HttpClient::new(&HttpClientConfig::default()).unwrap(),
            format!("{base}/jsonrpc"),
        );

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let ok_1 = client.batch(&build_batch(1, None)).await.unwrap();
        assert_eq!(ok_1, vec![JsonRpcBatchOutcome::Notified]);
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 1);

        for call_index in [None, Some(0), Some(1)] {
            let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
            let err = client.batch(&build_batch(2, call_index)).await.unwrap_err();
            assert_eq!(err.remote_error().map(|e| e.code), Some(INVALID_REQUEST));
            assert!(matches!(err, JsonRpcClientError::Remote(_)));
            assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 0);
        }

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let ok_call = client.batch(&build_batch(1, Some(0))).await.unwrap();
        assert_eq!(ok_call, vec![JsonRpcBatchOutcome::Result(json!("sample"))]);
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 1);

        running.shutdown().await.unwrap();
    }

    // 禁用批量：纯通知与混合批均返回 Remote(-32600) 且零执行。
    {
        let mut running = boot(JsonRpcPlugin::new().with_batch_enabled(false)).await;
        let base = serve_router(with_test_context(
            running.http().unwrap(),
            running.app_state(),
        ))
        .await;
        let client = JsonRpcClient::new(
            HttpClient::new(&HttpClientConfig::default()).unwrap(),
            format!("{base}/jsonrpc"),
        );

        for call_index in [None, Some(1)] {
            let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
            let err = client.batch(&build_batch(2, call_index)).await.unwrap_err();
            assert_eq!(err.remote_error().map(|e| e.code), Some(INVALID_REQUEST));
            assert!(matches!(err, JsonRpcClientError::Remote(_)));
            assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 0);
        }

        running.shutdown().await.unwrap();
    }

    // 禁用通知：2 条纯通知返回数组中两个 -32600，客户端返回 Remote(-32600) 且零执行；混合批返回 Protocol 错误，其中的调用已执行 1 次。
    {
        let mut running = boot(JsonRpcPlugin::new().with_notifications_enabled(false)).await;
        let base = serve_router(with_test_context(
            running.http().unwrap(),
            running.app_state(),
        ))
        .await;
        let client = JsonRpcClient::new(
            HttpClient::new(&HttpClientConfig::default()).unwrap(),
            format!("{base}/jsonrpc"),
        );

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let err_notify_only = client.batch(&build_batch(2, None)).await.unwrap_err();
        assert_eq!(
            err_notify_only.remote_error().map(|e| e.code),
            Some(INVALID_REQUEST)
        );
        assert!(matches!(err_notify_only, JsonRpcClientError::Remote(_)));
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 0);

        let before = BATCH_NOTIFY_HITS.load(Ordering::SeqCst);
        let err_mixed = client.batch(&build_batch(2, Some(1))).await.unwrap_err();
        assert!(matches!(err_mixed, JsonRpcClientError::Protocol { .. }));
        assert_eq!(BATCH_NOTIFY_HITS.load(Ordering::SeqCst) - before, 1);

        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn jsonrpc_client_notification_batch_handles_empty_200_and_malformed_replies() {
    let endpoint = "https://rpc.example.test/jsonrpc";
    let fake = HttpFake::new().route(Method::POST, endpoint, |request| {
        let items: Vec<serde_json::Value> = request.json().unwrap();
        match items[0]["method"].as_str().unwrap() {
            "empty.200" => FakeResponse::text("").with_status(200),
            "empty.array" => FakeResponse::json(&json!([])),
            "unexpected.result" => FakeResponse::json(&json!([
                { "jsonrpc": "2.0", "id": null, "result": "ok" }
            ])),
            "bad.version" => FakeResponse::json(&json!({
                "jsonrpc": "1.0",
                "id": null,
                "error": { "code": -32600, "message": "invalid" }
            })),
            _ => FakeResponse::status(204),
        }
    });
    let client = JsonRpcClient::new(HttpClient::fake(&fake), endpoint);

    let ok_empty = client
        .batch(&[JsonRpcBatchItem::notification("empty.200", json!({}))])
        .await
        .unwrap();
    assert_eq!(ok_empty, vec![JsonRpcBatchOutcome::Notified]);

    for method in ["empty.array", "unexpected.result", "bad.version"] {
        let err = client
            .batch(&[JsonRpcBatchItem::notification(method, json!({}))])
            .await
            .unwrap_err();
        assert!(
            matches!(err, JsonRpcClientError::Protocol { .. }),
            "{method}: {err:?}"
        );
    }
}
