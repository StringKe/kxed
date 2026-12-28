use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed::serde_json::Value;
use kxed::testing::TestApp;

async fn start() -> TestApp {
    let loader = kxed::testing::config();
    TestApp::start(super::app(loader).unwrap()).await.unwrap()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn discovery_client_credentials_device_flow_and_resource_guard_work() {
    let app = start().await;

    let oidc: Value = app
        .client()
        .get("/.well-known/openid-configuration")
        .await
        .assert_status(200)
        .json();
    assert_eq!(oidc["issuer"], "http://127.0.0.1:8080");

    let jwks: Value = app
        .client()
        .get("/.well-known/jwks.json")
        .await
        .assert_status(200)
        .json();
    assert_eq!(jwks["keys"].as_array().unwrap().len(), 1);
    assert_eq!(jwks["keys"][0]["alg"], "ES256");

    let pr: Value = app
        .client()
        .get("/.well-known/oauth-protected-resource")
        .await
        .assert_status(200)
        .json();
    assert_eq!(pr["resource"], "http://127.0.0.1:8080/api/mcp");

    app.client().get("/api/mcp/tools").await.assert_status(401);

    let basic = format!("Basic {}", STANDARD.encode("demo-web:demo-secret"));
    let tok: Value = app
        .client()
        .post("/oauth2/token")
        .header("authorization", basic)
        .header("content-type", "application/x-www-form-urlencoded")
        .body("grant_type=client_credentials&scope=mcp:read")
        .await
        .assert_status(200)
        .json();
    let access_token = tok["access_token"].as_str().unwrap();

    let tools: Value = app
        .client()
        .with_token(access_token)
        .get("/api/mcp/tools")
        .await
        .assert_status(200)
        .json();
    assert_eq!(tools["client_id"], "demo-web");

    let dev: Value = app
        .client()
        .post("/oauth2/device_authorization")
        .header("content-type", "application/x-www-form-urlencoded")
        .body("client_id=demo-cli&scope=openid%20mcp:read")
        .await
        .assert_status(200)
        .json();
    assert!(dev["device_code"].as_str().is_some());
    assert!(dev["user_code"].as_str().is_some());
}
