//! 自助账户中心标准路由：档案与偏好、改密/重置密码、身份绑解绑与设主、会话管理、注销与隐私导出。

use super::dto::{
    no_store_json, BindIdentityDto, ChangePasswordDto, DeleteAccountDto, MeResponse,
    ResetPasswordDto, SetPrimaryIdentityDto, UnbindIdentityDto, UpdateProfileDto,
};
use super::IdentityRoutesState;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::factors::OtpPurpose;
use crate::identity::middleware::{
    format_clear_session_cookie, identity_error_response, CurrentIdentity,
};
use crate::identity::model::IdentityStatus;
use crate::identity::normalize::normalize_identifier;
use crate::identity::types::{BindIdentityRequest, DeleteAccountRequest};
use axum::extract::Path;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use kxed_core::SecretString;
use serde_json::json;

pub(super) async fn me(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    match state.handle.account_summary(current.user.id).await {
        Ok(summary) => no_store_json(
            StatusCode::OK,
            MeResponse {
                user: summary.user.to_view(),
                identities: summary
                    .identities
                    .iter()
                    .map(|row| row.to_view(false))
                    .collect(),
                has_password: summary.has_password,
                is_must_rotate_password: summary.is_must_rotate_password,
                totp_enabled: summary.totp_enabled,
                passkey_count: summary.passkey_count,
                withdrawal_pin_enabled: summary.withdrawal_pin_enabled,
            },
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn update_profile(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<UpdateProfileDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let locale = req.preferred_locale.as_ref().map(|opt| opt.as_deref());
    let timezone = req.timezone.as_ref().map(|opt| opt.as_deref());
    match state
        .handle
        .update_preferences(current.user.id, locale, timezone, &actor)
        .await
    {
        Ok(user) => no_store_json(StatusCode::OK, json!({ "user": user.to_view() })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn change_password(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<ChangePasswordDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let cur = SecretString::from(req.current_password);
    let next = SecretString::from(req.new_password);
    let keep = req.keep_current_session.then_some(current.session.id);
    match state
        .handle
        .change_password(current.user.id, Some(&cur), &next, keep, false, &actor)
        .await
    {
        Ok(user) => no_store_json(
            StatusCode::OK,
            json!({ "changed": true, "user": user.to_view() }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn reset_password(
    Extension(state): Extension<IdentityRoutesState>,
    Json(req): Json<ResetPasswordDto>,
) -> Response {
    let Some(rule) = state
        .handle
        .policy()
        .rule_for_realm(&state.realm_id, &req.identity_type)
        .filter(|r| r.enabled)
    else {
        return identity_error_response(IdentityError::FeatureDisabled(
            req.identity_type.as_db_str(),
        ));
    };
    let norm = match normalize_identifier(&req.identity_type, &req.identifier) {
        Ok(n) => n,
        Err(err) => return identity_error_response(err),
    };
    let scope_key = rule
        .scope
        .resolve(&state.realm_id, req.scope_override.as_deref());
    let target = format!("{scope_key}|{}|{}", req.identity_type.as_db_str(), norm.key);
    if let Err(err) = state
        .handle
        .otp
        .verify_and_consume(OtpPurpose::ResetPassword, &target, &req.otp_code)
        .await
    {
        return identity_error_response(err);
    }
    let found = match state
        .handle
        .store()
        .find_identity_by_key(&scope_key, &req.identity_type, &norm.key)
        .await
    {
        Ok(row) => row,
        Err(err) => return identity_error_response(err),
    };
    let Some(identity) = found.filter(|r| r.status == IdentityStatus::Active) else {
        return identity_error_response(IdentityError::NotFound("account not found".to_owned()));
    };
    let new_pwd = SecretString::from(req.new_password);
    let actor = AuditActorStamp::new(Some(identity.user_id), Some("end_user"));
    match state
        .handle
        .change_password(identity.user_id, None, &new_pwd, None, false, &actor)
        .await
    {
        Ok(_) => no_store_json(StatusCode::OK, json!({ "reset": true })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn bind_identity(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<BindIdentityDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let result = state
        .handle
        .bind_identity(BindIdentityRequest {
            user_id: current.user.id,
            identity_type: req.identity_type,
            identifier: req.identifier,
            scope_override: req.scope_override,
            verified: true,
            verified_source: req.verified_source.or_else(|| Some("api".to_owned())),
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

pub(super) async fn unbind_identity(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<UnbindIdentityDto>,
) -> Response {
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

pub(super) async fn set_primary_identity(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<SetPrimaryIdentityDto>,
) -> Response {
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

pub(super) async fn list_sessions(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    let now = UtcTimestamp::now();
    match state
        .handle
        .store()
        .list_active_sessions_by_user(current.user.id, now)
        .await
    {
        Ok(rows) => {
            let views: Vec<_> = rows
                .iter()
                .map(|s| s.to_view(Some(current.session.id)))
                .collect();
            no_store_json(StatusCode::OK, json!({ "sessions": views }))
        }
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn revoke_session(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Path(raw_id): Path<String>,
) -> Response {
    let session_id = match parse_snowflake_id("id", &raw_id) {
        Ok(val) => val,
        Err(err) => return identity_error_response(err),
    };
    let found = match state.handle.store().find_session_by_id(session_id).await {
        Ok(val) => val,
        Err(err) => return identity_error_response(err),
    };
    let Some(target) = found.filter(|s| s.user_id == current.user.id) else {
        return identity_error_response(IdentityError::NotFound("session not found".to_owned()));
    };
    match state
        .handle
        .logout_session(target.id, current.user.id, &current.user.realm_id)
        .await
    {
        Ok(revoked) => no_store_json(StatusCode::OK, json!({ "revoked": revoked })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn delete_account(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<DeleteAccountDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let result = state
        .handle
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: current.user.id,
            mode: req.mode,
            reason: req.reason.unwrap_or_else(|| "member_request".to_owned()),
            actor,
        })
        .await;
    match result {
        Ok(user) => {
            let policy = state.handle.session_policy_for_realm(&state.realm_id);
            let mut resp = no_store_json(StatusCode::OK, json!({ "user": user.to_view() }));
            let clear = format_clear_session_cookie(&policy.web.cookie, &state.realm_id);
            if let Ok(val) = HeaderValue::from_str(&clear) {
                resp.headers_mut().append(SET_COOKIE, val);
            }
            resp
        }
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn export_account(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    match state.handle.export_user_snapshot(current.user.id).await {
        Ok(snapshot) => no_store_json(StatusCode::OK, snapshot),
        Err(err) => identity_error_response(err),
    }
}

pub(super) fn parse_snowflake_id(field: &str, raw: &str) -> Result<i64, IdentityError> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| IdentityError::invalid_input(field, "invalid snowflake id"))
}
