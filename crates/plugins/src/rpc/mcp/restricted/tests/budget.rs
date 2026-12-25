use super::{HubListApps, StubAuthenticator, StubAuthorizer, boot_restricted, post_mcp};
use crate::rpc::mcp::{
    McpPlugin, RestrictedMcpAuthError, RestrictedMcpAuthenticator, RestrictedMcpIdentity,
    RestrictedMcpRequest,
};
use kxed_core::AppCtx;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, FilterPlan, FilterRequest,
    PrincipalUid,
};
use kxed_core::http::StatusCode;
use kxed_core::testing::geometric_midpoint;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const REQUEST_TIMEOUT: Duration = Duration::from_millis(50);
const SLOW_DEPENDENCY_DELAY: Duration = Duration::from_secs(5);

struct SlowAuthenticator {
    delay: Duration,
    dropped: Arc<AtomicBool>,
}

impl RestrictedMcpAuthenticator for SlowAuthenticator {
    fn authenticate<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        _token: &'a str,
        _request: &'a RestrictedMcpRequest,
    ) -> BoxFuture<'a, Result<RestrictedMcpIdentity, RestrictedMcpAuthError>> {
        let delay = self.delay;
        let dropped = Arc::clone(&self.dropped);
        Box::pin(async move {
            struct Guard(Arc<AtomicBool>);
            impl Drop for Guard {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }
            let _guard = Guard(dropped);
            tokio::time::sleep(delay).await;
            let principal = PrincipalUid::new("Hub::Employee", "emp-1").unwrap();
            Ok(RestrictedMcpIdentity::new(principal, "cred-slow").with_scope("hub:mcp.read"))
        })
    }
}

struct UnavailableAuthorizer;

impl Authorizer for UnavailableAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async { Err(AuthzError::Unavailable("cedar store offline".to_owned())) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Err(AuthzError::Unavailable("cedar store offline".to_owned())) })
    }
}

struct SlowAuthorizer {
    delay: Duration,
}

impl Authorizer for SlowAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let delay = self.delay;
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            Ok(AuthzDecision::allow(vec!["permit-read".to_owned()], 0))
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

fn allow_apps_authorizer() -> Arc<dyn Authorizer> {
    Arc::new(StubAuthorizer {
        allowed_actions: BTreeSet::from(["Hub::Action::\"AppsRead\"".to_owned()]),
        forbid_subject: None,
    })
}

#[tokio::test]
async fn slow_authentication_is_bounded_by_single_request_timeout() {
    let dropped = Arc::new(AtomicBool::new(false));
    let timeout_bound = geometric_midpoint(REQUEST_TIMEOUT, SLOW_DEPENDENCY_DELAY);
    let plugin = McpPlugin::restricted(SlowAuthenticator {
        delay: SLOW_DEPENDENCY_DELAY,
        dropped: Arc::clone(&dropped),
    })
    .with_timeout(REQUEST_TIMEOUT)
    .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");

    let (mut running, http, counter, _) =
        boot_restricted(plugin, Some(allow_apps_authorizer()), false).await;

    let started = Instant::now();
    let (status, body) = post_mcp(
        &http,
        Some("pat-slow"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert!(started.elapsed() < timeout_bound);
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(body["error"], "rpc_timeout");
    assert!(dropped.swap(false, Ordering::SeqCst));

    let started = Instant::now();
    let (status, body) = post_mcp(
        &http,
        Some("pat-slow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": {} }
        }),
    )
    .await;
    assert!(started.elapsed() < timeout_bound);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"]["isError"], true);
    assert_eq!(
        body["result"]["structuredContent"]["error"]["code"],
        "rpc_timeout"
    );
    assert!(dropped.load(Ordering::SeqCst));
    assert_eq!(counter.load(Ordering::SeqCst), 0);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn slow_cedar_check_is_bounded_by_single_request_timeout() {
    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_timeout(Duration::from_millis(50))
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");

    let authorizer: Arc<dyn Authorizer> = Arc::new(SlowAuthorizer {
        delay: Duration::from_secs(5),
    });
    let (mut running, http, counter, _) = boot_restricted(plugin, Some(authorizer), false).await;

    let (status, listed) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(listed["error"], "rpc_timeout");

    let (status, called) = post_mcp(
        &http,
        Some("pat-hub-allow"),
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
        called["result"]["structuredContent"]["error"]["code"],
        "rpc_timeout"
    );
    assert_eq!(counter.load(Ordering::SeqCst), 0);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cedar_unavailable_returns_503_instead_of_empty_catalog() {
    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    let authorizer: Arc<dyn Authorizer> = Arc::new(UnavailableAuthorizer);
    let (mut running, http, counter, _) = boot_restricted(plugin, Some(authorizer), false).await;

    let (status, listed) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(listed["error"], "authorization_unavailable");
    assert!(listed.get("result").is_none());

    let (status, called) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(called["error"], "authorization_unavailable");
    assert_eq!(counter.load(Ordering::SeqCst), 0);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn tools_list_and_jsonrpc_envelope_respect_max_response_bytes() {
    let plugin = McpPlugin::restricted(StubAuthenticator)
        .with_max_response_bytes(120)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    let (mut running, http, _, _) =
        boot_restricted(plugin, Some(allow_apps_authorizer()), false).await;

    let (status, listed) = post_mcp(
        &http,
        Some("pat-hub-allow"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(listed["error"], "rpc_too_large");

    running.shutdown().await.unwrap();

    // 精确验证 JSON-RPC 响应信封本身计入 max_response_bytes 上限。
    let probe_plugin = McpPlugin::restricted(StubAuthenticator)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    let (mut probe_running, probe_http, _, _) =
        boot_restricted(probe_plugin, Some(allow_apps_authorizer()), false).await;
    let (_, full_call) = post_mcp(
        &probe_http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": "envelope-budget-id",
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": { "filter": "ok" } }
        }),
    )
    .await;
    let inner_len = serde_json::to_vec(&full_call["result"]).unwrap().len();
    let envelope_len = serde_json::to_vec(&full_call).unwrap().len();
    assert!(envelope_len > inner_len);
    probe_running.shutdown().await.unwrap();

    let tight_plugin = McpPlugin::restricted(StubAuthenticator)
        .with_max_response_bytes(inner_len + 1)
        .with_query::<HubListApps>("hub:mcp.read", "Hub::Action::\"AppsRead\"");
    let (mut tight_running, tight_http, _, _) =
        boot_restricted(tight_plugin, Some(allow_apps_authorizer()), false).await;
    let (status, rejected) = post_mcp(
        &tight_http,
        Some("pat-hub-allow"),
        &json!({
            "jsonrpc": "2.0",
            "id": "envelope-budget-id",
            "method": "tools/call",
            "params": { "name": "hub_list_iam_apps", "arguments": { "filter": "ok" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rejected["result"]["isError"], true);
    assert_eq!(
        rejected["result"]["structuredContent"]["error"]["code"],
        "rpc_too_large"
    );
    tight_running.shutdown().await.unwrap();
}
