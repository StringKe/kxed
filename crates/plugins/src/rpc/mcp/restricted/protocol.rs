//! 受限 MCP 协议执行：强制 PAT 认证、单请求隔离上下文、产品能力码到精确 Cedar Action 投影与全入口统一预算控制。

use super::RestrictedMcpRuntime;
use super::context::{build_scoped_context, check_cedar_read, has_exact_scope};
use super::response::{
    auth_error_response, authenticate_pat, bounded_jsonrpc_response, emit_auth_denied,
    emit_identity_event, is_dependency_or_auth_http_error, jsonrpc_error, jsonrpc_ok,
    timeout_response,
};
use super::timeout::run_for;
use crate::rpc::mcp::events::{
    McpAuditOutcome, SharedMcpEventHook, tool_app_error_with, tool_success,
};
use crate::rpc::mcp::protocol::initialize;
use futures_util::stream::{self, StreamExt as _};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Extensions, HeaderMap, Response, StatusCode};
use kxed_core::{AppCtx, AppErr, RequestContext};
use serde_json::{Value, json};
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
    event_hook: Option<&SharedMcpEventHook>,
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
    let fmt_err = |error: &AppErr| {
        tool_app_error_with(error, formatter.as_ref(), Some(headers), Some(extensions))
    };
    let outcome = match run_for(
        timeout,
        dispatch(
            runtime, event_hook, headers, extensions, has_id, method, params, deadline,
        ),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(_) => return timeout_response(method, id, &fmt_err),
    };

    match outcome {
        RestrictedOutcome::Http(response) => response,
        RestrictedOutcome::Success(value) => match id {
            Some(id) => bounded_jsonrpc_response(method, id, value, max_bytes, &fmt_err),
            None => StatusCode::ACCEPTED.into_response(),
        },
        RestrictedOutcome::ToolError(error) => match id {
            Some(id) => jsonrpc_ok(id, fmt_err(&error)),
            None => StatusCode::ACCEPTED.into_response(),
        },
        RestrictedOutcome::ProtocolError(code, message) => match id {
            Some(id) => jsonrpc_error(id, code, message),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch(
    runtime: &RestrictedMcpRuntime,
    event_hook: Option<&SharedMcpEventHook>,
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
        "tools/list" => handle_tools_list(runtime, event_hook, headers, extensions, deadline).await,
        "tools/call" => {
            handle_tools_call(runtime, event_hook, headers, extensions, params, deadline).await
        }
        _ if !has_id => RestrictedOutcome::Http(StatusCode::ACCEPTED.into_response()),
        _ => RestrictedOutcome::ProtocolError(-32601, "method not found"),
    }
}

async fn handle_tools_list(
    runtime: &RestrictedMcpRuntime,
    event_hook: Option<&SharedMcpEventHook>,
    headers: &HeaderMap,
    extensions: &Extensions,
    deadline: Instant,
) -> RestrictedOutcome {
    let Ok(outer_ctx) = AppCtx::from_extensions(extensions) else {
        return RestrictedOutcome::ProtocolError(-32603, "request context is missing");
    };
    let req_id = outer_ctx
        .request_context()
        .map(|req| req.request_id().to_owned());
    let identity = match authenticate_pat(runtime, &outer_ctx, headers, "tools/list", None).await {
        Ok(identity) => identity,
        Err(error) => {
            emit_auth_denied(event_hook, "tools/list", None, req_id, &error);
            return RestrictedOutcome::Http(auth_error_response(error));
        }
    };
    if outer_ctx
        .request_context()
        .and_then(RequestContext::authorizer)
        .is_none()
    {
        let err = AppErr::authorization_unavailable();
        emit_identity_event(
            event_hook,
            "tools/list",
            None,
            &identity,
            req_id,
            McpAuditOutcome::Unavailable,
            err.code(),
        );
        return RestrictedOutcome::Http(err.into_response());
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
    emit_identity_event(
        event_hook,
        "tools/list",
        None,
        &identity,
        req_id,
        McpAuditOutcome::Allowed,
        None,
    );
    RestrictedOutcome::Success(json!({ "tools": tools }))
}

async fn handle_tools_call(
    runtime: &RestrictedMcpRuntime,
    event_hook: Option<&SharedMcpEventHook>,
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
    let req_id = outer_ctx
        .request_context()
        .map(|req| req.request_id().to_owned());

    let identity =
        match authenticate_pat(runtime, &outer_ctx, headers, "tools/call", Some(name)).await {
            Ok(identity) => identity,
            Err(error) => {
                emit_auth_denied(event_hook, "tools/call", Some(name), req_id, &error);
                return RestrictedOutcome::Http(auth_error_response(error));
            }
        };
    if outer_ctx
        .request_context()
        .and_then(RequestContext::authorizer)
        .is_none()
    {
        let err = AppErr::authorization_unavailable();
        emit_identity_event(
            event_hook,
            "tools/call",
            Some(name),
            &identity,
            req_id,
            McpAuditOutcome::Unavailable,
            err.code(),
        );
        return RestrictedOutcome::Http(err.into_response());
    }

    let Some(&index) = runtime.by_name.get(name) else {
        emit_identity_event(
            event_hook,
            "tools/call",
            Some(name),
            &identity,
            req_id,
            McpAuditOutcome::Error,
            Some("not_found"),
        );
        return RestrictedOutcome::ToolError(AppErr::not_found());
    };
    let entry = &runtime.entries[index];

    if !has_exact_scope(&identity, &entry.product_scope) {
        emit_identity_event(
            event_hook,
            "tools/call",
            Some(name),
            &identity,
            req_id,
            McpAuditOutcome::Forbidden,
            Some("insufficient_scope"),
        );
        return RestrictedOutcome::ToolError(AppErr::forbidden());
    }

    let scoped_ctx = match build_scoped_context(&outer_ctx, &identity, entry, deadline) {
        Ok(ctx) => ctx,
        Err(error) => {
            emit_identity_event(
                event_hook,
                "tools/call",
                Some(name),
                &identity,
                req_id,
                McpAuditOutcome::Forbidden,
                error.code(),
            );
            return RestrictedOutcome::ToolError(error);
        }
    };

    if let Err(error) =
        check_cedar_read(&scoped_ctx, &identity.principal, &entry.cedar_action).await
    {
        let kind = match error.status() {
            StatusCode::UNAUTHORIZED => McpAuditOutcome::Unauthenticated,
            StatusCode::SERVICE_UNAVAILABLE => McpAuditOutcome::Unavailable,
            _ => McpAuditOutcome::Forbidden,
        };
        emit_identity_event(
            event_hook,
            "tools/call",
            Some(name),
            &identity,
            req_id,
            kind,
            error.code(),
        );
        if is_dependency_or_auth_http_error(&error) {
            return RestrictedOutcome::Http(error.into_response());
        }
        return RestrictedOutcome::ToolError(error);
    }

    match (entry.invoke)(scoped_ctx, arguments).await {
        Ok(value) => {
            emit_identity_event(
                event_hook,
                "tools/call",
                Some(name),
                &identity,
                req_id,
                McpAuditOutcome::Allowed,
                None,
            );
            RestrictedOutcome::Success(tool_success(value))
        }
        Err(error) => {
            emit_identity_event(
                event_hook,
                "tools/call",
                Some(name),
                &identity,
                req_id,
                McpAuditOutcome::Error,
                error.code(),
            );
            RestrictedOutcome::ToolError(error)
        }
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
