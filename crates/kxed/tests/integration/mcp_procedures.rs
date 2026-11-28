//! procedure 的 MCP server：`tools/list` 由 describe 生成，`tools/call` 经同一个 `Session` 调用。

use kxed::plugins::rpc_mcp::McpPlugin;
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::{json, Value};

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

async fn start() -> TestApp {
    TestApp::start(App::new().plugin(McpPlugin::new()))
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_list_exports_mutations_with_their_input_schema() {
    let app = start().await;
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
    let app = start().await;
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
