//! 受限 MCP 协议执行：强制 PAT 认证、单请求隔离上下文、产品能力码到精确 Cedar Action 投影与全入口统一预算控制。

use super::context::{build_scoped_context, check_cedar_read, has_exact_scope};
use super::timeout::run_for;
use super::{
    RestrictedMcpAuthError, RestrictedMcpIdentity, RestrictedMcpRequest, RestrictedMcpRuntime,
};
use crate::rpc::mcp::protocol::{initialize, tool_app_error_with, tool_success};
use axum::body::Body;
use axum::http::{header, Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::stream::{self, StreamExt as _};
use kxed_core::{AppCtx, AppErr, RequestContext};
use serde_json::{json, Value};
use std::time::Instant;

const AUTH_CONCURRENCY: usize = 16;

enum RestrictedOutcome {
    Success(Value),
    ToolError(AppErr),
    ProtocolError(i64, &'static str),
    Http(Response),
}

pub(crate) async fn handle_request(
    runtime: &RestrictedMcpRuntime,
    headers: &HeaderMap,
    extensions: &Extensions,
    id: Option<Value>,
    method: &str,
    params: Option<&Value>,
) -> Response {
    let timeout = runtime.config.timeout();
    let deadline = Instant::now() + timeout;
    let max_bytes = runtime.config.max_response_bytes();
    let has_id = id.is_some();

    let formatter = AppCtx::from_extensions(extensions).ok().and_then(|ctx| {
        ctx.app_state()
            .get::<kxed_core::SharedErrorFormatter>()
            .map(|f| (*f).clone())
    });
    let outcome = match run_for(
        timeout,
        dispatch(
            runtime, headers, extensions, has_id, method, params, deadline,
        ),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => {
            return timeout_response(method, id, formatter.as_ref(), headers, extensions);
        }
    };

    match outcome {
        RestrictedOutcome::Http(response) => response,
        RestrictedOutcome::Success(value) => match id {
            Some(id) => bounded_jsonrpc_response(
                method,
                id,
                value,
                max_bytes,
                formatter.as_ref(),
                headers,
                extensions,
            ),
            None => StatusCode::ACCEPTED.into_response(),
        },
        RestrictedOutcome::ToolError(error) => match id {
            Some(id) => jsonrpc_ok(
                id,
                tool_app_error_with(&error, formatter.as_ref(), Some(headers), Some(extensions)),
            ),
            None => StatusCode::ACCEPTED.into_response(),
        },
        RestrictedOutcome::ProtocolError(code, message) => match id {
            Some(id) => jsonrpc_error(id, code, message),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

async fn dispatch(
    runtime: &RestrictedMcpRuntime,
    headers: &HeaderMap,
    extensions: &Extensions,
    has_id: bool,
    method: &str,
    params: Option<&Value>,
    deadline: Instant,
) -> RestrictedOutcome {
    match method {
        "initialize" => RestrictedOutcome::Success(initialize()),
        "ping" => RestrictedOutcome::Success(json!({})),
        "tools/list" => handle_tools_list(runtime, headers, extensions, deadline).await,
        "tools/call" => handle_tools_call(runtime, headers, extensions, params, deadline).await,
        _ if !has_id => RestrictedOutcome::Http(StatusCode::ACCEPTED.into_response()),
        _ => RestrictedOutcome::ProtocolError(-32601, "method not found"),
    }
}

async fn handle_tools_list(
    runtime: &RestrictedMcpRuntime,
    headers: &HeaderMap,
    extensions: &Extensions,
    deadline: Instant,
) -> RestrictedOutcome {
    let Ok(outer_ctx) = AppCtx::from_extensions(extensions) else {
        return RestrictedOutcome::ProtocolError(-32603, "request context is missing");
    };
    let identity = match authenticate_pat(runtime, &outer_ctx, headers, "tools/list", None).await {
        Ok(identity) => identity,
        Err(error) => return RestrictedOutcome::Http(auth_error_response(error)),
    };
    if outer_ctx
        .request_context()
        .and_then(RequestContext::authorizer)
        .is_none()
    {
        return RestrictedOutcome::Http(AppErr::authorization_unavailable().into_response());
    }

    let mut candidates = Vec::new();
    for entry in &runtime.entries {
        if !has_exact_scope(&identity, &entry.product_scope) {
            continue;
        }
        match build_scoped_context(&outer_ctx, &identity, entry, deadline) {
            Ok(scoped_ctx) => candidates.push((entry, scoped_ctx)),
            Err(error) if error.status() == StatusCode::FORBIDDEN => continue,
            Err(error) => return RestrictedOutcome::Http(error.into_response()),
        }
    }
    let principal = &identity.principal;
    let futs: Vec<_> = candidates
        .into_iter()
        .map(|(entry, scoped_ctx)| check_restricted_entry(entry, scoped_ctx, principal))
        .collect();
    let mut checks = stream::iter(futs).buffered(AUTH_CONCURRENCY);
    let mut tools = Vec::new();
    while let Some(res) = checks.next().await {
        match res {
            Ok(Some(tool)) => tools.push(tool),
            Ok(None) => {}
            Err(error) => return RestrictedOutcome::Http(error.into_response()),
        }
    }
    RestrictedOutcome::Success(json!({ "tools": tools }))
}

async fn handle_tools_call(
    runtime: &RestrictedMcpRuntime,
    headers: &HeaderMap,
    extensions: &Extensions,
    params: Option<&Value>,
    deadline: Instant,
) -> RestrictedOutcome {
    let Some(params) = params else {
        return RestrictedOutcome::ProtocolError(-32602, "tools/call needs params");
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return RestrictedOutcome::ProtocolError(-32602, "tools/call needs a name");
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let Ok(outer_ctx) = AppCtx::from_extensions(extensions) else {
        return RestrictedOutcome::ProtocolError(-32603, "request context is missing");
    };

    let identity =
        match authenticate_pat(runtime, &outer_ctx, headers, "tools/call", Some(name)).await {
            Ok(identity) => identity,
            Err(error) => return RestrictedOutcome::Http(auth_error_response(error)),
        };
    if outer_ctx
        .request_context()
        .and_then(RequestContext::authorizer)
        .is_none()
    {
        return RestrictedOutcome::Http(AppErr::authorization_unavailable().into_response());
    }

    let Some(&index) = runtime.by_name.get(name) else {
        return RestrictedOutcome::ToolError(AppErr::not_found());
    };
    let entry = &runtime.entries[index];

    if !has_exact_scope(&identity, &entry.product_scope) {
        return RestrictedOutcome::ToolError(AppErr::forbidden());
    }

    let scoped_ctx = match build_scoped_context(&outer_ctx, &identity, entry, deadline) {
        Ok(ctx) => ctx,
        Err(error) => return RestrictedOutcome::ToolError(error),
    };

    if let Err(error) =
        check_cedar_read(&scoped_ctx, &identity.principal, &entry.cedar_action).await
    {
        if is_dependency_or_auth_http_error(&error) {
            return RestrictedOutcome::Http(error.into_response());
        }
        return RestrictedOutcome::ToolError(error);
    }

    match (entry.invoke)(scoped_ctx, arguments).await {
        Ok(value) => RestrictedOutcome::Success(tool_success(value)),
        Err(error) => RestrictedOutcome::ToolError(error),
    }
}

async fn check_restricted_entry(
    entry: &super::RestrictedQueryEntry,
    scoped_ctx: AppCtx,
    principal: &kxed_core::auth::PrincipalUid,
) -> Result<Option<Value>, AppErr> {
    match check_cedar_read(&scoped_ctx, principal, &entry.cedar_action).await {
        Ok(()) => Ok(Some(json!({
            "name": entry.descriptor.name,
            "description": entry.descriptor.description.trim(),
            "inputSchema": entry.input_schema,
        }))),
        Err(error) if error.status() == StatusCode::FORBIDDEN => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_dependency_or_auth_http_error(error: &AppErr) -> bool {
    matches!(
        error.status(),
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::UNAUTHORIZED
    )
}

fn timeout_response(
    method: &str,
    id: Option<Value>,
    formatter: Option<&kxed_core::SharedErrorFormatter>,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> Response {
    let error = AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "MCP request exceeded single-request timeout budget",
    )
    .with_code("rpc_timeout");
    match (method, id) {
        ("tools/call", Some(id)) => jsonrpc_ok(
            id,
            tool_app_error_with(&error, formatter, Some(headers), Some(extensions)),
        ),
        _ => error.into_response(),
    }
}

fn bounded_jsonrpc_response(
    method: &str,
    id: Value,
    result: Value,
    max_bytes: usize,
    formatter: Option<&kxed_core::SharedErrorFormatter>,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> Response {
    let envelope = json!({ "jsonrpc": "2.0", "id": id.clone(), "result": result });
    let bytes = match serde_json::to_vec(&envelope) {
        Ok(bytes) if bytes.len() <= max_bytes => bytes,
        _ => {
            let error = AppErr::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "MCP response exceeded max_response_bytes budget",
            )
            .with_code("rpc_too_large");
            return if method == "tools/call" {
                jsonrpc_ok(
                    id,
                    tool_app_error_with(&error, formatter, Some(headers), Some(extensions)),
                )
            } else {
                error.into_response()
            };
        }
    };
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

fn jsonrpc_ok(id: Value, result: Value) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn jsonrpc_error(id: Value, code: i64, message: &'static str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
    .into_response()
}

async fn authenticate_pat(
    runtime: &RestrictedMcpRuntime,
    outer_ctx: &AppCtx,
    headers: &HeaderMap,
    method: &str,
    tool_name: Option<&str>,
) -> Result<RestrictedMcpIdentity, RestrictedMcpAuthError> {
    let Some(token) = extract_bearer_token(headers) else {
        return Err(RestrictedMcpAuthError::Unauthenticated);
    };
    let request_id = outer_ctx
        .request_context()
        .map(|request| request.request_id().to_owned())
        .unwrap_or_else(|| "mcp".to_owned());
    let auth_request = RestrictedMcpRequest {
        method: method.to_owned(),
        tool_name: tool_name.map(str::to_owned),
        request_id,
        client_ip: outer_ctx.client_ip(),
    };
    runtime
        .authenticator
        .authenticate(outer_ctx, token, &auth_request)
        .await
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("Bearer")
                .then_some(token.trim())
        })
        .filter(|token| !token.is_empty())
}

fn auth_error_response(error: RestrictedMcpAuthError) -> Response {
    match error {
        RestrictedMcpAuthError::Unauthenticated => AppErr::unauthorized().into_response(),
        RestrictedMcpAuthError::Forbidden => AppErr::forbidden().into_response(),
        RestrictedMcpAuthError::Unavailable => AppErr::authentication_unavailable().into_response(),
    }
}
