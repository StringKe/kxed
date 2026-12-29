mod identities;

pub(super) use identities::{
    bind_identity, set_primary_identity, unbind_identity, verify_bind_otp,
};

use super::IdentityRoutesState;
use super::dto::{
    ChangePasswordDto, DeleteAccountDto, ExchangeTicketDto, IssueTicketDto, IssuedTicketResponse,
    MeResponse, ResetPasswordDto, UpdateProfileDto, issued_session_response, no_store_json,
};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::factors::OtpPurpose;
use crate::identity::middleware::{
    CurrentIdentity, format_clear_session_cookie, identity_error_response,
};
use crate::identity::model::{IdentityStatus, SessionKind, UserKind};
use crate::identity::normalize::normalize_identifier;
use crate::identity::types::{DeleteAccountRequest, IssueSessionOptions};
use kxed_core::http::extract::{Extension, Json, Path};
use kxed_core::http::header::SET_COOKIE;
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderValue, StatusCode};
use kxed_core::{ExposeSecret, SecretString};
use serde_json::json;

pub(super) async fn issue_session_ticket(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<IssueTicketDto>,
) -> Response {
    match state
        .handle
        .issue_session_ticket(&current.session, &req.audience)
    {
        Ok((raw, expires_at)) => no_store_json(
            StatusCode::CREATED,
            IssuedTicketResponse {
                ticket: raw.expose_secret().to_owned(),
                expires_at,
            },
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn exchange_session_ticket(
    Extension(state): Extension<IdentityRoutesState>,
    Json(req): Json<ExchangeTicketDto>,
) -> Response {
    let opts = IssueSessionOptions {
        session_kind: Some(req.session_kind.unwrap_or(SessionKind::Web)),
        device_id: req.device_id,
        device_name: req.device_name,
        ..IssueSessionOptions::default()
    };
    match state
        .handle
        .exchange_session_ticket(&req.ticket, &req.audience, opts)
        .await
    {
        Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::OK),
        Err(err) => identity_error_response(err),
    }
}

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
    // 未验证的标识可能是填错的或别人的，它的主人不能借此接管账号。
    let Some(identity) =
        found.filter(|r| r.status == IdentityStatus::Active && r.verified_at.is_some())
    else {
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
    // 游客通常没有确认手段，要能直接删号。
    let confirmed = if current.user.kind == UserKind::Guest {
        state
            .handle
            .require_recent_auth_if_confirmable(&current.session)
            .await
    } else {
        state
            .handle
            .require_recent_auth(current.session.id, &current.session.realm_id)
    };
    if let Err(err) = confirmed {
        return identity_error_response(err);
    }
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

pub(in crate::identity::routes) fn parse_snowflake_id(
    field: &str,
    raw: &str,
) -> Result<i64, IdentityError> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| IdentityError::invalid_input(field, "invalid snowflake id"))
}
