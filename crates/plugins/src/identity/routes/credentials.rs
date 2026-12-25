//! 凭据管理标准路由：TOTP、恢复码、个人/服务 API Key、提现 PIN 与近期安全复验。

use super::IdentityRoutesState;
use super::account::parse_snowflake_id;
use super::dto::{
    CreateApiKeyDto, IssuedApiKeyResponse, PinDto, RecentAuthConfirmDto, TotpBeginDto,
    TotpBeginResponse, TotpCodeDto, TotpDisableDto, no_store_json,
};
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::middleware::{CurrentIdentity, identity_error_response};
use crate::identity::model::{CredentialStatus, CredentialType};
use crate::identity::types::IssueApiKeyRequest;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::{Extension, Json, Path};
use kxed_core::http::response::Response;
use kxed_core::{ExposeSecret, SecretString};
use serde_json::json;
use std::time::Duration;

pub(super) async fn totp_begin(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    body: Option<Json<TotpBeginDto>>,
) -> Response {
    let label = body
        .and_then(|Json(d)| d.account_label)
        .unwrap_or_else(|| current.user.public_id.clone());
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match state
        .handle
        .begin_totp_enrollment(current.user.id, &label, &actor)
        .await
    {
        Ok(out) => no_store_json(
            StatusCode::OK,
            TotpBeginResponse {
                credential_id: out.credential_id,
                secret_base32: out.secret_base32.expose_secret().to_owned(),
                otpauth_uri: out.otpauth_uri,
                recovery_codes: out.recovery_codes,
                expires_at: out.expires_at,
            },
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn totp_confirm(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<TotpCodeDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match state
        .handle
        .confirm_totp_enrollment(current.user.id, &req.code, &actor)
        .await
    {
        Ok(()) => no_store_json(StatusCode::OK, json!({ "totp_enabled": true })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn totp_disable(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<TotpDisableDto>,
) -> Response {
    if let Err(err) = state
        .handle
        .verify_totp_or_recovery_for_user(current.user.id, &req.code)
        .await
    {
        return identity_error_response(err);
    }
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let keep = req.keep_current_session.then_some(current.session.id);
    match state.handle.reset_totp(current.user.id, keep, &actor).await {
        Ok(()) => no_store_json(StatusCode::OK, json!({ "totp_enabled": false })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn totp_recovery_codes(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<TotpCodeDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match state
        .handle
        .regenerate_recovery_codes(current.user.id, &req.code, &actor)
        .await
    {
        Ok(codes) => no_store_json(StatusCode::OK, json!({ "recovery_codes": codes })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn list_api_keys(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    match state
        .handle
        .store()
        .list_credentials_by_user(
            current.user.id,
            Some(CredentialType::ApiKey),
            Some(CredentialStatus::Active),
        )
        .await
    {
        Ok(rows) => {
            let views: Vec<_> = rows.iter().map(|c| c.to_view()).collect();
            no_store_json(StatusCode::OK, json!({ "api_keys": views }))
        }
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn create_api_key(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<CreateApiKeyDto>,
) -> Response {
    let days = req
        .ttl_days
        .unwrap_or(state.handle.policy().credentials.api_key.max_ttl_days);
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let result = state
        .handle
        .issue_api_key(IssueApiKeyRequest {
            user_id: current.user.id,
            label: req.label,
            abilities: req.abilities,
            tenant_id: req.tenant_id.or_else(|| current.session.tenant_id.clone()),
            ttl: Duration::from_secs(days.saturating_mul(86_400)),
            allowed_cidrs: req.allowed_cidrs,
            rate_limit_per_min: req.rate_limit_per_min,
            on_behalf_of_allowed: req.on_behalf_of_allowed,
            actor,
        })
        .await;
    match result {
        Ok(issued) => no_store_json(
            StatusCode::CREATED,
            IssuedApiKeyResponse {
                api_key: issued.raw_token.expose_secret().to_owned(),
                credential: issued.credential.to_view(),
            },
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn delete_api_key(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Path(raw_id): Path<String>,
) -> Response {
    let cred_id = match parse_snowflake_id("id", &raw_id) {
        Ok(v) => v,
        Err(err) => return identity_error_response(err),
    };
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match state
        .handle
        .revoke_api_key(current.user.id, cred_id, &actor)
        .await
    {
        Ok(true) => no_store_json(StatusCode::OK, json!({ "revoked": true })),
        Ok(false) => {
            identity_error_response(IdentityError::NotFound("api key not found".to_owned()))
        }
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn pin_set(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<PinDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let pin = SecretString::from(req.pin);
    match state
        .handle
        .set_withdrawal_pin(current.user.id, &pin, &actor)
        .await
    {
        Ok(()) => no_store_json(StatusCode::OK, json!({ "pin_set": true })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn pin_verify(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<PinDto>,
) -> Response {
    let pin = SecretString::from(req.pin);
    match state
        .handle
        .verify_withdrawal_pin(current.user.id, &pin)
        .await
    {
        Ok(true) => no_store_json(StatusCode::OK, json!({ "verified": true })),
        Ok(false) => identity_error_response(IdentityError::Unauthenticated(
            "invalid withdrawal pin".to_owned(),
        )),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn confirm_recent_auth(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<RecentAuthConfirmDto>,
) -> Response {
    if let Some(ref raw_pwd) = req.password {
        let existing = match state
            .handle
            .store()
            .list_credentials_by_user(
                current.user.id,
                Some(CredentialType::Password),
                Some(CredentialStatus::Active),
            )
            .await
        {
            Ok(list) => list,
            Err(err) => return identity_error_response(err),
        };
        let pwd = SecretString::from(raw_pwd.clone());
        let ok = match state.handle.password.verify_password_or_dummy(
            &pwd,
            existing.first().and_then(|c| c.secret_hash.as_deref()),
        ) {
            Ok(v) => v.matched,
            Err(err) => return identity_error_response(err),
        };
        if !ok {
            return identity_error_response(IdentityError::Unauthenticated(
                "invalid password".to_owned(),
            ));
        }
    } else if let Some(ref code) = req.totp_code {
        if let Err(err) = state
            .handle
            .verify_totp_or_recovery_for_user(current.user.id, code)
            .await
        {
            return identity_error_response(err);
        }
    } else {
        return identity_error_response(IdentityError::invalid_input(
            "password",
            "password or totp_code is required",
        ));
    }
    state.handle.mark_recent_auth(current.session.id);
    no_store_json(StatusCode::OK, json!({ "confirmed": true }))
}
