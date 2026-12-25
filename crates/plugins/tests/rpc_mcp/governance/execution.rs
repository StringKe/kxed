use crate::support::{boot, mcp_post};
use crate::{PURGE_EXECUTIONS, REFUND_EXECUTIONS};
use kxed_plugins::rpc::mcp::{EXECUTE_TOOLS_NAME, McpPlugin, SEARCH_TOOLS_NAME};
use serde_json::json;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn execute_tools_enforces_dry_run_and_idempotency_key_propagation() {
    let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;
    let refunds_before = REFUND_EXECUTIONS.load(Ordering::SeqCst);
    let purges_before = PURGE_EXECUTIONS.load(Ordering::SeqCst);

    let (_, preview) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": "mcp_gov.refund_order",
                    "arguments": { "order_id": "ord-9", "amount_cents": 500 },
                    "dry_run": true,
                    "idempotency_key": "refund-key-1"
                }
            }
        }),
    )
    .await;
    assert_eq!(preview["result"]["isError"], false);
    let item = &preview["result"]["structuredContent"]["results"][0];
    assert_eq!(item["ok"], true);
    assert_eq!(item["dry_run"], true);
    assert_eq!(item["result"]["preview"], true);
    assert_eq!(
        item["result"]["idempotency_key"],
        "user:5:alice:refund-key-1"
    );
    assert_eq!(REFUND_EXECUTIONS.load(Ordering::SeqCst), refunds_before);

    let (_, real) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "calls": [{
                        "name": "mcp_gov.refund_order",
                        "arguments": { "order_id": "ord-9", "amount_cents": 500 },
                        "idempotency_key": "refund-key-2"
                    }]
                }
            }
        }),
    )
    .await;
    assert_eq!(real["result"]["isError"], false);
    assert_eq!(
        real["result"]["structuredContent"]["results"][0]["result"]["preview"],
        false
    );
    assert_eq!(REFUND_EXECUTIONS.load(Ordering::SeqCst), refunds_before + 1);

    let (_, unsupported) = mcp_post(
        &http,
        Some("root"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": "mcp_gov.purge_tenant",
                    "arguments": { "tenant": "t-1" },
                    "dry_run": true
                }
            }
        }),
    )
    .await;
    assert_eq!(unsupported["result"]["isError"], true);
    let err = &unsupported["result"]["structuredContent"]["results"][0]["error"];
    assert_eq!(err["code"], "rpc_dry_run_unsupported");
    assert_eq!(err["risk"], "high");
    assert_eq!(err["supports_dry_run"], false);
    assert_eq!(PURGE_EXECUTIONS.load(Ordering::SeqCst), purges_before);

    let (_, bad_idem) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": "mcp_gov.refund_order",
                    "arguments": { "order_id": "ord-9", "amount_cents": 500 },
                    "idempotency_key": "bad\nkey"
                }
            }
        }),
    )
    .await;
    assert_eq!(bad_idem["result"]["isError"], true);
    assert_eq!(
        bad_idem["result"]["structuredContent"]["results"][0]["error"]["code"],
        "task_invalid_idempotency_key"
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn execute_tools_propagates_expected_version_and_maps_seaorm_lock_conflicts() {
    let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;

    let (_, ok) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "v1-title" },
                    "expected_version": 0
                }
            }
        }),
    )
    .await;
    assert_eq!(ok["result"]["isError"], false);
    let first = &ok["result"]["structuredContent"]["results"][0]["result"];
    assert_eq!(first["title"], "v1-title");
    assert_eq!(first["lock_version"], 1);

    let (_, conflict) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": "mcp_gov.update_item",
                    "arguments": { "id": 1, "title": "stale-write" },
                    "expected_version": 0
                }
            }
        }),
    )
    .await;
    assert_eq!(conflict["result"]["isError"], true);
    let err = &conflict["result"]["structuredContent"]["results"][0]["error"];
    assert_eq!(err["code"], "database_version_conflict");
    assert_eq!(err["status"], 409);
    assert_eq!(err["conflict"], true);
    assert_eq!(err["retryable"], true);
    assert_eq!(err["expected_version"], 0);
    assert!(
        err["hint"]
            .as_str()
            .unwrap()
            .contains("optimistic lock version conflict")
    );

    let (_, batch) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "calls": [
                        {
                            "name": "mcp_gov.update_item",
                            "arguments": { "id": 1, "title": "v2-title" },
                            "dry_run": true,
                            "expected_version": 1
                        },
                        {
                            "name": "mcp_gov.update_item",
                            "arguments": { "id": 1, "title": "v2-title" },
                            "dry_run": false,
                            "expected_version": 1
                        }
                    ]
                }
            }
        }),
    )
    .await;
    assert_eq!(batch["result"]["isError"], false);
    let results = batch["result"]["structuredContent"]["results"]
        .as_array()
        .unwrap();
    assert_eq!(results[0]["result"]["preview"], true);
    assert_eq!(results[0]["result"]["would_conflict"], false);
    assert_eq!(results[1]["result"]["lock_version"], 2);
    assert_eq!(results[1]["result"]["title"], "v2-title");

    let (_, recursive) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": SEARCH_TOOLS_NAME,
                    "arguments": {}
                }
            }
        }),
    )
    .await;
    assert_eq!(recursive["result"]["isError"], true);
    assert_eq!(
        recursive["result"]["structuredContent"]["results"][0]["error"]["code"],
        "rpc_invalid"
    );

    running.shutdown().await.unwrap();
}
