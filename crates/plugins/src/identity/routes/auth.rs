//! 认证入口标准路由：注册、登录、单端/全端登出、游客与转正、MFA、必做动作完成与 30s 跨源换票。

use super::dto::{
    issued_session_response, no_store_json, CompleteRequiredActionDto, ExchangeTicketDto,
    GuestCreateDto, GuestUpgradeDto, IssueTicketDto, IssuedTicketResponse, LoginChallengeResponse,
    LoginDto, MfaVerifyDto, RegisterDto,
};
use super::http::{header_str, risk_from_headers};
use super::IdentityRoutesState;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::middleware::{
    format_clear_session_cookie, identity_error_response, CurrentIdentity,
};
use crate::identity::model::{RequiredAction, SessionKind, UserKind};
use crate::identity::types::{
    IssueSessionOptions, LoginOutcome, PasswordLoginRequest, RegisterRequest,
};
use axum::http::header::{SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use kxed_core::{ExposeSecret, SecretString};
use serde_json::json;

pub(super) async fn register(
    Extension(state): Extension<IdentityRoutesState>,
    headers: HeaderMap,
    Json(req): Json<RegisterDto>,
) -> Response {
    let kind = match state
        .handle
        .policy()
        .realm_config(&state.realm_id)
        .default_kind
    {
        UserKind::Guest => UserKind::Member,
        other => other,
    };
    let body = RegisterRequest {
        realm_id: state.realm_id.clone(),
        kind,
        identity_type: req.identity_type,
        identifier: req.identifier,
        scope_override: req.scope_override,
        password: req.password.map(SecretString::from),
        display_name: req.display_name,
        preferred_locale: req.preferred_locale,
        timezone: req.timezone,
        verified: req.verified,
        verified_source: req.verified.then(|| "api".to_owned()),
        is_must_rotate_password: false,
        risk: risk_from_headers(&state.realm_id, &headers, req.captcha_token),
        actor: AuditActorStamp::system(),
    };
    match state.handle.register(body).await {
        Ok((user, id)) => no_store_json(
            StatusCode::CREATED,
            json!({ "user": user.to_view(), "identity": id.to_view(false) }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn login(
    Extension(state): Extension<IdentityRoutesState>,
    headers: HeaderMap,
    Json(req): Json<LoginDto>,
) -> Response {
    let login_req = PasswordLoginRequest {
        realm_id: state.realm_id.clone(),
        identity_type: req.identity_type,
        identifier: req.identifier,
        scope_override: req.scope_override,
        password: SecretString::from(req.password),
        session: IssueSessionOptions {
            session_kind: req.session_kind,
            device_id: req.device_id,
            device_name: req.device_name,
            tenant_id: req.tenant_id,
            client_ip: None,
            user_agent: header_str(&headers, USER_AGENT),
            amr: Vec::new(),
            impersonator_user_id: None,
        },
        risk: risk_from_headers(&state.realm_id, &headers, req.captcha_token),
    };
    match state.handle.login_with_password(login_req).await {
        Ok(LoginOutcome::Authenticated(s)) => {
            issued_session_response(&state.handle, &s, StatusCode::OK)
        }
        Ok(LoginOutcome::Challenge {
            challenge_token,
            user_id,
            required_actions,
        }) => no_store_json(
            StatusCode::OK,
            LoginChallengeResponse {
                status: "challenge_required",
                challenge_token,
                user_id,
                required_actions: required_actions.iter().map(RequiredAction::code).collect(),
            },
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn logout(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    if let Err(err) = state
        .handle
        .logout_session(current.session.id, current.user.id, &current.user.realm_id)
        .await
    {
        return identity_error_response(err);
    }
    clear_realm_cookie_response(&state, json!({ "logged_out": true }))
}

pub(super) async fn logout_all(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
) -> Response {
    let now = UtcTimestamp::now();
    match state
        .handle
        .store()
        .revoke_user_sessions(current.user.id, None, None, "logout_all", now)
        .await
    {
        Ok(revoked) => clear_realm_cookie_response(&state, json!({ "revoked_sessions": revoked })),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn create_guest(
    Extension(state): Extension<IdentityRoutesState>,
    headers: HeaderMap,
    body: Option<Json<GuestCreateDto>>,
) -> Response {
    let dto = body.map(|Json(v)| v);
    let risk = risk_from_headers(
        &state.realm_id,
        &headers,
        dto.as_ref().and_then(|d| d.captcha_token.clone()),
    );
    let locale = dto.as_ref().and_then(|d| d.preferred_locale.as_deref());
    match state
        .handle
        .create_guest_session(&state.realm_id, None, locale, &risk)
        .await
    {
        Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::CREATED),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn upgrade_guest(
    Extension(state): Extension<IdentityRoutesState>,
    current: CurrentIdentity,
    Json(req): Json<GuestUpgradeDto>,
) -> Response {
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let result = state
        .handle
        .upgrade_guest_in_place(
            current.user.id,
            req.identity_type,
            &req.identifier,
            req.scope_override.as_deref(),
            req.password.map(SecretString::from),
            req.verified_source.as_deref().unwrap_or("api"),
            &actor,
        )
        .await;
    match result {
        Ok((user, identity)) => no_store_json(
            StatusCode::OK,
            json!({ "user": user.to_view(), "identity": identity.to_view(false) }),
        ),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn mfa_verify(
    Extension(state): Extension<IdentityRoutesState>,
    Json(req): Json<MfaVerifyDto>,
) -> Response {
    match state
        .handle
        .complete_totp_challenge(&req.challenge_token, &req.code, None)
        .await
    {
        Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::OK),
        Err(err) => identity_error_response(err),
    }
}

pub(super) async fn complete_required_action(
    Extension(state): Extension<IdentityRoutesState>,
    Json(req): Json<CompleteRequiredActionDto>,
) -> Response {
    match finish_required_action(&state, req).await {
        Ok(issued) => issued_session_response(&state.handle, &issued, StatusCode::OK),
        Err(err) => identity_error_response(err),
    }
}

async fn finish_required_action(
    state: &IdentityRoutesState,
    req: CompleteRequiredActionDto,
) -> Result<crate::identity::types::IssuedSession, IdentityError> {
    let (payload, user) = state
        .handle
        .verify_challenge_token(&req.challenge_token)
        .await?;
    let mut amr = payload.amr.clone();
    let actor = AuditActorStamp::new(Some(user.id), Some("end_user"));
    if payload
        .required_actions
        .contains(&RequiredAction::RotatePassword)
    {
        let raw = req.new_password.ok_or_else(|| {
            IdentityError::invalid_input("new_password", "new_password is required")
        })?;
        let pwd = SecretString::from(raw);
        state
            .handle
            .change_password(user.id, None, &pwd, None, false, &actor)
            .await?;
    }
    if payload
        .required_actions
        .contains(&RequiredAction::VerifyTotp)
    {
        let code = req
            .totp_code
            .ok_or_else(|| IdentityError::invalid_input("totp_code", "totp_code is required"))?;
        state
            .handle
            .verify_totp_or_recovery_for_user(user.id, &code)
            .await?;
        if !amr.iter().any(|m| m == "totp") {
            amr.push("totp".to_owned());
        }
    }
    let fresh = state
        .handle
        .store()
        .find_user_by_id(user.id)
        .await?
        .ok_or(IdentityError::InvalidChallenge)?;
    state
        .handle
        .issue_session(
            &fresh,
            IssueSessionOptions {
                session_kind: Some(payload.session_kind),
                device_id: payload.device_id,
                device_name: payload.device_name,
                tenant_id: payload.tenant_id,
                client_ip: None,
                user_agent: None,
                amr,
                impersonator_user_id: None,
            },
        )
        .await
}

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

pub(super) async fn current_session(current: CurrentIdentity) -> Response {
    no_store_json(
        StatusCode::OK,
        json!({
            "user": current.user.to_view(),
            "session": current.session.to_view(Some(current.session.id)),
        }),
    )
}

fn clear_realm_cookie_response(state: &IdentityRoutesState, body: serde_json::Value) -> Response {
    let policy = state.handle.session_policy_for_realm(&state.realm_id);
    let mut response = no_store_json(StatusCode::OK, body);
    let clear = format_clear_session_cookie(&policy.web.cookie, &state.realm_id);
    if let Ok(val) = HeaderValue::from_str(&clear) {
        response.headers_mut().append(SET_COOKIE, val);
    }
    response
}
