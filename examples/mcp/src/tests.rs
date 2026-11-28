use super::access;
use kxed::serde_json::{json, Value};
use kxed::testing::TestApp;

const JWT_KEY: &str = "bWNwLWV4YW1wbGUtdGVzdC1rZXktbWNwLWV4YW1wbGUtMzI=";
const OTHER_KEY: &str = "b3RoZXIta2V5LW90aGVyLWtleS1vdGhlci1rZXktMzI=";
const ACCEPT: &str = "application/json, text/event-stream";
const MCP_PATH: &str = "/mcp";

async fn start() -> TestApp {
    let loader = kxed::testing::config()
        .with_override("auth.jwt.secret", JWT_KEY)
        .unwrap();
    TestApp::start(super::app(loader).unwrap()).await.unwrap()
}

fn order_status(order: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "order_status", "arguments": { "order": order } },
    })
}

async fn call(app: &TestApp, token: &str, order: u64) -> Value {
    let response = app
        .client()
        .with_token(token)
        .post(MCP_PATH)
        .header("accept", ACCEPT)
        .json(&order_status(order))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["id"], 1, "{body}");
    body["result"].clone()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_tool_call_reads_the_callers_order_through_the_same_procedure_as_rest_and_rpc() {
    let app = start().await;
    let token = access::sign(JWT_KEY, "1").unwrap();
    let result = call(&app, &token, 42).await;
    assert_ne!(result["isError"], true, "{result}");
    assert_eq!(result["structuredContent"]["id"], 42, "{result}");
    assert_eq!(result["structuredContent"]["status"], "shipped", "{result}");

    let rest: Value = app
        .client()
        .with_token(&token)
        .get("/orders/42")
        .await
        .assert_status(200)
        .json();
    assert_eq!(rest, result["structuredContent"]);

    let rpc: Value = app
        .client()
        .with_token(&token)
        .post("/_rpc/order_status")
        .json(&json!({ "order": 42 }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(rpc, result["structuredContent"]);
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn another_customers_order_is_a_tool_error() {
    let app = start().await;
    let token = access::sign(JWT_KEY, "1").unwrap();
    let result = call(&app, &token, 44).await;
    assert_eq!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert_eq!(text, "order 44 not found");
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_mcp_endpoint_enforces_authentication_on_protected_procedures() {
    let app = start().await;
    app.post(MCP_PATH)
        .header("accept", ACCEPT)
        .json(&order_status(42))
        .await
        .assert_status(401);

    let foreign = access::sign(OTHER_KEY, "1").unwrap();
    app.client()
        .with_token(foreign)
        .post(MCP_PATH)
        .header("accept", ACCEPT)
        .json(&order_status(42))
        .await
        .assert_status(401);
    app.shutdown().await.unwrap();
}

/// `token issue` 用服务进程校验 token 的同一份配置签发，签出的 token 能调用 tool。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_token_command_signs_with_the_configured_secret() {
    let loader = kxed::testing::config()
        .with_override("auth.jwt.secret", JWT_KEY)
        .unwrap();
    let issued = super::app(loader)
        .unwrap()
        .call(["token", "issue", "1"])
        .await;
    assert_eq!(issued.code, 0, "{}", issued.stderr);
    let app = start().await;
    let result = call(&app, issued.stdout.trim(), 43).await;
    assert_eq!(result["structuredContent"]["status"], "paid", "{result}");
    app.shutdown().await.unwrap();
}
