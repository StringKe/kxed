use crate::NOTIFY_HITS;
use crate::support::{boot, post_json, with_test_context};
use kxed_core::http::StatusCode;
use kxed_plugins::rpc::jsonrpc::{INVALID_REQUEST, JsonRpcPlugin};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn single_calls_aliases_prefixes_and_unit_results_follow_jsonrpc_2_0() {
    let mut running = boot(
        JsonRpcPlugin::new()
            .with_method_alias("report.fact.list", "jrpc.fact_list")
            .with_method_alias("users.merge", "jrpc.merge_users")
            .with_prefix_mapping("legacy.", "jrpc."),
    )
    .await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "jrpc.add", "params": { "left": 20, "right": 22 } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        reply.unwrap(),
        json!({ "jsonrpc": "2.0", "result": 42, "id": 1 })
    );

    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "req-alias", "method": "report.fact.list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply.unwrap()["result"], json!(["f1", "f2"]));

    // 老 PHP 客户端常对无参方法传 `params: []`
    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "legacy.ping", "params": [] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply.unwrap()["result"], json!("pong"));

    // 返回 () 的 procedure 必须显式包含 `"result": null`
    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "jrpc.noop" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = reply.unwrap();
    assert!(body.as_object().unwrap().contains_key("result"));
    assert_eq!(body["result"], Value::Null);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn batch_and_notification_semantics_match_jsonrpc_spec() {
    let mut running = boot(JsonRpcPlugin::new().with_max_batch_size(3)).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let before = NOTIFY_HITS.load(Ordering::SeqCst);
    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "method": "jrpc.record_notify", "params": { "text": "one" } }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reply.is_none());
    assert_eq!(NOTIFY_HITS.load(Ordering::SeqCst), before + 1);

    // 混合批量：正常请求 + Notification + 非法条目
    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!([
            { "jsonrpc": "2.0", "id": 10, "method": "jrpc.ping" },
            { "jsonrpc": "2.0", "method": "jrpc.record_notify", "params": { "text": "two" } },
            { "jsonrpc": "1.0", "id": 11, "method": "jrpc.ping" }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(NOTIFY_HITS.load(Ordering::SeqCst), before + 2);
    let list = reply.unwrap();
    let array = list.as_array().unwrap();
    assert_eq!(
        array.len(),
        2,
        "notification must be omitted from batch response"
    );
    assert_eq!(array[0]["id"], 10);
    assert_eq!(array[0]["result"], "pong");
    assert_eq!(array[1]["id"], 11);
    assert_eq!(array[1]["error"]["code"], INVALID_REQUEST);

    // 全 Notification 批量返回 204 无响应体
    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!([
            { "jsonrpc": "2.0", "method": "jrpc.record_notify", "params": { "text": "n1" } },
            { "jsonrpc": "2.0", "method": "jrpc.record_notify", "params": { "text": "n2" } }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(reply.is_none());
    assert_eq!(NOTIFY_HITS.load(Ordering::SeqCst), before + 4);

    // 空数组与超批上限均返 -32600
    let (status, reply) = post_json(&http, "/jsonrpc", &[], &json!([])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply.unwrap()["error"]["code"], INVALID_REQUEST);

    let (status, reply) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!([
            { "jsonrpc": "2.0", "id": 1, "method": "jrpc.ping" },
            { "jsonrpc": "2.0", "id": 2, "method": "jrpc.ping" },
            { "jsonrpc": "2.0", "id": 3, "method": "jrpc.ping" },
            { "jsonrpc": "2.0", "id": 4, "method": "jrpc.ping" }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply.unwrap()["error"]["code"], INVALID_REQUEST);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn omitted_params_preserve_defaults_while_explicit_null_fails_and_unit_succeeds() {
    let mut running = boot(JsonRpcPlugin::new()).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 省略 params -> 触发默认对象并保留自定义默认值 page=7。
    let (status, omitted) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "jrpc.default_page" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(omitted.unwrap()["result"], 7);

    // 显式 "params": null -> 不静默转成 {}，返回 -32602。
    let (status, explicit_null) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "jrpc.default_page", "params": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(explicit_null.unwrap()["error"]["code"], -32602);

    // 无参 () procedure：省略、null、[] 均成功。
    for (id, payload) in [
        (
            3,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "jrpc.ping" }),
        ),
        (
            4,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "jrpc.ping", "params": null }),
        ),
        (
            5,
            json!({ "jsonrpc": "2.0", "id": 5, "method": "jrpc.ping", "params": [] }),
        ),
    ] {
        let (status, reply) = post_json(&http, "/jsonrpc", &[], &payload).await;
        assert_eq!(status, StatusCode::OK);
        let body = reply.unwrap();
        assert_eq!(body["id"], id);
        assert_eq!(body["result"], "pong");
    }

    running.shutdown().await.unwrap();
}
