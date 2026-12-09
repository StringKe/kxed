use crate::support::{boot, mcp_post};
use crate::RefundLedger;
use axum::http::StatusCode;
use kxed_plugins::rpc::mcp::{McpPlugin, EXECUTE_TOOLS_NAME};
use serde_json::json;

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
    assert!(validation["result"]["content"][0]["text"]
        .as_str()
        .is_some_and(|t| !t.is_empty()));
    let err = &validation["result"]["structuredContent"]["error"];
    assert_eq!(err["code"], "validation_failed");
    assert_eq!(err["status"], 422);
    assert!(err["fields"]["amount_cents"].is_array());
    assert!(err["violations"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));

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

#[tokio::test]
async fn execute_tools_batch_preserves_legacy_first_key_and_derives_subsequent_same_signature() {
    let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;
    let ledger = running.app_state().get::<RefundLedger>().unwrap();
    assert_eq!(ledger.executions(), 0);

    // 1. 模拟升级前已用 legacy HTTP 头键持久化写过一次单条/首条（real write，独立 AppState 账本）。
    let (status, legacy) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", "upgrade-batch-1")],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "name": "mcp_gov.refund_order",
                    "arguments": { "order_id": "cons-1", "amount_cents": 100 }
                }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let legacy_res = &legacy["result"]["structuredContent"]["results"][0]["result"];
    assert_eq!(
        legacy_res["idempotency_key"],
        "user:5:alice:upgrade-batch-1"
    );
    assert_eq!(ledger.executions(), 1);

    // 2. 跨版本重放含同名两项的批量请求：首条沿用 legacy key 命中缓存不重执行，第二条派生 mcp-batch 独立键执行一次。
    let batch_payload = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": EXECUTE_TOOLS_NAME,
            "arguments": {
                "calls": [
                    {
                        "name": "mcp_gov.refund_order",
                        "arguments": { "order_id": "cons-1", "amount_cents": 100 }
                    },
                    {
                        "name": "mcp_gov.refund_order",
                        "arguments": { "order_id": "cons-2", "amount_cents": 200 }
                    }
                ]
            }
        }
    });
    let (status, first_batch) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", "upgrade-batch-1")],
        &batch_payload,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first_batch["result"]["isError"], false);
    let r0 = &first_batch["result"]["structuredContent"]["results"][0]["result"];
    let r1 = &first_batch["result"]["structuredContent"]["results"][1]["result"];
    assert_eq!(r0["idempotency_key"], "user:5:alice:upgrade-batch-1");
    assert_eq!(r0["exec_seq"], legacy_res["exec_seq"]);
    let key1 = r1["idempotency_key"].as_str().unwrap().to_owned();
    assert!(key1.contains("mcp-batch:"), "{key1}");
    assert_ne!(key1, "user:5:alice:upgrade-batch-1");
    assert_eq!(ledger.executions(), 2);

    // 3. 同批再次重放：首条与第二条均命中缓存，不再增加执行次数。
    let (_, replay) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", "upgrade-batch-1")],
        &batch_payload,
    )
    .await;
    assert_eq!(
        replay["result"]["structuredContent"]["results"][0]["result"]["idempotency_key"],
        "user:5:alice:upgrade-batch-1"
    );
    assert_eq!(
        replay["result"]["structuredContent"]["results"][1]["result"]["idempotency_key"],
        key1
    );
    assert_eq!(ledger.executions(), 2);

    // 4. 不同签名同批（orders_list + refund_order）：各自首个隐式条目均保留 legacy 头键。
    let (_, diff_sig) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", "multi-sig-1")],
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "calls": [
                        { "name": "mcp_gov.orders_list", "arguments": {} },
                        {
                            "name": "mcp_gov.refund_order",
                            "arguments": { "order_id": "cons-m", "amount_cents": 150 }
                        }
                    ]
                }
            }
        }),
    )
    .await;
    assert_eq!(diff_sig["result"]["isError"], false);
    assert_eq!(
        diff_sig["result"]["structuredContent"]["results"][1]["result"]["idempotency_key"],
        "user:5:alice:multi-sig-1"
    );
    assert_eq!(ledger.executions(), 3);

    // 5. 顺序对照 A（显式等于 header 首条 + 隐式次条）：首条占原键，次条派生独立键不碰撞。
    let (_, explicit_first) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", "shared-hdr-2")],
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "calls": [
                        {
                            "name": "mcp_gov.refund_order",
                            "arguments": { "order_id": "cons-3", "amount_cents": 300 },
                            "idempotency_key": "shared-hdr-2"
                        },
                        {
                            "name": "mcp_gov.refund_order",
                            "arguments": { "order_id": "cons-4", "amount_cents": 400 }
                        }
                    ]
                }
            }
        }),
    )
    .await;
    assert_eq!(explicit_first["result"]["isError"], false);
    assert_eq!(
        explicit_first["result"]["structuredContent"]["results"][0]["result"]["idempotency_key"],
        "user:5:alice:shared-hdr-2"
    );
    let sibling = explicit_first["result"]["structuredContent"]["results"][1]["result"]
        ["idempotency_key"]
        .as_str()
        .unwrap();
    assert!(sibling.contains("mcp-batch:"), "{sibling}");
    assert_eq!(ledger.executions(), 5);

    // 6. 顺序对照 B（隐式首条 + 显式等于 header 末条）：按原请求顺序首条保留原键，末条显式同键走重放不换键。
    let (_, implicit_first) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", "shared-hdr-3")],
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": EXECUTE_TOOLS_NAME,
                "arguments": {
                    "calls": [
                        {
                            "name": "mcp_gov.refund_order",
                            "arguments": { "order_id": "cons-5", "amount_cents": 500 }
                        },
                        {
                            "name": "mcp_gov.refund_order",
                            "arguments": { "order_id": "cons-5", "amount_cents": 500 },
                            "idempotency_key": "shared-hdr-3"
                        }
                    ]
                }
            }
        }),
    )
    .await;
    assert_eq!(implicit_first["result"]["isError"], false);
    let i0 = &implicit_first["result"]["structuredContent"]["results"][0]["result"];
    let i1 = &implicit_first["result"]["structuredContent"]["results"][1]["result"];
    assert_eq!(i0["idempotency_key"], "user:5:alice:shared-hdr-3");
    assert_eq!(i1["idempotency_key"], "user:5:alice:shared-hdr-3");
    assert_eq!(i0["exec_seq"], i1["exec_seq"]);
    assert_eq!(ledger.executions(), 6);

    // 7. 长头键（128 字节）批内重复同签名：首条保留 legacy 键，第二条派生定长键不超限。
    let long_key = "k".repeat(128);
    let (_, long_reply) = mcp_post(
        &http,
        Some("alice"),
        &[("Idempotency-Key", long_key.as_str())],
        &batch_payload,
    )
    .await;
    assert_eq!(long_reply["result"]["isError"], false);
    assert_eq!(
        long_reply["result"]["structuredContent"]["results"][0]["result"]["idempotency_key"],
        format!("user:5:alice:{long_key}")
    );
    assert!(
        long_reply["result"]["structuredContent"]["results"][1]["result"]["idempotency_key"]
            .as_str()
            .unwrap()
            .contains("mcp-batch:")
    );

    running.shutdown().await.unwrap();
}
