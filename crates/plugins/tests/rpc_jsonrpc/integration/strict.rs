//! 覆盖 `JsonRpcPlugin` 严格单请求选项：非空字符串 `id`、长度上限、拒绝未知/重复字段、先鉴权后解析与自定义协议错误返回格式。

use super::support::{boot, post_json, post_raw, post_raw_exact_headers, with_test_context};
use kxed_core::http::extract::Json;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::rpc::jsonrpc::{
    INVALID_PARAMS, INVALID_REQUEST, JsonRpcAuthFailure, JsonRpcAuthenticator, JsonRpcCaller,
    JsonRpcFuture, JsonRpcPlugin, JsonRpcProtocolErrorCtx, JsonRpcProtocolErrorKind,
    JsonRpcResponse, JsonRpcStrictSingleOptions, PARSE_ERROR,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingBearerAuth {
    expected: String,
    calls: Arc<AtomicUsize>,
}

impl JsonRpcAuthenticator for CountingBearerAuth {
    fn authenticate<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        headers: &'a HeaderMap,
    ) -> JsonRpcFuture<'a, Result<JsonRpcCaller, JsonRpcAuthFailure>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::to_owned);
        let expected = self.expected.clone();
        Box::pin(async move {
            if token.as_deref() == Some(expected.as_str()) {
                Ok(JsonRpcCaller::new("partner-strict"))
            } else {
                Err(JsonRpcAuthFailure::http(
                    AppErr::new(StatusCode::UNAUTHORIZED, "unauthorized")
                        .with_code("rpc_unauthorized"),
                ))
            }
        })
    }
}

#[tokio::test]
async fn strict_single_rejects_invalid_ids_unknown_fields_and_duplicate_fields() {
    let plugin = JsonRpcPlugin::new()
        .with_path("/strict-rpc")
        .with_strict_single(JsonRpcStrictSingleOptions::new().with_max_id_bytes(Some(16)))
        .with_method_handler("wallet.echo", |call| async move {
            Ok(json!({ "id": call.id, "params": call.params }))
        });

    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 批量数组被拒
    let (status, body) = post_json(
        &http,
        "/strict-rpc",
        &[],
        &json!([{ "jsonrpc": "2.0", "id": "ok-1", "method": "wallet.echo", "params": {} }]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["error"]["code"], INVALID_REQUEST);

    // 无 id 通知被拒
    let (status, body) = post_json(
        &http,
        "/strict-rpc",
        &[],
        &json!({ "jsonrpc": "2.0", "method": "wallet.echo", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["error"]["code"], INVALID_REQUEST);

    // 数值 id、null id、空字符串与纯空白字符串 id 均被拒，响应 id 为 null
    for bad_id in [json!(42), Value::Null, json!(""), json!("   ")] {
        let (status, body) = post_json(
            &http,
            "/strict-rpc",
            &[],
            &json!({ "jsonrpc": "2.0", "id": bad_id, "method": "wallet.echo", "params": {} }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = body.unwrap();
        assert_eq!(body["id"], Value::Null);
        assert_eq!(body["error"]["code"], INVALID_REQUEST);
    }

    // 超出长度上限（17 > 16）被拒，等于上限（16）放行
    let (status, body) = post_json(
        &http,
        "/strict-rpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "12345678901234567", "method": "wallet.echo", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = body.unwrap();
    assert_eq!(body["id"], Value::Null);
    assert_eq!(body["error"]["code"], INVALID_REQUEST);

    let (status, body) = post_json(
        &http,
        "/strict-rpc",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "1234567890123456", "method": "wallet.echo", "params": { "k": 1 } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = body.unwrap();
    assert_eq!(body["id"], "1234567890123456");
    assert_eq!(body["result"]["params"]["k"], 1);

    // 顶层未知字段被拒
    let (status, body) = post_json(
        &http,
        "/strict-rpc",
        &[],
        &json!({
            "jsonrpc": "2.0",
            "id": "req-unknown",
            "method": "wallet.echo",
            "params": {},
            "extra": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = body.unwrap();
    assert_eq!(body["id"], "req-unknown");
    assert_eq!(body["error"]["code"], INVALID_REQUEST);
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown field `extra`")
    );

    // 顶层重复字段被拒
    let (status, raw) = post_raw(
        &http,
        "/strict-rpc",
        &[],
        r#"{"jsonrpc":"2.0","id":"a","id":"b","method":"wallet.echo","params":{}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let parsed: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(parsed["error"]["code"], INVALID_REQUEST);
    assert!(
        parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("duplicate field `id`")
    );

    // 嵌套 params 重复字段同样被拒
    let (status, raw) = post_raw(
        &http,
        "/strict-rpc",
        &[],
        r#"{"jsonrpc":"2.0","id":"req-dup","method":"wallet.echo","params":{"amount":1,"amount":2}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let parsed: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(parsed["error"]["code"], INVALID_REQUEST);
    assert!(
        parsed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("duplicate field `amount`")
    );

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn strict_single_auth_before_parse_and_custom_protocol_error_formatter() {
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let plugin = JsonRpcPlugin::new()
        .with_path("/strict-auth")
        .with_max_body_bytes(256)
        .with_require_object_params(true)
        .with_strict_single(JsonRpcStrictSingleOptions::new().with_auth_before_parse(true))
        .with_authenticator(Arc::new(CountingBearerAuth {
            expected: "tok-strict".to_owned(),
            calls: Arc::clone(&auth_calls),
        }))
        .with_protocol_error_formatter(Arc::new(|ctx: JsonRpcProtocolErrorCtx<'_>| {
            let status = match ctx.kind {
                JsonRpcProtocolErrorKind::BodyTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
                JsonRpcProtocolErrorKind::ParseError
                | JsonRpcProtocolErrorKind::InvalidRequest
                | JsonRpcProtocolErrorKind::InvalidParams => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            let enriched = ctx.error.with_data(json!({
                "platform_code": format!("PROTO_{:?}", ctx.kind),
            }));
            (status, Json(JsonRpcResponse::err(ctx.id, enriched))).into_response()
        }))
        .with_method_handler("wallet.ping", |call| async move {
            Ok(json!({ "caller": call.caller.unwrap().subject }))
        });

    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 未鉴权 + 非法 JSON：先鉴权，返回 401，不触发 -32700 ParseError
    let (status, _) = post_raw(&http, "/strict-auth", &[], "{not-json").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(auth_calls.load(Ordering::SeqCst), 1);

    // 已鉴权 + 非法 JSON：进入自定义协议错误格式化器 -> HTTP 400 + -32700 + platform_code
    let (status, raw) = post_raw(
        &http,
        "/strict-auth",
        &[("authorization", "Bearer tok-strict")],
        "{not-json",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(body["error"]["code"], PARSE_ERROR);
    assert_eq!(body["error"]["data"]["platform_code"], "PROTO_ParseError");

    // 已鉴权 + 请求体超限 -> HTTP 413 + PROTO_BodyTooLarge
    let oversized = format!(
        r#"{{"jsonrpc":"2.0","id":"big","method":"wallet.ping","params":{{"pad":"{}"}}}}"#,
        "x".repeat(300)
    );
    let (status, raw) = post_raw(
        &http,
        "/strict-auth",
        &[("authorization", "Bearer tok-strict")],
        &oversized,
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let body: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(body["error"]["code"], PARSE_ERROR);
    assert_eq!(body["error"]["data"]["platform_code"], "PROTO_BodyTooLarge");

    // 已鉴权 + params 非对象 -> HTTP 400 + -32602 + PROTO_InvalidParams
    let (status, body) = post_json(
        &http,
        "/strict-auth",
        &[("authorization", "Bearer tok-strict")],
        &json!({ "jsonrpc": "2.0", "id": "p1", "method": "wallet.ping", "params": [1] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body = body.unwrap();
    assert_eq!(body["id"], "p1");
    assert_eq!(body["error"]["code"], INVALID_PARAMS);
    assert_eq!(
        body["error"]["data"]["platform_code"],
        "PROTO_InvalidParams"
    );

    // 已鉴权 + 正常调用：仅鉴权一次并成功分发
    let before = auth_calls.load(Ordering::SeqCst);
    let (status, body) = post_json(
        &http,
        "/strict-auth",
        &[("authorization", "Bearer tok-strict")],
        &json!({ "jsonrpc": "2.0", "id": "ok-1", "method": "wallet.ping", "params": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["result"]["caller"], "partner-strict");
    assert_eq!(auth_calls.load(Ordering::SeqCst), before + 1);

    running.shutdown().await.unwrap();
}

#[test]
fn strict_single_rejects_zero_max_id_bytes_at_check_config() {
    let config = kxed_core::ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(config, Vec::new());
    let plugin = JsonRpcPlugin::new()
        .with_strict_single(JsonRpcStrictSingleOptions::new().with_max_id_bytes(Some(0)));
    let error = plugin.check_config(&probe).unwrap_err();
    assert!(error.to_string().contains("max_id_bytes"), "{error}");
}

#[tokio::test]
async fn auth_before_parse_runs_before_content_type_check() {
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let plugin = JsonRpcPlugin::new()
        .with_path("/strict-auth-ct")
        .with_auth_before_parse(true)
        .with_authenticator(Arc::new(CountingBearerAuth {
            expected: "tok-ct".to_owned(),
            calls: Arc::clone(&auth_calls),
        }))
        .with_method_handler("wallet.ping", |_| async { Ok(json!({ "ok": true })) });

    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 无凭据且无 Content-Type：必须先鉴权返回 401，而不是 415
    let (status, _) = post_raw_exact_headers(&http, "/strict-auth-ct", &[], "{not-json").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(auth_calls.load(Ordering::SeqCst), 1);

    // 无凭据且错误 Content-Type：仍返回 401
    let (status, _) = post_raw_exact_headers(
        &http,
        "/strict-auth-ct",
        &[("content-type", "text/plain")],
        "hello",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(auth_calls.load(Ordering::SeqCst), 2);

    // 携带有效凭据但无 Content-Type：鉴权通过后再检查媒体类型，返回 415
    let (status, _) = post_raw_exact_headers(
        &http,
        "/strict-auth-ct",
        &[("authorization", "Bearer tok-ct")],
        r#"{"jsonrpc":"2.0","id":"1","method":"wallet.ping"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(auth_calls.load(Ordering::SeqCst), 3);

    // 携带有效凭据与 application/json：正常放行
    let (status, body) = post_json(
        &http,
        "/strict-auth-ct",
        &[("authorization", "Bearer tok-ct")],
        &json!({ "jsonrpc": "2.0", "id": "ok", "method": "wallet.ping" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.unwrap()["result"]["ok"], true);
    running.shutdown().await.unwrap();

    // 默认未开启 auth_before_parse 时保持原顺序：无凭据且无 Content-Type 返回 415
    let default_calls = Arc::new(AtomicUsize::new(0));
    let default_plugin = JsonRpcPlugin::new()
        .with_path("/default-auth-ct")
        .with_authenticator(Arc::new(CountingBearerAuth {
            expected: "tok-ct".to_owned(),
            calls: Arc::clone(&default_calls),
        }))
        .with_method_handler("wallet.ping", |_| async { Ok(json!({ "ok": true })) });
    let mut default_running = boot(default_plugin).await;
    let default_http =
        with_test_context(default_running.http().unwrap(), default_running.app_state());
    let (status, _) = post_raw_exact_headers(&default_http, "/default-auth-ct", &[], "{}").await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(default_calls.load(Ordering::SeqCst), 0);
    default_running.shutdown().await.unwrap();
}
