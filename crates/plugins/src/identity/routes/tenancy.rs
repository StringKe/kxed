//! 多租户扩展路由（可选挂载）：租户列举、切换当前会话租户、签发一次性邀请与接受邀请。

use super::IdentityRoutesState;
use super::dto::{AcceptInvitationDto, CreateInvitationDto, SwitchTenantDto, no_store_json};
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::middleware::{CurrentIdentity, identity_error_response};
use kxed_core::ExposeSecret;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::{Extension, Json, Path};
use kxed_core::http::response::Response;
use serde_json::json;
use std::time::Duration;

const DEFAULT_INVITATION_TTL_SECS: u64 = 7 * 86_400;

pub(super) async fn list_tenants(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    let Some(ref tenancy) = state.tenancy else {
        return identity_error_response(IdentityError::FeatureDisabled("tenancy".to_owned()));
    };
    match tenancy.user_tenants(current.user.id).await {
        Ok(tenants) => no_store_json(
            StatusCode::OK,
            json!({
                "tenants": tenants,
                "current_tenant_id": current.session.tenant_id,
            }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn switch_tenant(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<SwitchTenantDto>,
) -> Response {
    let Some(ref tenancy) = state.tenancy else {
        return identity_error_response(IdentityError::FeatureDisabled("tenancy".to_owned()));
    };
    match tenancy
        .switch_tenant(current.session.id, current.user.id, &req.tenant_id)
        .await
    {
        Ok(()) => no_store_json(
            StatusCode::OK,
            json!({
                "switched": true,
                "tenant_id": req.tenant_id,
            }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn create_invitation(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Path(tenant_id): Path<String>,
    Json(req): Json<CreateInvitationDto>,
) -> Response {
    let Some(ref tenancy) = state.tenancy else {
        return identity_error_response(IdentityError::FeatureDisabled("tenancy".to_owned()));
    };
    let role = match tenancy.find_role(&tenant_id, current.user.id).await {
        Ok(val) => val,
        Err(err) => return identity_error_response(err),
    };
    let is_manager = role.as_deref().is_some_and(|r| {
        state
            .handle
            .policy()
            .protected_manager_roles
            .iter()
            .any(|allowed| allowed == r)
    });
    if !is_manager {
        return identity_error_response(IdentityError::Forbidden(
            "only tenant managers can issue invitations".to_owned(),
        ));
    }
    let ttl = Duration::from_secs(req.ttl_secs.unwrap_or(DEFAULT_INVITATION_TTL_SECS).max(60));
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match tenancy
        .create_invitation(
            &tenant_id,
            req.identity_type,
            &req.identifier,
            &req.role,
            ttl,
            &actor,
        )
        .await
    {
        Ok(issued) => no_store_json(
            StatusCode::CREATED,
            json!({
                "invitation_id": issued.invitation.id.to_string(),
                "tenant_id": issued.invitation.tenant_id,
                "role": issued.invitation.role,
                "token": issued.raw_token.expose_secret(),
                "expires_at": issued.invitation.expires_at,
            }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn accept_invitation(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<AcceptInvitationDto>,
) -> Response {
    let Some(ref tenancy) = state.tenancy else {
        return identity_error_response(IdentityError::FeatureDisabled("tenancy".to_owned()));
    };
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match tenancy
        .accept_invitation(&req.token, current.user.id, &actor)
        .await
    {
        Ok(inv) => no_store_json(
            StatusCode::OK,
            json!({
                "accepted": true,
                "tenant_id": inv.tenant_id,
                "role": inv.role,
            }),
        ),
        Err(err) => identity_error_response(err),
    }
}
