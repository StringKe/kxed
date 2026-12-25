use crate::support::{boot, mcp_post};
use kxed_core::http::StatusCode;
use kxed_plugins::rpc::mcp::{
    EXECUTE_TOOLS_NAME, McpGovernanceConfig, McpPlugin, SEARCH_TOOLS_NAME,
};
use serde_json::json;

#[tokio::test]
async fn default_flat_mode_remains_fully_backward_compatible() {
    let (mut running, http) = boot(McpPlugin::new()).await;

    let (status, list) = mcp_post(
        &http,
        None,
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tools = list["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "mcp_gov.orders_list"));
    assert!(tools.iter().any(|t| t["name"] == "mcp_gov.refund_order"));
    assert!(tools.iter().all(|t| t["name"] != "mcp_gov.internal_sweep"));
    assert!(tools.iter().all(|t| t["name"] != "mcp_gov.stream"));

    let (status, call) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "mcp_gov.orders_list", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(call["result"]["isError"], false);
    assert_eq!(
        call["result"]["structuredContent"],
        json!(["ord-1", "ord-2"])
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn governance_tools_list_exposes_only_meta_tools_and_blocks_direct_bypass() {
    let (mut running, http) = boot(McpPlugin::new().with_governance_mode()).await;

    let (status, list) = mcp_post(
        &http,
        None,
        &[],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(names, vec![SEARCH_TOOLS_NAME, EXECUTE_TOOLS_NAME]);

    let (status, direct) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "mcp_gov.orders_list", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(direct["result"]["isError"], true);
    let text = direct["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(SEARCH_TOOLS_NAME) && text.contains(EXECUTE_TOOLS_NAME));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn search_tools_filters_by_permissions_group_risk_query_schema_and_limit() {
    let config = McpGovernanceConfig::new()
        .with_default_search_limit(2)
        .with_max_search_limit(10);
    let (mut running, http) = boot(McpPlugin::new().with_governance_config(config)).await;

    let (_, anon) = mcp_post(
        &http,
        None,
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": SEARCH_TOOLS_NAME,
                "arguments": { "query": "mcp_gov", "limit": 10 }
            }
        }),
    )
    .await;
    let anon_names: Vec<&str> = anon["result"]["structuredContent"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect();
    assert!(anon_names.contains(&"mcp_gov.orders_list"));
    assert!(anon_names.contains(&"mcp_gov.update_item"));
    assert!(!anon_names.contains(&"mcp_gov.refund_order"));
    assert!(!anon_names.contains(&"mcp_gov.purge_tenant"));

    let (_, alice) = mcp_post(
        &http,
        Some("alice"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": SEARCH_TOOLS_NAME,
                "arguments": { "risk": "high", "include_schema": false }
            }
        }),
    )
    .await;
    let alice_tools = alice["result"]["structuredContent"]["tools"]
        .as_array()
        .unwrap();
    assert_eq!(alice_tools.len(), 1);
    assert_eq!(alice_tools[0]["name"], "mcp_gov.refund_order");
    assert_eq!(alice_tools[0]["group"], "billing");
    assert_eq!(alice_tools[0]["risk"], "high");
    assert_eq!(alice_tools[0]["supports_dry_run"], true);
    assert_eq!(alice_tools[0]["dry_run_recommended"], true);
    assert!(alice_tools[0].get("inputSchema").is_none());

    let (_, root_billing) = mcp_post(
        &http,
        Some("root"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": SEARCH_TOOLS_NAME,
                "arguments": { "group": "billing", "include_schema": true }
            }
        }),
    )
    .await;
    let billing_tool = &root_billing["result"]["structuredContent"]["tools"][0];
    assert_eq!(
        billing_tool["inputSchema"]["properties"]["order_id"]["type"],
        "string"
    );

    let (_, root_limited) = mcp_post(
        &http,
        Some("root"),
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": SEARCH_TOOLS_NAME,
                "arguments": { "query": "mcp_gov", "limit": 2 }
            }
        }),
    )
    .await;
    let content = &root_limited["result"]["structuredContent"];
    assert_eq!(content["tools"].as_array().unwrap().len(), 2);
    assert_eq!(content["total"], 4);
    assert_eq!(content["truncated"], true);

    running.shutdown().await.unwrap();
}
