//! procedure 的 MCP server：`tools/list` 由 describe 生成，`tools/call` 经同一个 `Session` 调用。

use kxed::plugins::rpc::mcp::McpPlugin;
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Greet {
    #[garde(skip)]
    pub name: String,
}

#[mutation(name = "mcp_it.greet", public)]
async fn greet(_ctx: &AppCtx, input: Greet) -> Result<String, AppErr> {
    Ok(format!("hello {}", input.name))
}

#[subscription(name = "mcp_it.ticks", public)]
async fn ticks(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([Ok(1_u64)])))
}

async fn start(plugin: McpPlugin) -> TestApp {
    let config = kxed::testing::config()
        .with_override("rpc.min_api_version", 2)
        .unwrap();
    Box::pin(TestApp::start(App::new().plugin(plugin).config(config)))
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_list_exports_mutations_with_their_input_schema() {
    let app = start(McpPlugin::new()).await;
    let reply: Value = app
        .post_json(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await
        .assert_status(200)
        .json();
    let tools = reply["result"]["tools"].as_array().expect("tools");
    let greet_tool = tools
        .iter()
        .find(|tool| tool["name"] == "mcp_it.greet")
        .expect("the greet tool");
    assert_eq!(
        greet_tool["inputSchema"]["properties"]["name"]["type"],
        "string"
    );
    assert!(
        tools.iter().all(|tool| tool["name"] != "mcp_it.ticks"),
        "subscriptions are not exported"
    );
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_call_runs_the_procedure() {
    let app = start(McpPlugin::new()).await;
    let reply: Value = app
        .post_json(
            "/mcp",
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "mcp_it.greet", "arguments": { "name": "kxed" } },
            }),
        )
        .await
        .assert_status(200)
        .json();
    assert_eq!(reply["result"]["isError"], false);
    assert_eq!(reply["result"]["structuredContent"], "hello kxed");

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{}/mcp", app.http_addr());
    let wrong_ct = client
        .post(&url)
        .header("content-type", "text/plain")
        .body("{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_ct.status(), 415);

    let cross_site = client
        .post(&url)
        .header("content-type", "application/json")
        .header("sec-fetch-site", "cross-site")
        .body("{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"ping\"}")
        .send()
        .await
        .unwrap();
    assert_eq!(cross_site.status(), 403);
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn explicit_api_versions_apply_to_flat_and_governed_calls() {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let args = json!({ "name": "mcp_it.greet", "arguments": { "name": "kxed" } });
    let removed = json!({ "name": "mcp_it.removed" });
    for (plugin, params, removed_params, output, missing_pointer, missing_value) in [
        (
            McpPlugin::new(),
            args.clone(),
            removed.clone(),
            "/result/structuredContent",
            "/result/content/0/text",
            "not found",
        ),
        (
            McpPlugin::new().with_governance_mode(),
            json!({ "name": "execute_tools", "arguments": { "calls": [args, args] } }),
            json!({ "name": "execute_tools", "arguments": { "calls": [removed, removed] } }),
            "/result/structuredContent/results/1/result",
            "/result/structuredContent/results/1/error/code",
            "not_found",
        ),
    ] {
        let app = start(plugin).await;
        let url = format!("http://{}/mcp", app.http_addr());
        let request =
            |params| json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
        let call = request(params);
        let missing = request(removed_params);
        for (version, body) in [("1", &call), ("invalid", &call), ("1", &missing)] {
            let reply = client
                .post(&url)
                .header("x-kxed-api", version)
                .json(body)
                .send()
                .await
                .unwrap();
            assert_eq!(reply.status(), 426);
            let body: Value = reply.json().await.unwrap();
            assert_eq!(body["error"], "rpc_upgrade_required", "{body}");
            assert_eq!(body["details"]["min_api_version"], "2");
        }
        for (version, input, pointer, expected) in [
            (Some("2"), &call, output, "hello kxed"),
            (None, &call, output, "hello kxed"),
            (Some("2"), &missing, missing_pointer, missing_value),
            (None, &missing, missing_pointer, missing_value),
        ] {
            let mut request = client.post(&url).json(input);
            if let Some(version) = version {
                request = request.header("x-kxed-api", version);
            }
            let reply = request.send().await.unwrap();
            assert_eq!(reply.status(), 200);
            let body: Value = reply.json().await.unwrap();
            assert_eq!(body.pointer(pointer), Some(&json!(expected)), "{body}");
        }
        let reply = client
            .post(&url)
            .header("x-kxed-api", "1")
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 200);
        assert!(reply.json::<Value>().await.unwrap()["result"]["tools"].is_array());
        app.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn governed_calls_check_api_version_before_per_tool_validation() {
    let app = start(McpPlugin::new().with_governance_mode()).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{}/mcp", app.http_addr());
    let execute = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "execute_tools", "arguments": { "name": "mcp_it.ticks" } }
    });
    let reply = client
        .post(&url)
        .header("x-kxed-api", "1")
        .json(&execute)
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 426);
    assert_eq!(
        reply.json::<Value>().await.unwrap()["error"],
        "rpc_upgrade_required"
    );

    for version in [Some("2"), None] {
        let mut request = client.post(&url).json(&execute);
        if let Some(version) = version {
            request = request.header("x-kxed-api", version);
        }
        let reply = request.send().await.unwrap();
        assert_eq!(reply.status(), 200);
        let body: Value = reply.json().await.unwrap();
        let error = &body["result"]["structuredContent"]["results"][0]["error"];
        assert_eq!(error["status"], 400, "{body}");
        assert_eq!(
            error["code"], "procedure_not_supported_on_transport",
            "{body}"
        );
    }

    let search = client
        .post(&url)
        .header("x-kxed-api", "1")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "search_tools", "arguments": { "query": "mcp_it.greet" } }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(search.status(), 200);
    let body: Value = search.json().await.unwrap();
    assert_eq!(body["result"]["isError"], false, "{body}");
    assert_eq!(
        body["result"]["structuredContent"]["tools"][0]["name"],
        "mcp_it.greet"
    );
    app.shutdown().await.unwrap();
}
