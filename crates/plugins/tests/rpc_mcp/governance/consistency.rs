use crate::RefundLedger;
use crate::support::{boot, mcp_post};
use axum::Router;
use axum::http::StatusCode;
use kxed_plugins::rpc::mcp::{DEFAULT_MAX_EXECUTE_CALLS, EXECUTE_TOOLS_NAME, McpPlugin};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[tokio::test]
async fn flat_mode_errors_preserve_text_and_emit_structured_error_payload() {
    let (mut running, http) = boot(McpPlugin::new()).await;

    let (status, validation) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "mcp_gov.refund_order",
                "arguments": { "order_id": "ord-1", "amount_cents": 0 }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(validation["result"]["isError"], true);
    assert!(
        validation["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );
    let err = &validation["result"]["structuredContent"]["error"];
    assert_eq!(err["code"], "validation_failed");
    assert_eq!(err["status"], 422);
    assert!(err["fields"]["amount_cents"].is_array());
    assert!(
        err["violations"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );

    let (status, missing) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "mcp_gov.missing_tool", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(missing["result"]["isError"], true);
    assert_eq!(missing["result"]["content"][0]["text"], "not found");
    assert_eq!(
        missing["result"]["structuredContent"]["error"]["code"],
        "not_found"
    );
    assert_eq!(
        missing["result"]["structuredContent"]["error"]["status"],
        404
    );

    let (status, limited) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "mcp_gov.refund_order",
                "arguments": { "order_id": "ord-rate-limit", "amount_cents": 100 }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(limited["result"]["isError"], true);
    assert_eq!(limited["result"]["content"][0]["text"], "slow down");
    let err = &limited["result"]["structuredContent"]["error"];
    assert_eq!(err["code"], "rate_limited");
    assert_eq!(err["status"], 429);
    assert_eq!(err["retry_after"], 15);
    assert_eq!(err["retry_after_seconds"], 15);

    let (status, _) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "mcp_gov.refund_order",
                "arguments": { "order_id": "ord-1", "amount_cents": 100 }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, stream_err) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "mcp_gov.stream", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stream_err["result"]["isError"], true);
    assert_eq!(
        stream_err["result"]["structuredContent"]["error"]["code"],
        "procedure_not_supported_on_transport"
    );

    running.shutdown().await.unwrap();
}

async fn execute(http: &Router, id: u64, key: &str, arguments: Value) -> Vec<Value> {
    let (status, reply) = mcp_post(
        http,
        Some("alice"),
        &[("Idempotency-Key", key)],
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": EXECUTE_TOOLS_NAME, "arguments": arguments }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["id"], id);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let data = &reply["result"]["structuredContent"];
    data["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert_eq!(entry["ok"], true, "{entry}");
            entry["result"].clone()
        })
        .collect()
}

fn refund(index: usize) -> Value {
    json!({
        "name": "mcp_gov.refund_order",
        "arguments": { "order_id": format!("cons-{index}"), "amount_cents": 100 * (index + 1) }
    })
}

#[tokio::test]
async fn execute_tools_batch_preserves_legacy_first_key_and_derives_subsequent_same_signature() {
    let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;
    let ledger = running.app_state().get::<RefundLedger>().unwrap();
    assert_eq!(ledger.executions(), 0);

    for width in 1..=DEFAULT_MAX_EXECUTE_CALLS {
        let cases = (0..width)
            .map(|index| (Some(index), format!("batch-{width}-{index}")))
            .chain([
                (None, format!("upgrade-batch-{width}")),
                (None, format!("{width:0>128}")),
            ]);
        for (explicit, key) in cases {
            let before = ledger.executions();
            let mut calls: Vec<_> = (0..width).map(refund).collect();
            let legacy = if let Some(index) = explicit {
                calls[index] = refund(0);
                calls[index]["idempotency_key"] = json!(key);
                None
            } else {
                let single = execute(&http, 1, &key, refund(0)).await;
                assert_eq!(ledger.executions(), before + 1);
                Some(single)
            };

            let batch = json!({ "calls": calls });
            let results = execute(&http, 2, &key, batch.clone()).await;
            assert_eq!(results.len(), width);
            if let Some(single) = legacy {
                assert_eq!(single, results[..1]);
            }
            let mut keys = BTreeSet::new();
            for (index, result) in results.iter().enumerate() {
                let actual = result["idempotency_key"].as_str().unwrap();
                if index == 0 || Some(index) == explicit {
                    assert_eq!(actual, format!("user:5:alice:{key}"));
                    assert_eq!(result, &results[0]);
                } else {
                    assert!(actual.starts_with("user:5:alice:mcp-batch:"), "{actual}");
                    assert!(keys.insert(actual), "{actual}");
                }
                assert_eq!(result["order_id"], calls[index]["arguments"]["order_id"]);
                assert_eq!(
                    result["refunded_cents"],
                    calls[index]["arguments"]["amount_cents"]
                );
            }
            let executions = before + 1 + keys.len();
            assert_eq!(ledger.executions(), executions);
            assert_eq!(execute(&http, 3, &key, batch).await, results);
            assert_eq!(ledger.executions(), executions);
        }
    }

    for position in 0..3 {
        let key = format!("header-{position}");
        let explicit = format!("explicit-{position}");
        let mut calls = [refund(0), refund(1), refund(2)];
        calls[position]["idempotency_key"] = json!(explicit);
        let batch = json!({"calls": calls});
        let before = ledger.executions();
        let results = execute(&http, 1, &key, batch.clone()).await;
        assert_eq!(results.len(), calls.len());
        let mut implicit = (0..3).filter(|&index| index != position);
        assert_eq!(
            results[position]["idempotency_key"],
            format!("user:5:alice:{explicit}")
        );
        assert_eq!(
            results[implicit.next().unwrap()]["idempotency_key"],
            format!("user:5:alice:{key}")
        );
        assert!(
            results[implicit.next().unwrap()]["idempotency_key"]
                .as_str()
                .unwrap()
                .starts_with("user:5:alice:mcp-batch:")
        );
        assert_eq!(execute(&http, 2, &key, batch).await, results);
        assert_eq!(ledger.executions(), before + calls.len());
    }

    let mixed = json!({"calls": [
        { "name": "mcp_gov.orders_list", "arguments": {} },
        refund(0)
    ]});
    let before = ledger.executions();
    let results = execute(&http, 4, "multi-sig-1", mixed.clone()).await;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0], json!(["ord-1", "ord-2"]));
    assert_eq!(results[1]["idempotency_key"], "user:5:alice:multi-sig-1");
    assert_eq!(execute(&http, 5, "multi-sig-1", mixed).await, results);
    assert_eq!(ledger.executions(), before + 1);
    running.shutdown().await.unwrap();
}
