use crate::support::{boot, mcp_post};
use crate::{PURGE_EXECUTIONS, item};
use kxed_plugins::rpc::mcp::{EXECUTE_TOOLS_NAME, McpPlugin};
use kxed_plugins::seaorm::sea_orm::{DatabaseConnection, EntityTrait};
use serde_json::json;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn execute_tools_batch_dry_run_and_top_level_field_constraints() {
    let (mut schema_running, schema_http) = boot(McpPlugin::new().with_governance_mode()).await;
    let (_, list) = mcp_post(
        &schema_http,
        None,
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    let execute_schema = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == EXECUTE_TOOLS_NAME)
        .unwrap()["inputSchema"]
        .clone();
    let branches = execute_schema["oneOf"].as_array().unwrap();
    assert_eq!(branches.len(), 2);
    let batch_branch = branches
        .iter()
        .find(|branch| branch["required"] == json!(["calls"]))
        .unwrap();
    let batch_props = batch_branch["properties"].as_object().unwrap();
    assert!(batch_props.contains_key("calls"));
    assert!(batch_props.contains_key("dry_run"));
    assert!(!batch_props.contains_key("expected_version"));
    assert!(!batch_props.contains_key("idempotency_key"));
    assert!(!batch_props.contains_key("arguments"));
    assert_eq!(batch_branch["additionalProperties"], json!(false));
    schema_running.shutdown().await.unwrap();

    // 1. 顶层 dry_run=true 约束整批：条目省略一律预演，混合 true+省略一律预演，零写入。
    for (label, arguments, expected_flags) in [
        (
            "single",
            json!({
                "name": "mcp_gov.update_item",
                "arguments": { "id": 1, "title": "audit" },
                "expected_version": 0,
                "dry_run": true
            }),
            vec![true],
        ),
        (
            "inside",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" },
                    "expected_version": 0,
                    "dry_run": true
                }]
            }),
            vec![true],
        ),
        (
            "outside_omitted",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" },
                    "expected_version": 0
                }],
                "dry_run": true
            }),
            vec![true],
        ),
        (
            "outside_mixed_true_and_omitted",
            json!({
                "calls": [
                    {
                        "name": "mcp_gov.update_item",
                        "arguments": { "id": 1, "title": "audit-1" },
                        "expected_version": 0,
                        "dry_run": true
                    },
                    {
                        "name": "mcp_gov.update_item",
                        "arguments": { "id": 1, "title": "audit-2" },
                        "expected_version": 0
                    }
                ],
                "dry_run": true
            }),
            vec![true, true],
        ),
    ] {
        let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;
        let db = running.app_state().get::<DatabaseConnection>().unwrap();
        let (_, reply) = mcp_post(
            &http,
            None,
            &[],
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": { "name": EXECUTE_TOOLS_NAME, "arguments": arguments }
            }),
        )
        .await;
        assert_eq!(reply["result"]["isError"], false, "{label}: {reply}");
        let results = reply["result"]["structuredContent"]["results"]
            .as_array()
            .unwrap();
        let flags: Vec<bool> = results
            .iter()
            .map(|entry| entry["result"]["preview"].as_bool().unwrap())
            .collect();
        assert_eq!(flags, expected_flags, "{label}");
        let row = item::Entity::find_by_id(1)
            .one(&*db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.lock_version, 0, "{label}");
        assert_eq!(row.title, "initial", "{label}");
        running.shutdown().await.unwrap();
    }

    // 2. 顶层 dry_run=true 时任意条目显式写 dry_run=false、或顶层非法字段与 calls 共存，必须在执行任何条目之前整批拒绝（零写入）。
    for (label, arguments, expected_hint) in [
        (
            "explicit_false_single_item",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" },
                    "expected_version": 0,
                    "dry_run": false
                }],
                "dry_run": true
            }),
            "dry_run=false",
        ),
        (
            "explicit_false_second_item_blocks_first_write",
            json!({
                "calls": [
                    {
                        "name": "mcp_gov.update_item",
                        "arguments": { "id": 1, "title": "should-not-write" },
                        "expected_version": 0
                    },
                    {
                        "name": "mcp_gov.update_item",
                        "arguments": { "id": 1, "title": "audit-2" },
                        "expected_version": 0,
                        "dry_run": false
                    }
                ],
                "dry_run": true
            }),
            "dry_run=false",
        ),
        (
            "top_expected_version_with_calls",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" }
                }],
                "expected_version": 0,
                "dry_run": true
            }),
            "calls",
        ),
        (
            "top_idempotency_key_with_calls",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" },
                    "expected_version": 0
                }],
                "idempotency_key": "top-key-1"
            }),
            "calls",
        ),
        (
            "top_arguments_with_calls",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" },
                    "expected_version": 0
                }],
                "arguments": { "id": 1, "title": "wrong" }
            }),
            "calls",
        ),
        (
            "invalid_dry_run_type",
            json!({
                "calls": [{
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "audit" },
                    "expected_version": 0
                }],
                "dry_run": "true"
            }),
            "invalid execute_tools arguments",
        ),
    ] {
        let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;
        let db = running.app_state().get::<DatabaseConnection>().unwrap();
        let (_, reply) = mcp_post(
            &http,
            None,
            &[],
            &json!({
                "jsonrpc": "2.0",
                "id": 20,
                "method": "tools/call",
                "params": { "name": EXECUTE_TOOLS_NAME, "arguments": arguments }
            }),
        )
        .await;
        assert_eq!(reply["result"]["isError"], true, "{label}: {reply}");
        assert!(
            reply["result"]["structuredContent"]
                .get("results")
                .is_none(),
            "{label}: {reply}"
        );
        let msg = reply["result"]["structuredContent"]["error"]["message"]
            .as_str()
            .unwrap();
        assert!(msg.contains(expected_hint), "{label}: {msg}");
        let row = item::Entity::find_by_id(1)
            .one(&*db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.lock_version, 0, "{label}");
        assert_eq!(row.title, "initial", "{label}");
        running.shutdown().await.unwrap();
    }

    // 3. 顶层 dry_run=false 时保留各条目自身写法：第一条预演，第二条省略则真实写入。
    let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;
    let db = running.app_state().get::<DatabaseConnection>().unwrap();
    let (_, top_false) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "dry_run": false,
                    "calls": [
                        {
                            "name": "mcp_gov.update_item",
                            "arguments": { "id": 1, "title": "preview-only" },
                            "expected_version": 0,
                            "dry_run": true
                        },
                        {
                            "name": "mcp_gov.update_item",
                            "arguments": { "id": 1, "title": "committed" },
                            "expected_version": 0
                        }
                    ]
                }
            }
        }),
    )
    .await;
    assert_eq!(top_false["result"]["isError"], false, "{top_false}");
    let results = top_false["result"]["structuredContent"]["results"]
        .as_array()
        .unwrap();
    assert_eq!(results[0]["dry_run"], true);
    assert_eq!(results[0]["result"]["preview"], true);
    assert_eq!(results[1]["dry_run"], false);
    assert_eq!(results[1]["result"]["preview"], false);
    let row = item::Entity::find_by_id(1)
        .one(&*db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.lock_version, 1);
    assert_eq!(row.title, "committed");

    // 4. 顶层 dry_run=true 时，批内不支持 dry_run 的高风险变更会被拦截且零执行。
    let purges_before = PURGE_EXECUTIONS.load(Ordering::SeqCst);
    let (_, unsupported) = mcp_post(
        &http,
        Some("root"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "dry_run": true,
                    "calls": [{
                        "name": "mcp_gov.purge_tenant",
                        "arguments": { "tenant": "t-batch" }
                    }]
                }
            }
        }),
    )
    .await;
    assert_eq!(unsupported["result"]["isError"], true);
    assert_eq!(
        unsupported["result"]["structuredContent"]["results"][0]["error"]["code"],
        "rpc_dry_run_unsupported"
    );
    assert_eq!(PURGE_EXECUTIONS.load(Ordering::SeqCst), purges_before);

    running.shutdown().await.unwrap();
}
