//! Passkey、OTP 与 OAuth（含 HttpOnly Login CSRF Cookie 严格双向绑定）标准路由。

use super::IdentityRoutesState;
use super::account::parse_snowflake_id;
use super::dto::{
    OAuthCallbackDto, OAuthStartQuery, OtpSendDto, OtpVerifyDto, PasskeyLoginDto,
    PasskeyRegisterDto, issued_session_response, no_store_json,
};
use super::http::risk_from_headers;
use crate::identity::compat::AuditActorStamp;
use crate::identity::factors::{OAuthCallbackInput, OtpPurpose};
use crate::identity::middleware::{
    CurrentIdentity, extract_cookie_value, format_clear_login_csrf_cookie,
    format_login_csrf_cookie, identity_error_response,
};
use crate::identity::types::IssueSessionOptions;
use kxed_core::http::extract::{Extension, Json, Path, Query};
use kxed_core::http::header::SET_COOKIE;
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

pub(super) async fn passkey_register(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<PasskeyRegisterDto>,
) -> Response {
    // 两步都检查：匿名的登录发起也能拿到绑定本人的挑战，只查第一步会被它绕过。
    if let Err(err) = state
        .handle
        .require_recent_auth_if_confirmable(&current.session)
        .await
    {
        return identity_error_response(err);
    }
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    match req {
        PasskeyRegisterDto::Start { state_json } => {
            match state
                .handle
                .start_passkey_register(current.user.id, state_json)
                .await
            {
                Ok(out) => no_store_json(StatusCode::OK, out),
                Err(err) => identity_error_response(err),
            }
        }
        PasskeyRegisterDto::Finish(input) => {
            match state
                .handle
                .finish_passkey_register(current.user.id, input, &actor)
                .await
            {
                Ok(cred) => {
                    no_store_json(StatusCode::CREATED, json!({ "credential": cred.to_view() }))
                }
                Err(err) => identity_error_response(err),
            }
        }
    }
}

pub(super) async fn passkey_login(
    Extension(state): Extension<IdentityRoutesState>,
    Json(req): Json<PasskeyLoginDto>,
) -> Response {
    match req {
        PasskeyLoginDto::Start { user_id } => {
            let parsed = match user_id
                .as_deref()
                .map(|raw| parse_snowflake_id("user_id", raw))
                .transpose()
            {
                Ok(v) => v,
                Err(err) => return identity_error_response(err),
            };
            match state
                .handle
                .start_passkey_login(&state.realm_id, parsed)
                .await
            {
                Ok(out) => no_store_json(StatusCode::OK, out),
                Err(err) => identity_error_response(err),
            }
        }
        PasskeyLoginDto::Finish {
            input,
            session_kind,
            device_id,
        } => {
            let opts = IssueSessionOptions {
                session_kind,
                device_id,
                ..IssueSessionOptions::default()
            };
            match state
                .handle
                .finish_passkey_login(&state.realm_id, input, opts)
                .await
            {
                Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::OK),
                Err(err) => identity_error_response(err),
            }
        }
    }
}

pub(super) async fn otp_send(
    Extension(state): Extension<IdentityRoutesState>,
    headers: HeaderMap,
    Json(req): Json<OtpSendDto>,
) -> Response {
    let purpose = parse_otp_purpose(req.purpose.as_deref());
    let risk = risk_from_headers(&state.realm_id, &headers, req.captcha_token);
    match state
        .handle
        .send_otp(
            purpose,
            &state.realm_id,
            &req.identity_type,
            &req.identifier,
            req.scope_override.as_deref(),
            req.is_magic_link,
            &risk,
        )
        .await
    {
        Ok(res) => no_store_json(
            StatusCode::OK,
            json!({
                "sent": true,
                "expires_at": res.expires_at,
                "cooldown_until": res.cooldown_until,
            }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn otp_verify(
    Extension(state): Extension<IdentityRoutesState>,
    headers: HeaderMap,
    Json(req): Json<OtpVerifyDto>,
) -> Response {
    let risk = risk_from_headers(&state.realm_id, &headers, None);
    let opts = IssueSessionOptions {
        device_id: req.device_id,
        ..IssueSessionOptions::default()
    };
    match state
        .handle
        .login_or_register_with_otp(
            &state.realm_id,
            req.identity_type,
            &req.identifier,
            req.scope_override,
            &req.code,
            req.allow_auto_register,
            opts,
            risk,
        )
        .await
    {
        Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::OK),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn oauth_start(
    Extension(state): Extension<IdentityRoutesState>,
    Path(provider): Path<String>,
    Query(query): Query<OAuthStartQuery>,
) -> Response {
    let out = match state.handle.oauth_factor().begin_authorization(
        &provider,
        &state.realm_id,
        query.scope_override,
        query.redirect_uri,
    ) {
        Ok(v) => v,
        Err(err) => return identity_error_response(err),
    };
    let cookie_policy = state
        .handle
        .session_policy_for_realm(&state.realm_id)
        .web
        .cookie;
    let csrf_header = format_login_csrf_cookie(&out.csrf_cookie, &cookie_policy);
    let mut response = no_store_json(
        StatusCode::OK,
        json!({
            "provider": out.provider,
            "state": out.state,
            "nonce": out.nonce,
            "code_challenge": out.code_challenge,
            "code_challenge_method": "S256",
            "expires_at": out.expires_at,
        }),
    );
    if let Ok(val) = HeaderValue::from_str(&csrf_header) {
        response.headers_mut().append(SET_COOKIE, val);
    }
    response
}

pub(super) async fn oauth_callback(
    Extension(state): Extension<IdentityRoutesState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    Json(req): Json<OAuthCallbackDto>,
) -> Response {
    let csrf_name = format!("kxed_oauth_csrf_{}", state.realm_id);
    let csrf_value = extract_cookie_value(&headers, &csrf_name);
    let risk = risk_from_headers(&state.realm_id, &headers, None);
    let opts = IssueSessionOptions {
        device_id: req.device_id,
        ..IssueSessionOptions::default()
    };
    let result = state
        .handle
        .complete_oauth_login(
            &provider,
            OAuthCallbackInput {
                state: req.state,
                csrf_cookie_value: csrf_value,
                profile: req.profile,
            },
            opts,
            risk,
        )
        .await;
    let cookie_policy = state
        .handle
        .session_policy_for_realm(&state.realm_id)
        .web
        .cookie;
    let clear_csrf = format_clear_login_csrf_cookie(&csrf_name, &cookie_policy);
    let mut response = match result {
        Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::OK),
        Err(err) => identity_error_response(err),
    };
    if let Ok(val) = HeaderValue::from_str(&clear_csrf) {
        response.headers_mut().append(SET_COOKIE, val);
    }
    response
}

fn parse_otp_purpose(raw: Option<&str>) -> OtpPurpose {
    match raw.unwrap_or("login") {
        "register" => OtpPurpose::Register,
        "bind" | "bind_identity" => OtpPurpose::BindIdentity,
        "reset_password" => OtpPurpose::ResetPassword,
        "reopen" | "reopen_account" => OtpPurpose::ReopenAccount,
        "recent_auth" => OtpPurpose::RecentAuth,
        "magic_link" => OtpPurpose::MagicLink,
        _ => OtpPurpose::Login,
    }
}
