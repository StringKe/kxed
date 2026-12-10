//! 受限 MCP 协议执行：强制 PAT 认证、单请求隔离上下文、产品能力码到精确 Cedar Action 投影与预算控制。

use super::timeout::run_for;
use super::{
    RestrictedMcpAuthError, RestrictedMcpIdentity, RestrictedMcpRequest, RestrictedMcpRuntime,
    RestrictedQueryEntry,
};
use crate::rpc::mcp::protocol::{tool_app_error, tool_success, CallOutcome};
use axum::http::{header, Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::auth::{AuthContext, AuthzError, AuthzRequest, PrincipalUid};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext, RESERVED_ACTOR_TYPES};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) async fn handle_tools_list(
    runtime: &RestrictedMcpRuntime,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> CallOutcome {
    let Ok(outer_ctx) = AppCtx::from_extensions(extensions) else {
        return CallOutcome::JsonRpc(Err((-32603, "request context is missing")));
    };
    let identity = match authenticate_pat(runtime, &outer_ctx, headers, "tools/list", None).await {
        Ok(identity) => identity,
        Err(error) => return CallOutcome::Http(auth_error_response(error)),
    };

    let mut tools = Vec::new();
    for entry in &runtime.entries {
        if !has_exact_scope(&identity, &entry.product_scope) {
            continue;
        }
        let Ok(scoped_ctx) =
            build_scoped_context(&outer_ctx, &identity, entry, runtime.config.timeout())
        else {
            continue;
        };
        if check_cedar_read(&scoped_ctx, &identity.principal, &entry.cedar_action)
            .await
            .is_ok()
        {
            tools.push(json!({
                "name": entry.descriptor.name,
                "description": entry.descriptor.description.trim(),
                "inputSchema": entry.input_schema,
            }));
        }
    }
    CallOutcome::JsonRpc(Ok(json!({ "tools": tools })))
}

pub(crate) async fn handle_tools_call(
    runtime: &RestrictedMcpRuntime,
    headers: &HeaderMap,
    extensions: &Extensions,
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
    let Ok(outer_ctx) = AppCtx::from_extensions(extensions) else {
        return CallOutcome::JsonRpc(Err((-32603, "request context is missing")));
    };

    let identity =
        match authenticate_pat(runtime, &outer_ctx, headers, "tools/call", Some(name)).await {
            Ok(identity) => identity,
            Err(error) => return CallOutcome::Http(auth_error_response(error)),
        };

    let Some(&index) = runtime.by_name.get(name) else {
        return CallOutcome::JsonRpc(Ok(tool_app_error(&AppErr::not_found())));
    };
    let entry = &runtime.entries[index];

    if !has_exact_scope(&identity, &entry.product_scope) {
        return CallOutcome::JsonRpc(Ok(tool_app_error(&AppErr::forbidden())));
    }

    let scoped_ctx =
        match build_scoped_context(&outer_ctx, &identity, entry, runtime.config.timeout()) {
            Ok(ctx) => ctx,
            Err(error) => return CallOutcome::JsonRpc(Ok(tool_app_error(&error))),
        };

    if let Err(error) =
        check_cedar_read(&scoped_ctx, &identity.principal, &entry.cedar_action).await
    {
        return CallOutcome::JsonRpc(Ok(tool_app_error(&error)));
    }

    let timeout = runtime.config.timeout();
    let max_bytes = runtime.config.max_response_bytes();
    let invoke = (entry.invoke)(scoped_ctx, arguments);
    let output = match run_for(timeout, invoke).await {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return CallOutcome::JsonRpc(Ok(tool_app_error(&error))),
        Err(_) => {
            let error = AppErr::new(
                StatusCode::GATEWAY_TIMEOUT,
                "MCP query exceeded single-request timeout budget",
            )
            .with_code("rpc_timeout");
            return CallOutcome::JsonRpc(Ok(tool_app_error(&error)));
        }
    };

    let payload = tool_success(output);
    let encoded_len = serde_json::to_vec(&payload).map_or(usize::MAX, |bytes| bytes.len());
    if encoded_len > max_bytes {
        let error = AppErr::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "MCP response exceeded max_response_bytes budget",
        )
        .with_code("rpc_too_large");
        return CallOutcome::JsonRpc(Ok(tool_app_error(&error)));
    }
    CallOutcome::JsonRpc(Ok(payload))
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

fn has_exact_scope(identity: &RestrictedMcpIdentity, product_scope: &str) -> bool {
    !product_scope.is_empty() && product_scope != "*" && identity.scopes.contains(product_scope)
}

fn build_scoped_context(
    outer_ctx: &AppCtx,
    identity: &RestrictedMcpIdentity,
    entry: &RestrictedQueryEntry,
    timeout: Duration,
) -> Result<AppCtx, AppErr> {
    let request_id = outer_ctx
        .request_context()
        .map(|request| request.request_id().to_owned())
        .unwrap_or_else(|| "mcp".to_owned());
    let deadline = Instant::now() + timeout;
    let scoped_request =
        RequestContext::with_deadline(request_id.clone(), outer_ctx.app_state(), deadline);

    let core_identity = build_core_identity(identity, &entry.cedar_action)?;
    scoped_request
        .set_identity(Arc::new(core_identity))
        .map_err(|_| AppErr::forbidden())?;
    scoped_request
        .set_principal(identity.principal.clone())
        .map_err(|_| AppErr::forbidden())?;

    let mut auth_ctx = AuthContext::new()
        .with_restricted_token([entry.cedar_action.clone()])
        .with_auth_scheme("pat")
        .with_cookie_session(false)
        .with_request_id(request_id);
    if !identity.credential_id.is_empty() {
        auth_ctx = auth_ctx.with_credential_id(identity.credential_id.clone());
    }
    if let Some(tenant) = &identity.tenant {
        auth_ctx = auth_ctx.with_tenant(tenant.clone());
    }
    if let Some(client_ip) = outer_ctx.client_ip() {
        auth_ctx = auth_ctx.with_client_ip(client_ip);
    }
    for (key, value) in &identity.metadata {
        auth_ctx = auth_ctx.with_metadata(key.clone(), value.clone());
    }
    scoped_request
        .set_auth_context(auth_ctx)
        .map_err(|_| AppErr::forbidden())?;

    if scoped_request.authorizer().is_none() {
        if let Some(authorizer) = outer_ctx
            .request_context()
            .and_then(RequestContext::authorizer)
        {
            let _ = scoped_request.set_authorizer(authorizer);
        }
    }

    Ok(outer_ctx
        .rescoped(scoped_request, None)
        .with_deadline(deadline))
}

fn build_core_identity(
    identity: &RestrictedMcpIdentity,
    cedar_action: &str,
) -> Result<Identity, AppErr> {
    let guard = derive_guard_name(&identity.principal);
    let mut core_identity =
        Identity::new(guard, identity.principal.id(), "pat").map_err(|_| AppErr::forbidden())?;
    if let Some(tenant) = &identity.tenant {
        core_identity = core_identity
            .with_tenant(tenant.as_str())
            .map_err(|_| AppErr::forbidden())?;
    }
    if !identity.credential_id.is_empty() {
        core_identity = core_identity
            .with_credential_id(identity.credential_id.as_str())
            .map_err(|_| AppErr::forbidden())?;
    }
    core_identity = core_identity
        .with_abilities([cedar_action])
        .map_err(|_| AppErr::forbidden())?;
    Ok(core_identity)
}

fn derive_guard_name(principal: &PrincipalUid) -> GuardName {
    let tail = principal
        .entity_type()
        .rsplit("::")
        .next()
        .unwrap_or("mcp_pat");
    let mut normalized = String::with_capacity(tail.len().min(32));
    for ch in tail.chars() {
        if normalized.len() >= 32 {
            break;
        }
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '_' {
            normalized.push(lower);
        } else {
            normalized.push('_');
        }
    }
    if !RESERVED_ACTOR_TYPES.contains(&normalized.as_str()) {
        if let Ok(guard) = GuardName::new(normalized) {
            return guard;
        }
    }
    GuardName::new("mcp_pat").expect("static fallback guard name is valid")
}

async fn check_cedar_read(
    scoped_ctx: &AppCtx,
    principal: &PrincipalUid,
    cedar_action: &str,
) -> Result<(), AppErr> {
    let Some(authorizer) = scoped_ctx
        .request_context()
        .and_then(RequestContext::authorizer)
    else {
        return Err(AppErr::forbidden());
    };
    let auth_ctx = scoped_ctx.auth().auth_context();
    let request = AuthzRequest::new(principal.clone(), cedar_action).with_context(auth_ctx);
    match authorizer.authorize(&request).await {
        Ok(decision) if decision.is_allowed() => Ok(()),
        Ok(_) => Err(AppErr::forbidden()),
        Err(AuthzError::Unavailable(_)) => Err(AppErr::authorization_unavailable()),
        Err(_) => Err(AppErr::forbidden()),
    }
}
