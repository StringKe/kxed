use super::{HubListApps, StubAuthenticator, StubAuthorizer, boot_restricted, post_mcp};
use crate::rpc::mcp::{McpAuditOutcome, McpEvent, McpPlugin};
use axum::body::Body;
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use kxed_core::auth::Authorizer;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

fn allow_apps_read() -> Arc<dyn Authorizer> {
    Arc::new(StubAuthorizer {
        allowed_actions: BTreeSet::from(["Hub::Action::\"AppsRead\"".to_owned()]),
        forbid_subject: None,
    })
}

#[tokio::test]
async fn restricted_mcp_emits_desensitized_events_and_rfc9728_401_header() {
    let recorded: Arc<Mutex<Vec<McpEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&recorded);
    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_resource_metadata_url("https://api.example.com/.well-known/oauth-protected-resource")
        .with_event_hook(move |event: McpEvent| sink.lock().unwrap().push(event))
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");

    let (mut running, http, _, _) = boot_restricted(plugin, Some(allow_apps_read()), false).await;

    // 1. 缺失 PAT 返回 401 且附带 RFC 9728 WWW-Authenticate 头
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(),
        ))
        .unwrap();
    let resp = http.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let www = resp
        .headers()
        .get(WWW_AUTHENTICATE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        www.contains(
            "resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\""
        ),
        "{www}"
    );

    // 2. 有效 PAT 调用成功，触发 Allowed 事件且不含明文令牌
    let (status, called) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": { "filter": "secret-arg" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(called["result"]["isError"], false);

    let events = recorded.lock().unwrap().clone();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].outcome, McpAuditOutcome::Unauthenticated);
    assert_eq!(events[1].outcome, McpAuditOutcome::Allowed);
    assert_eq!(events[1].tool_name.as_deref(), Some("hub_list_iam_apps"));
    assert_eq!(events[1].credential_id.as_deref(), Some("cred-1"));
    assert!(!format!("{events:?}").contains("pat-hub-allow"));
    assert!(!format!("{events:?}").contains("secret-arg"));

    running.shutdown().await.unwrap();
}

#[cfg(feature = "auth")]
#[tokio::test]
async fn restricted_mcp_registers_passthrough_so_outer_auth_layer_does_not_reject_pat() {
    use kxed_core::testing::PluginHarness;

    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_resource_metadata_url("https://api.example.com/.well-known/oauth-protected-resource")
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");

    // 故意把 McpPlugin::restricted 排在 AuthPlugin(default_policy=required) 之前注册
    let mut running = PluginHarness::new()
        .config_override("auth.default_policy", "required")
        .plugin(plugin)
        .plugin(crate::auth::AuthPlugin::new().with_authorizer(allow_apps_read()))
        .boot_http(axum::Router::new(), None)
        .await
        .expect("restricted mcp with outer auth plugin must boot");
    let http = running.http().unwrap();

    // 携带 AuthPlugin 不认识的独立 PAT 访问 /mcp：外层必须按 Passthrough 放行，交由 RestrictedMcpRuntime 验签通过
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("authorization", "Bearer pat-hub-allow")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(),
        ))
        .unwrap();
    let resp = http.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(parsed["result"]["tools"][0]["name"], "hub_list_iam_apps");

    // 错误 PAT 仍由受限模式拒绝并返回 401 + RFC 9728 WWW-Authenticate 头
    let req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("authorization", "Bearer pat-invalid")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string(),
        ))
        .unwrap();
    let resp = http.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(
        resp.headers()
            .get(WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains(
                "resource_metadata=\"https://api.example.com/.well-known/oauth-protected-resource\""
            ))
    );

    running.shutdown().await.unwrap();
}
