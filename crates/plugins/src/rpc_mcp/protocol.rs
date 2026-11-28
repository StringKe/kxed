//! Streamable HTTP 上的 JSON-RPC：`initialize`、`ping`、`tools/list` 与 `tools/call`，无会话模式。

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::{
    accepts_with_scheme, AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme,
};
use kxed_runtime::procedure::schema::{self, SchemaSet};
use kxed_runtime::procedure::{
    public_list, BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Origin,
    Session, WireOutput, CONFIRMATION_HEADER,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;

const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_BODY_BYTES: usize = 64 * 1024;
const API_HEADER: &str = "x-kxed-api";
const JSON_MEDIA: &str = "application/json";

pub(crate) async fn handle(request: Request) -> Response {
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
        "tools/list" => Ok(tools()),
        "tools/call" => {
            match call(&parts.headers, &parts.extensions, message.get("params")).await {
                CallOutcome::JsonRpc(result) => result,
                CallOutcome::Http(response) => return response,
            }
        }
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

/// 每个对外的值调用 procedure 一个 tool；subscription 不导出，`internal` 不进名单。
fn tools() -> Value {
    let tools: Vec<Value> = public_list()
        .into_iter()
        .filter(|descriptor| !descriptor.stream)
        .map(|descriptor| {
            json!({
                "name": descriptor.name,
                "description": descriptor.description.trim(),
                "inputSchema": input_schema(descriptor.input),
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// input 的 schema 原样给出，`$ref` 从 describe 的 components 改到 `$defs`。
fn input_schema(source: fn() -> Value) -> Value {
    match schema::normalize(&source()) {
        Ok(set) => rewrite(set),
        Err(_) => json!({ "type": "object" }),
    }
}

fn rewrite(mut set: SchemaSet) -> Value {
    let mut root = std::mem::replace(&mut set.root, Value::Null);
    // MCP 客户端直接读 `inputSchema.properties`：根是单个 `$ref` 时把目标定义展开成根，其余类型留在 `$defs`。
    let inlined = root
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
        .map(str::to_owned);
    if let Some(name) = &inlined {
        if let Some(definition) = set.types.remove(name) {
            root = definition;
        }
    }
    rewrite_refs(&mut root);
    for definition in set.types.values_mut() {
        rewrite_refs(definition);
    }
    if !set.types.is_empty() {
        let mut defs = Map::new();
        for (name, definition) in set.types {
            defs.insert(name, definition);
        }
        if let Some(map) = root.as_object_mut() {
            map.insert("$defs".to_owned(), Value::Object(defs));
        }
    }
    root
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(entries) => {
            if let Some(Value::String(reference)) = entries.get_mut("$ref") {
                if let Some(name) = reference.strip_prefix("#/components/schemas/") {
                    *reference = format!("#/$defs/{name}");
                }
            }
            for nested in entries.values_mut() {
                rewrite_refs(nested);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}

enum CallOutcome {
    JsonRpc(Result<Value, (i64, &'static str)>),
    Http(Response),
}

/// 未认证返回 HTTP 401（触发 MCP 客户端携带凭据），其余业务错误作为 tool 结果返回（`isError: true`），协议错误走 JSON-RPC error。
async fn call(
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
        Err(error) => return CallOutcome::JsonRpc(Ok(tool_failure(&error.to_string()))),
    };
    let idempotency_key = match IdempotencyKeyHeader::client_key(headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return CallOutcome::JsonRpc(Ok(tool_failure(&error.to_string()))),
    };
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version: text(API_HEADER).and_then(|value| value.trim().parse().ok()),
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: "mcp",
    };
    let session = match Session::open(
        ctx,
        Origin::Remote { client_ip },
        credential,
        Capabilities::MCP,
    ) {
        Ok(session) => session,
        Err(error) => return CallOutcome::JsonRpc(Ok(tool_failure(&error.to_string()))),
    };
    let outcome = match session
        .call(CallRequest::new(name.to_owned(), arguments).with_meta(meta))
        .await
    {
        Ok(WireOutput::Value(value)) => tool_success(value),
        Ok(WireOutput::Stream(_)) => {
            tool_failure("this procedure is a subscription; MCP exports value calls only")
        }
        Err(error) if error.status() == StatusCode::UNAUTHORIZED => {
            return CallOutcome::Http(error.into_response());
        }
        Err(error) => tool_failure(&error.to_string()),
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
    json!({
        "content": [{ "type": "text", "text": value.to_string() }],
        "structuredContent": value,
        "isError": false,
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

fn tool_failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}
