//! 受限 MCP 的 JSON-RPC 响应封装、PAT 认证提取与脱敏事件发射辅助。

use super::{
    RestrictedMcpAuthError, RestrictedMcpIdentity, RestrictedMcpRequest, RestrictedMcpRuntime,
};
use crate::rpc::mcp::events::{McpAuditOutcome, McpEvent, SharedMcpEventHook, emit_mcp_event};
use kxed_core::http::extract::Json;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Body, HeaderMap, HeaderValue, Response, StatusCode, header};
use kxed_core::{AppCtx, AppErr};
use serde_json::{Value, json};

pub(super) fn is_dependency_or_auth_http_error(error: &AppErr) -> bool {
    matches!(
        error.status(),
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::UNAUTHORIZED
    )
}

pub(super) fn timeout_response(
    method: &str,
    id: Option<Value>,
    fmt_err: &impl Fn(&AppErr) -> Value,
) -> Response {
    let error = AppErr::new(
        StatusCode::GATEWAY_TIMEOUT,
        "MCP request exceeded single-request timeout budget",
    )
    .with_code("rpc_timeout");
    match (method, id) {
        ("tools/call", Some(id)) => jsonrpc_ok(id, fmt_err(&error)),
        _ => error.into_response(),
    }
}

pub(super) fn bounded_jsonrpc_response(
    method: &str,
    id: Value,
    result: Value,
    max_bytes: usize,
    fmt_err: &impl Fn(&AppErr) -> Value,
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
                jsonrpc_ok(id, fmt_err(&error))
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

pub(super) fn jsonrpc_ok(id: Value, result: Value) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

pub(super) fn jsonrpc_error(id: Value, code: i64, message: &'static str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
    .into_response()
}

pub(super) async fn authenticate_pat(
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

pub(super) fn auth_error_response(error: RestrictedMcpAuthError) -> Response {
    match error {
        RestrictedMcpAuthError::Unauthenticated => AppErr::unauthorized().into_response(),
        RestrictedMcpAuthError::Forbidden => AppErr::forbidden().into_response(),
        RestrictedMcpAuthError::Unavailable => AppErr::authentication_unavailable().into_response(),
    }
}

pub(super) fn emit_auth_denied(
    hook: Option<&SharedMcpEventHook>,
    method: &str,
    tool_name: Option<&str>,
    request_id: Option<String>,
    error: &RestrictedMcpAuthError,
) {
    let (outcome, code) = match error {
        RestrictedMcpAuthError::Unauthenticated => {
            (McpAuditOutcome::Unauthenticated, "unauthenticated")
        }
        RestrictedMcpAuthError::Forbidden => (McpAuditOutcome::Forbidden, "forbidden"),
        RestrictedMcpAuthError::Unavailable => {
            (McpAuditOutcome::Unavailable, "authentication_unavailable")
        }
    };
    emit_mcp_event(
        hook,
        McpEvent {
            mode: "restricted",
            method: method.to_owned(),
            tool_name: tool_name.map(str::to_owned),
            subject: None,
            tenant: None,
            credential_id: None,
            request_id,
            outcome,
            error_code: Some(code.to_owned()),
        },
    );
}

pub(super) fn emit_identity_event(
    hook: Option<&SharedMcpEventHook>,
    method: &str,
    tool_name: Option<&str>,
    identity: &RestrictedMcpIdentity,
    request_id: Option<String>,
    outcome: McpAuditOutcome,
    error_code: Option<&str>,
) {
    emit_mcp_event(
        hook,
        McpEvent {
            mode: "restricted",
            method: method.to_owned(),
            tool_name: tool_name.map(str::to_owned),
            subject: Some(identity.principal.to_string()),
            tenant: identity.tenant.clone(),
            credential_id: Some(identity.credential_id.clone()),
            request_id,
            outcome,
            error_code: error_code.map(str::to_owned),
        },
    );
}
