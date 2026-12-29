use super::parse_snowflake_id;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::factors::OtpPurpose;
use crate::identity::middleware::{CurrentIdentity, identity_error_response};
use crate::identity::model::{IdentityStatus, IdentityType};
use crate::identity::normalize::normalize_identifier;
use crate::identity::routes::IdentityRoutesState;
use crate::identity::routes::dto::{
    BindIdentityDto, SetPrimaryIdentityDto, UnbindIdentityDto, no_store_json,
};
use crate::identity::types::BindIdentityRequest;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::{Extension, Json};
use kxed_core::http::response::Response;
use serde_json::json;

pub(in crate::identity::routes) async fn verify_bind_otp(
    state: &IdentityRoutesState,
    realm_id: &str,
    identity_type: &IdentityType,
    identifier: &str,
    scope_override: Option<&str>,
    otp_code: Option<&str>,
) -> Result<(bool, Option<String>), IdentityError> {
    let Some(code) = otp_code.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok((false, None));
    };
    let rule = state
        .handle
        .policy()
        .rule_for_realm(realm_id, identity_type)
        .filter(|r| r.enabled)
        .ok_or_else(|| IdentityError::FeatureDisabled(identity_type.as_db_str()))?;
    let norm = normalize_identifier(identity_type, identifier)?;
    let scope_key = rule.scope.resolve(realm_id, scope_override);
    let target = format!("{scope_key}|{}|{}", identity_type.as_db_str(), norm.key);
    state
        .handle
        .otp
        .verify_and_consume(OtpPurpose::BindIdentity, &target, code)
        .await?;
    Ok((true, Some("otp".to_owned())))
}

pub(in crate::identity::routes) async fn bind_identity(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<BindIdentityDto>,
) -> Response {
    // 标识能用来登录和重置密码，改动之前先确认本人；放在核销验证码之前，被拒时不浪费验证码。
    if let Err(err) = state
        .handle
        .require_recent_auth_if_confirmable(&current.session)
        .await
    {
        return identity_error_response(err);
    }
    let (verified, verified_source) = match verify_bind_otp(
        &state,
        &current.user.realm_id,
        &req.identity_type,
        &req.identifier,
        req.scope_override.as_deref(),
        req.otp_code.as_deref(),
    )
    .await
    {
        Ok(pair) => pair,
        Err(err) => return identity_error_response(err),
    };
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let result = state
        .handle
        .bind_identity(BindIdentityRequest {
            user_id: current.user.id,
            identity_type: req.identity_type,
            identifier: req.identifier,
            scope_override: req.scope_override,
            verified,
            verified_source,
            set_primary: req.set_primary,
            actor,
        })
        .await;
    match result {
        Ok(row) => no_store_json(
            StatusCode::CREATED,
            json!({ "identity": row.to_view(false) }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(in crate::identity::routes) async fn unbind_identity(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<UnbindIdentityDto>,
) -> Response {
    if let Err(err) = state
        .handle
        .require_recent_auth_if_confirmable(&current.session)
        .await
    {
        return identity_error_response(err);
    }
    let id = match parse_snowflake_id("identity_id", &req.identity_id) {
        Ok(val) => val,
        Err(err) => return identity_error_response(err),
    };
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match state
        .handle
        .unbind_identity(current.user.id, id, &actor)
        .await
    {
        Ok(row) => no_store_json(StatusCode::OK, json!({ "identity": row.to_view(false) })),
        Err(err) => identity_error_response(err),
    }
}

pub(in crate::identity::routes) async fn set_primary_identity(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<SetPrimaryIdentityDto>,
) -> Response {
    if let Err(err) = state
        .handle
        .require_recent_auth_if_confirmable(&current.session)
        .await
    {
        return identity_error_response(err);
    }
    let target_id = match parse_snowflake_id("identity_id", &req.identity_id) {
        Ok(val) => val,
        Err(err) => return identity_error_response(err),
    };
    let active = match state
        .handle
        .store()
        .list_identities_by_user(current.user.id, Some(IdentityStatus::Active))
        .await
    {
        Ok(list) => list,
        Err(err) => return identity_error_response(err),
    };
    if !active.iter().any(|row| row.id == target_id) {
        return identity_error_response(IdentityError::NotFound(
            "active identity not found".to_owned(),
        ));
    }
    let now = UtcTimestamp::now();
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let mut chosen = None;
    for mut row in active {
        let should_be_primary = row.id == target_id;
        if row.is_primary != should_be_primary {
            row.is_primary = should_be_primary;
            row.updated_at = now;
            row.updated_by_id = actor.actor_id;
            row.updated_by_type = actor.actor_type.clone();
            match state.handle.store().update_identity(row).await {
                Ok(updated) => {
                    crate::auth::invalidate_turn_auth_caches();
                    if should_be_primary {
                        chosen = Some(updated);
                    }
                }
                Err(err) => return identity_error_response(err),
            }
        } else if should_be_primary {
            chosen = Some(row);
        }
    }
    no_store_json(
        StatusCode::OK,
        json!({ "identity": chosen.map(|r| r.to_view(false)) }),
    )
}
