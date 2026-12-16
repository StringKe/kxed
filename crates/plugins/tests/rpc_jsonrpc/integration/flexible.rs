//! 覆盖 H3 `JsonRpcPlugin` 灵活模式：禁用 Batch/Notification、强制对象 params、自定义鉴权（HTTP 401 vs JSON-RPC 错误）与非 Procedure 自定义分发。

use super::support::{boot, post_json, with_test_context};
use axum::http::{HeaderMap, StatusCode};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::rpc::jsonrpc::{
    JsonRpcAuthFailure, JsonRpcAuthenticator, JsonRpcCallCtx, JsonRpcCaller,
    JsonRpcDispatchResult, JsonRpcDispatcher, JsonRpcError, JsonRpcFuture, JsonRpcPlugin,
    INVALID_PARAMS, INVALID_REQUEST,
};
use serde_json::{json, Value};
use std::sync::Arc;

struct StaticTokenAuth {
    expected: String,
    as_http_401: bool,
}

impl JsonRpcAuthenticator for StaticTokenAuth {
    fn authenticate<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        headers: &'a HeaderMap,
    ) -> JsonRpcFuture<'a, Result<JsonRpcCaller, JsonRpcAuthFailure>> {
        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::to_owned);
        let expected = self.expected.clone();
        let as_http_401 = self.as_http_401;
        Box::pin(async move {
            if token.as_deref() == Some(expected.as_str()) {
                Ok(JsonRpcCaller::new("partner-a").with_scopes(["stats:read"]))
            } else if as_http_401 {
                Err(JsonRpcAuthFailure::http(
                    AppErr::new(StatusCode::UNAUTHORIZED, "missing or invalid token")
                        .with_code("rpc_unauthorized"),
                ))
            } else {
                Err(JsonRpcAuthFailure::rpc(
                    JsonRpcError::new(-32001, "unauthorized")
                        .with_data(json!({ "class": "unauthorized", "retryable": false })),
                ))
            }
        })
    }
}

struct CustomDispatcher;

impl JsonRpcDispatcher for CustomDispatcher {
    fn dispatch<'a>(
        &'a self,
        call: JsonRpcCallCtx,
    ) -> JsonRpcFuture<'a, JsonRpcDispatchResult> {
        Box::pin(async move {
            if call.method == "custom.echo_caller" {
                let subject = call
                    .caller
                    .as_ref()
                    .map(|c| c.subject.clone())
                    .unwrap_or_default();
                JsonRpcDispatchResult::Handled(Ok(json!({
                    "subject": subject,
                    "params": call.params,
                })))
            } else {
                JsonRpcDispatchResult::NotHandled
            }
        })
    }
}

#[tokio::test]
async fn flexible_mode_disables_batch_notifications_and_supports_custom_auth_and_handlers() {
    let plugin = JsonRpcPlugin::new()
        .with_path("/rpc")
        .with_batch_enabled(false)
        .with_notifications_enabled(false)
        .with_require_object_params(true)
        .with_authenticator(Arc::new(StaticTokenAuth {
            expected: "secret-1".to_owned(),
            as_http_401: true,
        }))
        .with_dispatcher(Arc::new(CustomDispatcher))
        .with_method_handler("analysis.stats.get", |call| async move {
            let caller = call.caller.expect("authenticated caller");
            if !caller.has_scope("stats:read") {
                return Err(JsonRpcError::new(-32003, "forbidden"));
            }
            Ok(json!({ "ok": true, "caller": caller.subject, "query": call.params }))
        });

    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 禁用 Batch：数组请求直接返回 -32600。
    let (status, body) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer secret-1")],
        &json!([{ "jsonrpc": "2.0", "id": 1, "method": "analysis.stats.get", "params": {} }]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["error"]["code"], INVALID_REQUEST);

    // 禁用 Notification：缺少 id 返回 -32600。
    let (status, body) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer secret-1")],
        &json!({ "jsonrpc": "2.0", "method": "analysis.stats.get", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["error"]["code"], INVALID_REQUEST);

    // 强制对象 params：传数组返回 -32602。
    let (status, body) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer secret-1")],
        &json!({ "jsonrpc": "2.0", "id": "r1", "method": "analysis.stats.get", "params": [1, 2] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["error"]["code"], INVALID_PARAMS);

    // HTTP 401 鉴权失败模式。
    let (status, _) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer wrong")],
        &json!({ "jsonrpc": "2.0", "id": "r2", "method": "analysis.stats.get", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 命中 method_handler。
    let (status, body) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer secret-1")],
        &json!({ "jsonrpc": "2.0", "id": "r3", "method": "analysis.stats.get", "params": { "day": "2026-12-16" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = body.unwrap();
    assert_eq!(body["id"], "r3");
    assert_eq!(body["result"]["caller"], "partner-a");
    assert_eq!(body["result"]["query"]["day"], "2026-12-16");

    // 命中自定义 dispatcher。
    let (status, body) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer secret-1")],
        &json!({ "jsonrpc": "2.0", "id": "r4", "method": "custom.echo_caller", "params": { "x": 1 } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["result"]["subject"], "partner-a");

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn custom_authenticator_can_return_jsonrpc_envelope_with_request_id() {
    let plugin = JsonRpcPlugin::new()
        .with_path("/rpc")
        .with_authenticator(Arc::new(StaticTokenAuth {
            expected: "secret-2".to_owned(),
            as_http_401: false,
        }));
    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (status, body) = post_json(
        &http,
        "/rpc",
        &[("authorization", "Bearer wrong")],
        &json!({ "jsonrpc": "2.0", "id": "req-99", "method": "jrpc.ping" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = body.unwrap();
    assert_eq!(body["id"], "req-99");
    assert_eq!(body["error"]["code"], -32001);
    assert_eq!(body["error"]["data"]["class"], "unauthorized");

    running.shutdown().await.unwrap();
}
