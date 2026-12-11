//! 受限 MCP 单请求隔离上下文构造与 Cedar 只读裁决。

use super::{RestrictedMcpIdentity, RestrictedQueryEntry};
use kxed_core::auth::{AuthContext, AuthzError, AuthzRequest, PrincipalUid};
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext, RESERVED_ACTOR_TYPES};
use std::sync::Arc;
use std::time::Instant;

pub(super) fn has_exact_scope(identity: &RestrictedMcpIdentity, product_scope: &str) -> bool {
    !product_scope.is_empty() && product_scope != "*" && identity.scopes.contains(product_scope)
}

pub(super) fn build_scoped_context(
    outer_ctx: &AppCtx,
    identity: &RestrictedMcpIdentity,
    entry: &RestrictedQueryEntry,
    deadline: Instant,
) -> Result<AppCtx, AppErr> {
    let request_id = outer_ctx
        .request_context()
        .map(|request| request.request_id().to_owned())
        .unwrap_or_else(|| "mcp".to_owned());

    let core_identity = Arc::new(build_core_identity(identity, &entry.cedar_action)?);
    let mut auth_ctx = AuthContext::new()
        .with_restricted_token([entry.cedar_action.clone()])
        .with_auth_scheme("pat")
        .with_cookie_session(false)
        .with_request_id(request_id.clone());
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

    let scoped_request = match outer_ctx.request_context() {
        Some(parent) => parent.fork_with_override(
            outer_ctx.app_state(),
            Some(deadline),
            core_identity,
            identity.principal.clone(),
            auth_ctx,
        ),
        None => {
            let scoped = RequestContext::with_deadline(request_id, outer_ctx.app_state(), deadline);
            scoped
                .set_identity(core_identity)
                .map_err(|_| AppErr::forbidden())?;
            scoped
                .set_principal(identity.principal.clone())
                .map_err(|_| AppErr::forbidden())?;
            scoped
                .set_auth_context(auth_ctx)
                .map_err(|_| AppErr::forbidden())?;
            scoped
        }
    };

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

pub(super) async fn check_cedar_read(
    scoped_ctx: &AppCtx,
    principal: &PrincipalUid,
    cedar_action: &str,
) -> Result<(), AppErr> {
    let Some(authorizer) = scoped_ctx
        .request_context()
        .and_then(RequestContext::authorizer)
    else {
        return Err(AppErr::authorization_unavailable());
    };
    let auth_ctx = scoped_ctx.auth().auth_context();
    let request = AuthzRequest::new(principal.clone(), cedar_action).with_context(auth_ctx);
    match authorizer.authorize(&request).await {
        Ok(decision) if decision.is_allowed() => Ok(()),
        Ok(_) | Err(AuthzError::Forbidden { .. }) => Err(AppErr::forbidden()),
        Err(AuthzError::Unauthenticated) => Err(AppErr::unauthorized()),
        Err(_) => Err(AppErr::authorization_unavailable()),
    }
}
