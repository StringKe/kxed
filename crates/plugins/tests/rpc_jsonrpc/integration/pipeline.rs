use crate::IDEMPOTENT_EXECUTIONS;
use crate::support::{boot, post_json, post_raw, with_test_context};
use kxed_core::http::{Router, StatusCode};
use kxed_core::plugin::Plugin;
use kxed_core::testing::PluginHarness;
use kxed_plugins::rpc::jsonrpc::{
    INTERNAL_ERROR, INVALID_PARAMS, JsonRpcPlugin, METHOD_NOT_FOUND, PARSE_ERROR,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn explicit_api_versions_apply_to_single_and_batched_calls() {
    fn entries(value: &Value) -> &[Value] {
        match value {
            Value::Array(items) => items,
            _ => std::slice::from_ref(value),
        }
    }

    let mut running = PluginHarness::new()
        .config_override("rpc.min_api_version", 2)
        .plugin(JsonRpcPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = with_test_context(running.http().unwrap(), running.app_state());
    let calls = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "jrpc.ping" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "jrpc.add", "params": { "left": 3, "right": 4 } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "jrpc.removed" }),
    ];
    for (header, allowed) in [
        (Some("1"), false),
        (Some("invalid"), false),
        (Some("4294967296"), false),
        (Some("2"), true),
        (Some("4294967295"), true),
        (None, true),
    ] {
        let headers: Vec<_> = header.map(|v| ("x-kxed-api", v)).into_iter().collect();
        for request in calls.iter().chain([&json!(calls)]) {
            let (status, response) = post_json(&http, "/jsonrpc", &headers, request).await;
            assert_eq!(status, StatusCode::OK);
            let response = response.unwrap();
            assert_eq!(request.is_array(), response.is_array());
            let replies = entries(&response);
            let expected = entries(request);
            assert_eq!(replies.len(), expected.len());
            for call in expected {
                let reply = replies.iter().find(|r| r["id"] == call["id"]).unwrap();
                assert_eq!(reply["jsonrpc"], "2.0");
                if !allowed {
                    assert_eq!(reply["error"]["code"], -32026, "{header:?} {reply}");
                    assert_eq!(reply["error"]["data"]["code"], "rpc_upgrade_required");
                    assert_eq!(reply["error"]["data"]["status"], 426);
                } else if call["method"] == "jrpc.removed" {
                    assert_eq!(reply["error"]["code"], METHOD_NOT_FOUND);
                } else {
                    assert!(reply["error"].is_null());
                    match call["method"].as_str() {
                        Some("jrpc.ping") => assert_eq!(reply["result"], "pong"),
                        Some("jrpc.add") => assert_eq!(reply["result"], 7),
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn protocol_and_application_errors_map_to_standard_codes_with_structured_data() {
    let mut running = boot(JsonRpcPlugin::new()).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (status, bytes) = post_raw(&http, "/jsonrpc", &[], "{not valid json").await;
    assert_eq!(status, StatusCode::OK);
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["error"]["code"], PARSE_ERROR);

    let (_, missing) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "jrpc.does_not_exist" }),
    )
    .await;
    assert_eq!(missing.unwrap()["error"]["code"], METHOD_NOT_FOUND);

    // internal procedure 对外保持不可见
    let (_, hidden) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "jrpc.hidden_job" }),
    )
    .await;
    assert_eq!(hidden.unwrap()["error"]["code"], METHOD_NOT_FOUND);

    // Garde 校验失败映射到 -32602 并附带 violations
    let (_, invalid) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "jrpc.add", "params": { "left": -5, "right": 1 } }),
    )
    .await;
    let invalid_err = invalid.unwrap();
    assert_eq!(invalid_err["error"]["code"], INVALID_PARAMS);
    assert_eq!(invalid_err["error"]["data"]["code"], "validation_failed");
    assert_eq!(invalid_err["error"]["data"]["status"], 422);

    // 业务 409 与 503 + retry_after_seconds 映射到 -32000..-32099
    let (_, conflict) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "jrpc.fail_business", "params": { "text": "conflict" } }),
    )
    .await;
    let conflict = conflict.unwrap();
    assert_eq!(conflict["error"]["code"], -32009);
    assert_eq!(conflict["error"]["data"]["code"], "rpc_conflict");
    assert_eq!(conflict["error"]["data"]["status"], 409);

    let (_, unavailable) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 5, "method": "jrpc.fail_business", "params": { "text": "unavailable" } }),
    )
    .await;
    let unavailable = unavailable.unwrap();
    assert_eq!(unavailable["error"]["code"], -32053);
    assert_eq!(unavailable["error"]["data"]["retry_after_seconds"], 60);

    // 500 内部错误映射到 -32603 且不泄露敏感 detail
    let (_, internal) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 6, "method": "jrpc.fail_business", "params": { "text": "internal" } }),
    )
    .await;
    let internal = internal.unwrap();
    assert_eq!(internal["error"]["code"], INTERNAL_ERROR);
    assert!(!internal.to_string().contains("secret database password"));

    // 订阅过程不能经 JSON-RPC 值调用执行
    let (_, stream_err) = post_json(
        &http,
        "/jsonrpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "jrpc.events" }),
    )
    .await;
    assert_eq!(
        stream_err.unwrap()["error"]["data"]["code"],
        kxed_runtime::procedure::TRANSPORT_UNSUPPORTED.code
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn jsonrpc_enforces_auth_roles_rate_limit_idempotency_and_origin_checks() {
    let mut running = boot(
        JsonRpcPlugin::new()
            .with_path("/api/rpc")
            .with_method_alias("users.merge", "jrpc.merge_users"),
    )
    .await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (_, unauth) = post_json(
        &http,
        "/api/rpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "users.merge", "params": { "text": "u1" } }),
    )
    .await;
    assert_eq!(unauth.unwrap()["error"]["code"], -32001);

    let (_, forbidden) = post_json(
        &http,
        "/api/rpc",
        &[("x-test-user", "guest")],
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "users.merge", "params": { "text": "u1" } }),
    )
    .await;
    assert_eq!(forbidden.unwrap()["error"]["code"], -32003);

    let (_, ok) = post_json(
        &http,
        "/api/rpc",
        &[("x-test-user", "admin"), ("idempotency-key", "merge-42")],
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "users.merge", "params": { "text": "u1" } }),
    )
    .await;
    let ok = ok.unwrap();
    assert_eq!(ok["result"]["actor"], "admin");
    assert_eq!(ok["result"]["idempotency_key"], "user:5:admin:merge-42");

    let (_, first) = post_json(
        &http,
        "/api/rpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "jrpc.limited" }),
    )
    .await;
    assert_eq!(first.unwrap()["result"], "allowed");

    let (_, second) = post_json(
        &http,
        "/api/rpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": 5, "method": "jrpc.limited" }),
    )
    .await;
    let second = second.unwrap();
    assert_eq!(second["error"]["code"], -32029);
    assert_eq!(second["error"]["data"]["retry_after_seconds"], 15);

    let (wrong_ct, _) = post_raw(
        &http,
        "/api/rpc",
        &[("content-type", "text/plain")],
        r#"{"jsonrpc":"2.0","id":6,"method":"jrpc.ping"}"#,
    )
    .await;
    assert_eq!(wrong_ct, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let (cross_site, _) = post_raw(
        &http,
        "/api/rpc",
        &[
            ("x-test-user", "admin"),
            ("x-test-scheme", "session"),
            ("sec-fetch-site", "cross-site"),
        ],
        r#"{"jsonrpc":"2.0","id":7,"method":"jrpc.ping"}"#,
    )
    .await;
    assert_eq!(cross_site, StatusCode::FORBIDDEN);

    running.shutdown().await.unwrap();
}

#[test]
fn invalid_jsonrpc_plugin_configurations_are_rejected_at_check_config() {
    let config = kxed_core::ConfigLoader::testing().load().unwrap();
    let probe = kxed_core::plugin::ProcessLocalProbe::new(config, Vec::new());
    assert!(
        JsonRpcPlugin::new()
            .with_path("no-leading-slash")
            .check_config(&probe)
            .is_err()
    );
    assert!(
        JsonRpcPlugin::new()
            .with_max_batch_size(0)
            .check_config(&probe)
            .is_err()
    );
    assert!(
        JsonRpcPlugin::new()
            .with_method_alias("", "jrpc.ping")
            .check_config(&probe)
            .is_err()
    );
}

#[tokio::test]
async fn batch_mutations_derive_distinct_stable_idempotency_keys_and_replay_from_cache() {
    let mut running = boot(JsonRpcPlugin::new()).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());
    let headers = &[
        ("x-test-user", "admin"),
        ("idempotency-key", "batch-checkout-7"),
    ];
    let batch = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "jrpc.idempotent_create", "params": { "text": "order-a" } },
        { "jsonrpc": "2.0", "id": 2, "method": "jrpc.idempotent_create", "params": { "text": "order-b" } },
        { "jsonrpc": "2.0", "id": 3, "method": "jrpc.idempotent_create", "params": { "text": "order-c" } }
    ]);

    let before = IDEMPOTENT_EXECUTIONS.load(Ordering::SeqCst);
    let (status, first_body) = post_json(&http, "/jsonrpc", headers, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let first = first_body.unwrap();
    let first_items = first.as_array().unwrap();
    assert_eq!(first_items.len(), 3);
    assert_eq!(IDEMPOTENT_EXECUTIONS.load(Ordering::SeqCst), before + 3);

    let mut keys = HashSet::new();
    let mut seqs = HashSet::new();
    for (idx, expected_item) in ["order-a", "order-b", "order-c"].into_iter().enumerate() {
        let result = &first_items[idx]["result"];
        assert_eq!(result["item"], expected_item);
        let key = result["idempotency_key"].as_str().unwrap();
        assert!(key.starts_with("user:5:admin:jrpc-batch:"), "{key}");
        assert_ne!(key, "user:5:admin:batch-checkout-7");
        assert!(keys.insert(key.to_owned()), "duplicate batch key: {key}");
        assert!(seqs.insert(result["seq"].as_u64().unwrap()));
    }

    // 重放完全相同的批次：每条子调用均命中各自幂等缓存且不再重复执行。
    let (status, replay_body) = post_json(&http, "/jsonrpc", headers, &batch).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay_body.unwrap(), first);
    assert_eq!(IDEMPOTENT_EXECUTIONS.load(Ordering::SeqCst), before + 3);

    // 单条请求带同一 HTTP 幂等键仍原样透传，不与批量子键碰撞。
    let single = json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "jrpc.idempotent_create",
        "params": { "text": "single-order" }
    });
    let (status, single_first) = post_json(&http, "/jsonrpc", headers, &single).await;
    assert_eq!(status, StatusCode::OK);
    let single_first = single_first.unwrap();
    assert_eq!(single_first["result"]["item"], "single-order");
    assert_eq!(
        single_first["result"]["idempotency_key"],
        "user:5:admin:batch-checkout-7"
    );
    assert_eq!(IDEMPOTENT_EXECUTIONS.load(Ordering::SeqCst), before + 4);

    let (status, single_replay) = post_json(&http, "/jsonrpc", headers, &single).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(single_replay.unwrap(), single_first);
    assert_eq!(IDEMPOTENT_EXECUTIONS.load(Ordering::SeqCst), before + 4);

    // 未携带 Idempotency-Key 的批量请求不凭空派生子键。
    let (status, without_key) = post_json(
        &http,
        "/jsonrpc",
        &[("x-test-user", "admin")],
        &json!([
            { "jsonrpc": "2.0", "id": 10, "method": "jrpc.merge_users", "params": { "text": "u1" } },
            { "jsonrpc": "2.0", "id": 11, "method": "jrpc.merge_users", "params": { "text": "u2" } }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = without_key.unwrap();
    let array = items.as_array().unwrap();
    assert_eq!(array[0]["result"]["idempotency_key"], Value::Null);
    assert_eq!(array[1]["result"]["idempotency_key"], Value::Null);

    running.shutdown().await.unwrap();
}
