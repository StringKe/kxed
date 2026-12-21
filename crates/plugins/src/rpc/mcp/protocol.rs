//! Streamable HTTP 上的 JSON-RPC：`initialize`、`ping`、`tools/list` 与 `tools/call`，无会话模式。

use super::events::{
    attach_resource_metadata_header, classify_http_status, classify_tool_value, emit_call_event,
    outcome_of_app_err, tool_app_error_with, tool_failure, tool_structured, tool_success,
    McpAuditOutcome, SharedMcpEventHook,
};
use super::governance::{
    execute_tools, search_tools, GovernanceOutcome, EXECUTE_TOOLS_NAME, SEARCH_TOOLS_NAME,
};
use super::restricted;
use super::schema::{flat_tools, governance_tools};
use super::{McpGovernanceConfig, McpModeState, McpState};
use crate::rpc::http::{check_origin, is_json_content, resolve_bearer_credential};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::{AppCtx, AppErr, IdempotencyKeyHeader};
use kxed_runtime::procedure::{
    CallMeta, CallRequest, Capabilities, Origin, Session, WireOutput, CONFIRMATION_HEADER,
    TRANSPORT_UNSUPPORTED,
};
use serde_json::{json, Value};
use std::sync::Arc;

const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_BODY_BYTES: usize = 256 * 1024;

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
    if let Err(error) = check_origin(&parts.headers, &parts.uri, &parts.extensions, "MCP") {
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
    if let McpModeState::Restricted(runtime) = &state.mode {
        let mut resp = restricted::handle_request(
            runtime,
            state.event_hook.as_ref(),
            &parts.headers,
            &parts.extensions,
            id,
            method,
            message.get("params"),
        )
        .await;
        attach_resource_metadata_header(&mut resp, state.resource_metadata_url.as_deref());
        return resp;
    }
    let outcome = match method {
        "initialize" => Ok(initialize()),
        "ping" => Ok(json!({})),
        "tools/list" => match &state.mode {
            McpModeState::Flat => Ok(flat_tools()),
            McpModeState::Governance(config) => Ok(governance_tools(config)),
            McpModeState::Restricted(_) => unreachable!("handled above"),
        },
        "tools/call" => {
            let governance = match &state.mode {
                McpModeState::Flat => None,
                McpModeState::Governance(config) => Some(config),
                McpModeState::Restricted(_) => unreachable!("handled above"),
            };
            match call(
                governance,
                state.event_hook.as_ref(),
                &parts.headers,
                &parts.extensions,
                message.get("params"),
            )
            .await
            {
                CallOutcome::JsonRpc(result) => result,
                CallOutcome::Http(mut response) => {
                    attach_resource_metadata_header(
                        &mut response,
                        state.resource_metadata_url.as_deref(),
                    );
                    return response;
                }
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

pub(super) fn initialize() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "kxed", "version": env!("CARGO_PKG_VERSION") },
    })
}

pub(super) enum CallOutcome {
    JsonRpc(Result<Value, (i64, &'static str)>),
    Http(Response),
}

/// 未认证返回 HTTP 401，客户端版本过旧返回 HTTP 426；业务错误用 tool 结果，协议错误用 JSON-RPC error。
async fn call(
    governance: Option<&McpGovernanceConfig>,
    event_hook: Option<&SharedMcpEventHook>,
    headers: &HeaderMap,
    extensions: &axum::http::Extensions,
    params: Option<&Value>,
) -> CallOutcome {
    let mode_label = if governance.is_some() {
        "governance"
    } else {
        "flat"
    };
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
    let request_id = ctx.request_context().map(|req| req.request_id().to_owned());
    let client_ip = ctx.client_ip();
    let credential = match resolve_bearer_credential(&ctx, headers, "an MCP").await {
        Ok(credential) => credential,
        Err(error) => {
            emit_call_event(
                event_hook,
                mode_label,
                name,
                None,
                None,
                request_id,
                outcome_of_app_err(&error),
                error.code().map(str::to_owned),
            );
            if error.status() == StatusCode::UNAUTHORIZED {
                return CallOutcome::Http(error.into_response());
            }
            return CallOutcome::JsonRpc(Ok(tool_app_error_with(
                &error,
                ctx.app_state()
                    .get::<kxed_core::SharedErrorFormatter>()
                    .as_deref(),
                Some(headers),
                Some(extensions),
            )));
        }
    };
    let subject = credential
        .as_ref()
        .map(|c| c.subject.to_string())
        .or_else(|| ctx.identity().map(|id| id.subject().to_owned()));
    let tenant = credential
        .as_ref()
        .and_then(|c| c.tenant.as_deref().map(str::to_owned))
        .or_else(|| ctx.identity().and_then(|id| id.tenant().map(str::to_owned)));
    let formatter = ctx
        .app_state()
        .get::<kxed_core::SharedErrorFormatter>()
        .map(|f| (*f).clone());
    let session = match Session::open(
        ctx,
        Origin::Remote { client_ip },
        credential,
        Capabilities::MCP,
    ) {
        Ok(session) => session,
        Err(error) => {
            emit_call_event(
                event_hook,
                mode_label,
                name,
                subject,
                tenant,
                request_id,
                outcome_of_app_err(&error),
                error.code().map(str::to_owned),
            );
            return CallOutcome::JsonRpc(Ok(tool_app_error_with(
                &error,
                formatter.as_ref(),
                Some(headers),
                Some(extensions),
            )));
        }
    };
    let result = if let Some(config) = governance {
        call_governed(&session, config, headers, name, arguments).await
    } else {
        call_flat(
            &session,
            headers,
            extensions,
            formatter.as_ref(),
            name,
            arguments,
        )
        .await
    };
    let (outcome, error_code) = match &result {
        CallOutcome::Http(resp) => classify_http_status(resp.status()),
        CallOutcome::JsonRpc(Ok(value)) => classify_tool_value(value),
        CallOutcome::JsonRpc(Err(_)) => (McpAuditOutcome::Error, None),
    };
    emit_call_event(
        event_hook, mode_label, name, subject, tenant, request_id, outcome, error_code,
    );
    result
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
    extensions: &axum::http::Extensions,
    formatter: Option<&kxed_core::SharedErrorFormatter>,
    name: &str,
    arguments: Value,
) -> CallOutcome {
    let idempotency_key = match IdempotencyKeyHeader::client_key(headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => {
            return CallOutcome::JsonRpc(Ok(tool_app_error_with(
                &error,
                formatter,
                Some(headers),
                Some(extensions),
            )));
        }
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
        Ok(WireOutput::Stream(_)) => tool_app_error_with(
            &TRANSPORT_UNSUPPORTED
                .err("this procedure is a subscription; MCP exports value calls only"),
            formatter,
            Some(headers),
            Some(extensions),
        ),
        Err(error)
            if error.status() == StatusCode::UNAUTHORIZED
                || error.code() == Some("rpc_upgrade_required") =>
        {
            return CallOutcome::Http(error.into_response());
        }
        Err(error) => tool_app_error_with(&error, formatter, Some(headers), Some(extensions)),
    };
    CallOutcome::JsonRpc(Ok(outcome))
}
