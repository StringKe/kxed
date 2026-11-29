use crate::support::{boot, post_json, post_raw, with_test_context};
use axum::http::StatusCode;
use kxed_core::plugin::Plugin;
use kxed_plugins::rpc_jsonrpc::{
    JsonRpcPlugin, INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND, PARSE_ERROR,
};
use serde_json::{json, Value};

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
    assert!(JsonRpcPlugin::new()
        .with_path("no-leading-slash")
        .check_config(&probe)
        .is_err());
    assert!(JsonRpcPlugin::new()
        .with_max_batch_size(0)
        .check_config(&probe)
        .is_err());
    assert!(JsonRpcPlugin::new()
        .with_method_alias("", "jrpc.ping")
        .check_config(&probe)
        .is_err());
}
