use super::{
    HubListApps, LargeQuery, SlowQuery, StubAuthenticator, StubAuthorizer, boot_restricted,
    post_mcp,
};
use crate::rpc::mcp::McpPlugin;
use kxed_core::auth::Authorizer;
use kxed_core::http::StatusCode;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

fn allow_authorizer(actions: &[&str], forbid_subject: Option<&str>) -> Arc<dyn Authorizer> {
    Arc::new(StubAuthorizer {
        allowed_actions: actions.iter().map(|item| (*item).to_owned()).collect(),
        forbid_subject: forbid_subject.map(str::to_owned),
    })
}

fn default_plugin() -> McpPlugin {
    McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"")
}

#[tokio::test]
async fn initialize_and_ping_work_without_pat_and_return_no_tools() {
    let (mut running, http, _, _) = boot_restricted(
        default_plugin(),
        Some(allow_authorizer(&["Hub::Action::\"AppsRead\""], None)),
        false,
    )
    .await;

    let (status, init) = post_mcp(
        &http,
        None,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(init["result"].get("tools").is_none());
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    let (status, ping) = post_mcp(
        &http,
        None,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ping["result"], json!({}));

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn tools_list_and_call_require_pat_and_ignore_cookie_identity() {
    let (mut running, http, counter, _) = boot_restricted(
        default_plugin(),
        Some(allow_authorizer(&["Hub::Action::\"AppsRead\""], None)),
        true,
    )
    .await;

    let (status, _) = post_mcp(
        &http,
        None,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = post_mcp(
        &http,
        Some("pat-invalid"),
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = post_mcp(
        &http,
        Some("pat-forbidden-endpoint"),
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = post_mcp(
        &http,
        Some("pat-unavailable"),
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(counter.load(Ordering::SeqCst), 0);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn wildcard_and_legacy_scopes_are_rejected_without_entering_query() {
    let (mut running, http, counter, _) = boot_restricted(
        default_plugin(),
        Some(allow_authorizer(&["Hub::Action::\"AppsRead\""], None)),
        false,
    )
    .await;

    for token in ["pat-wildcard", "pat-legacy"] {
        let (status, listed) = post_mcp(
            &http,
            Some(token),
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["result"]["tools"], json!([]));

        let (status, called) = post_mcp(
            &http,
            Some(token),
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "hub_list_iam_apps", "arguments": {} }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(called["result"]["isError"], true);
        assert_eq!(
            called["result"]["structuredContent"]["error"]["status"],
            403
        );
    }
    assert_eq!(counter.load(Ordering::SeqCst), 0);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn valid_pat_and_cedar_allow_lists_only_registered_tools_and_narrows_auth_context() {
    let (mut running, http, _, _) = boot_restricted(
        default_plugin(),
        Some(allow_authorizer(&["Hub::Action::\"AppsRead\""], None)),
        true,
    )
    .await;

    let (status, listed) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "hub_list_iam_apps");
    assert!(
        tools[0]["inputSchema"]["properties"]
            .get("filter")
            .is_some()
    );

    let (status, called) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "hub_list_iam_apps",
                "arguments": { "filter": "hub" }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(called["result"]["isError"], false);
    let out = &called["result"]["structuredContent"];
    assert_eq!(out["filter"], "hub");
    assert_eq!(out["principal"], "Hub::Employee::\"emp-1\"");
    assert_eq!(out["tenant"], "t-acme");
    assert_eq!(out["credential_id"], "cred-1");
    assert_eq!(out["is_restricted_token"], true);
    assert_eq!(out["token_abilities"], json!(["Hub::Action::\"AppsRead\""]));
    assert_eq!(out["is_cookie_session"], false);
    assert_eq!(out["auth_scheme"], "pat");

    let (status, unknown) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "unregistered_tool", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unknown["result"]["isError"], true);
    assert_eq!(
        unknown["result"]["structuredContent"]["error"]["status"],
        404
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cedar_forbid_and_missing_authorizer_fail_closed() {
    let (mut running_forbid, http_forbid, counter_forbid, _) = boot_restricted(
        default_plugin(),
        Some(allow_authorizer(
            &["Hub::Action::\"AppsRead\""],
            Some("emp-denied"),
        )),
        false,
    )
    .await;

    let (_, listed) = post_mcp(
        &http_forbid,
        Some("pat-hub-forbid"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(listed["result"]["tools"], json!([]));

    let (_, called) = post_mcp(
        &http_forbid,
        Some("pat-hub-forbid"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(called["result"]["isError"], true);
    assert_eq!(
        called["result"]["structuredContent"]["error"]["status"],
        403
    );
    assert_eq!(counter_forbid.load(Ordering::SeqCst), 0);
    running_forbid.shutdown().await.unwrap();

    let (mut running_missing, http_missing, counter_missing, _) =
        boot_restricted(default_plugin(), None, false).await;

    let (status_listed_missing, listed_missing) = post_mcp(
        &http_missing,
        Some("pat-hub-allow"),
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status_listed_missing, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(listed_missing["error"], "authorization_unavailable");

    let (status_called_missing, called_missing) = post_mcp(
        &http_missing,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status_called_missing, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(called_missing["error"], "authorization_unavailable");
    assert_eq!(counter_missing.load(Ordering::SeqCst), 0);

    running_missing.shutdown().await.unwrap();
}

#[tokio::test]
async fn timeout_drops_unfinished_query_and_max_response_bytes_rejects_oversize() {
    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_timeout(Duration::from_millis(50))
        .with_max_response_bytes(256)
        .with_query::<SlowQuery>("hub:mcp.read", "Hub::Action::\"SlowRead\"")
        .with_query::<LargeQuery>("hub:mcp.read", "Hub::Action::\"LargeRead\"");
    let authorizer: Arc<dyn Authorizer> = Arc::new(StubAuthorizer {
        allowed_actions: BTreeSet::from([
            "Hub::Action::\"SlowRead\"".to_owned(),
            "Hub::Action::\"LargeRead\"".to_owned(),
        ]),
        forbid_subject: None,
    });
    let (mut running, http, _, drop_flag) = boot_restricted(plugin, Some(authorizer), false).await;

    let (status, timed_out) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "restricted_slow_query", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(timed_out["result"]["isError"], true);
    assert_eq!(
        timed_out["result"]["structuredContent"]["error"]["code"],
        "rpc_timeout"
    );
    assert!(
        drop_flag.load(Ordering::SeqCst),
        "timed-out query future must be dropped immediately"
    );

    let (status, too_large) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "restricted_large_query", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(too_large["result"]["isError"], true);
    assert_eq!(
        too_large["result"]["structuredContent"]["error"]["code"],
        "rpc_too_large"
    );

    running.shutdown().await.unwrap();
}
