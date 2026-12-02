//! Streamable HTTP 上的 JSON-RPC：`initialize`、`ping`、`tools/list` 与 `tools/call`，无会话模式。

use super::governance::{
    execute_tools, format_app_error, search_tools, GovernanceOutcome, EXECUTE_TOOLS_NAME,
    SEARCH_TOOLS_NAME,
};
use super::schema::{flat_tools, governance_tools};
use super::{McpGovernanceConfig, McpState};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::{
    accepts_with_scheme, AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme,
};
use kxed_runtime::procedure::{
    BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Origin, Session, WireOutput,
    CONFIRMATION_HEADER, TRANSPORT_UNSUPPORTED,
};
use serde_json::{json, Value};
use std::sync::Arc;

const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_BODY_BYTES: usize = 256 * 1024;
const JSON_MEDIA: &str = "application/json";

pub(crate) async fn handle(State(state): State<Arc<McpState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if !is_json_content(&parts.headers) {
        return AppErr::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "MCP HTTP endpoint takes application/json",
        )
        .with_code("unsupported_media_type")
        .into_response();
    }
    if let Err(error) = check_origin(&parts.headers, &parts.uri, &parts.extensions) {
        return error.into_response();
    }
    let Ok(bytes) = to_bytes(body, MAX_BODY_BYTES).await else {
        return reply(Value::Null, Err((-32700, "request body is unreadable")));
    };
    let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
        return reply(Value::Null, Err((-32700, "invalid JSON")));
    };
    let id = message.get("id").cloned();
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let outcome = match method {
        "initialize" => Ok(initialize()),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(match &state.governance {
            Some(config) => governance_tools(config),
            None => flat_tools(),
        }),
        "tools/call" => match call(
            state.governance.as_ref(),
            &parts.headers,
            &parts.extensions,
            message.get("params"),
        )
        .await
        {
            CallOutcome::JsonRpc(result) => result,
            CallOutcome::Http(response) => return response,
        },
        _ if id.is_none() => return StatusCode::ACCEPTED.into_response(),
        _ => Err((-32601, "method not found")),
    };
    match id {
        Some(id) => reply(id, outcome),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn reply(id: Value, outcome: Result<Value, (i64, &'static str)>) -> Response {
    let body = match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    };
    Json(body).into_response()
}

fn initialize() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "kxed", "version": env!("CARGO_PKG_VERSION") },
    })
}

enum CallOutcome {
    JsonRpc(Result<Value, (i64, &'static str)>),
    Http(Response),
}

/// 未认证返回 HTTP 401，客户端版本过旧返回 HTTP 426；业务错误用 tool 结果，协议错误用 JSON-RPC error。
async fn call(
    governance: Option<&McpGovernanceConfig>,
    headers: &HeaderMap,
    extensions: &axum::http::Extensions,
    params: Option<&Value>,
) -> CallOutcome {
    let Some(params) = params else {
        return CallOutcome::JsonRpc(Err((-32602, "tools/call needs params")));
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return CallOutcome::JsonRpc(Err((-32602, "tools/call needs a name")));
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let Ok(ctx) = AppCtx::from_extensions(extensions) else {
        return CallOutcome::JsonRpc(Err((-32603, "request context is missing")));
    };
    let client_ip = ctx.client_ip();
    let credential = match credential(&ctx, headers).await {
        Ok(credential) => credential,
        Err(error) if error.status() == StatusCode::UNAUTHORIZED => {
            return CallOutcome::Http(error.into_response());
        }
        Err(error) => return CallOutcome::JsonRpc(Ok(tool_app_error(&error))),
    };
    let session = match Session::open(
        ctx,
        Origin::Remote { client_ip },
        credential,
        Capabilities::MCP,
    ) {
        Ok(session) => session,
        Err(error) => return CallOutcome::JsonRpc(Ok(tool_app_error(&error))),
    };
    if let Some(config) = governance {
        return call_governed(&session, config, headers, name, arguments).await;
    }
    call_flat(&session, headers, name, arguments).await
}

async fn call_governed(
    session: &Session,
    config: &McpGovernanceConfig,
    headers: &HeaderMap,
    name: &str,
    arguments: Value,
) -> CallOutcome {
    let outcome = match name {
        SEARCH_TOOLS_NAME => search_tools(session, config, arguments).await,
        EXECUTE_TOOLS_NAME => execute_tools(session, headers, config, arguments).await,
        _ => {
            return CallOutcome::JsonRpc(Ok(tool_failure(&format!(
                "governance mode is enabled; use `{SEARCH_TOOLS_NAME}` to discover tools and `{EXECUTE_TOOLS_NAME}` to invoke them"
            ))));
        }
    };
    match outcome {
        GovernanceOutcome::Tool { payload, is_error } => {
            CallOutcome::JsonRpc(Ok(tool_structured(payload, is_error)))
        }
        GovernanceOutcome::Http(response) => CallOutcome::Http(response),
    }
}

async fn call_flat(
    session: &Session,
    headers: &HeaderMap,
    name: &str,
    arguments: Value,
) -> CallOutcome {
    let idempotency_key = match IdempotencyKeyHeader::client_key(headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return CallOutcome::JsonRpc(Ok(tool_app_error(&error))),
    };
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version: CallMeta::api_version_from_headers(headers),
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: "mcp",
    };
    let outcome = match session
        .call(CallRequest::new(name.to_owned(), arguments).with_meta(meta))
        .await
    {
        Ok(WireOutput::Value(value)) => tool_success(value),
        Ok(WireOutput::Stream(_)) => tool_app_error(
            &TRANSPORT_UNSUPPORTED
                .err("this procedure is a subscription; MCP exports value calls only"),
        ),
        Err(error)
            if error.status() == StatusCode::UNAUTHORIZED
                || error.code() == Some("rpc_upgrade_required") =>
        {
            return CallOutcome::Http(error.into_response());
        }
        Err(error) => tool_app_error(&error),
    };
    CallOutcome::JsonRpc(Ok(outcome))
}

async fn credential(ctx: &AppCtx, headers: &HeaderMap) -> Result<Option<Credential>, AppErr> {
    if ctx.identity().is_some() {
        // 外层 `AuthLayer` 已解析 Bearer / JWT / Cookie 并写入请求上下文，交由 `Session` 读取 Ambient 身份。
        return Ok(None);
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("Bearer")
                .then_some(token.trim())
        })
        .filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Ok(None);
    };
    let Some(resolution) = ctx.state::<BearerResolution>() else {
        return Err(AppErr::wiring(
            "an MCP bearer needs AuthPlugin; register it to accept credentials",
        ));
    };
    let identity = resolution.resolve(Arc::from(token)).await?;
    Ok(Some(Credential {
        guard: identity.guard().clone(),
        auth_session: Arc::from(identity.auth_session().unwrap_or(identity.subject())),
        subject: Arc::from(identity.subject()),
        tenant: identity.tenant().map(Arc::from),
    }))
}

fn tool_success(value: Value) -> Value {
    tool_structured(value, false)
}

fn tool_structured(value: Value, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": value.to_string() }],
        "structuredContent": value,
        "isError": is_error,
    })
}

fn is_json_content(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(JSON_MEDIA))
}

fn check_origin(
    headers: &HeaderMap,
    uri: &Uri,
    extensions: &axum::http::Extensions,
) -> Result<(), AppErr> {
    let Ok(ctx) = AppCtx::from_extensions(extensions) else {
        return Ok(());
    };
    let cookie = ctx
        .identity()
        .is_some_and(|identity| identity.is_cookie_session());
    let browser_headers =
        headers.contains_key(header::ORIGIN) || headers.contains_key("sec-fetch-site");
    if !cookie && !browser_headers {
        return Ok(());
    }
    let allowed = ctx.state::<AllowedOrigins>().unwrap_or_default();
    let scheme = RequestScheme::from_extensions(extensions);
    if accepts_with_scheme(headers, uri, allowed.as_slice(), Some(scheme)) {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::FORBIDDEN,
        "cross-site requests to the MCP endpoint are refused; send from the app's own origin or use a Bearer token",
    )
    .with_code("rpc_cross_site_denied"))
}

fn tool_app_error(error: &AppErr) -> Value {
    let text = error.to_string();
    let structured = format_app_error(error, None);
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": { "error": structured },
        "isError": true,
    })
}

fn tool_failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}
