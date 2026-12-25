use super::{
    PASSKEY_CHALLENGE_TTL_SECS, PendingPasskeyRegistration, json_error, now_unix,
    require_register_viewer, verify_json_csrf,
};
use crate::auth::{MAX_PASSKEYS_PER_SUBJECT, user_uuid_for_subject};
use crate::livecell::fly::FlyAccounts;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{protected, session};
use crate::session::Session;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::Json;
use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::fly::account::AccountError;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Default, Deserialize)]
struct StartRegisterBody {
    csrf: Option<String>,
}

/// `POST {base}/passkeys/register/start`：登录态发起 Passkey 注册。
pub(in crate::livecell::fly::http) async fn register_start(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(runtime) = accounts.passkey_runtime() else {
        return json_error(
            StatusCode::NOT_FOUND,
            "passkey_disabled",
            words.t("fly-passkeys-disabled"),
        );
    };
    let parsed: StartRegisterBody = if body.is_empty() {
        StartRegisterBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(_) => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    words.t("fly-passkeys-invalid-request"),
                );
            }
        }
    };
    if let Some(resp) = verify_json_csrf(&session, &headers, parsed.csrf.as_deref(), &words).await {
        return resp;
    }
    let (viewer, subject) =
        match require_register_viewer(&accounts, &session, &headers, &words).await {
            Ok(pair) => pair,
            Err(resp) => return *resp,
        };
    let existing = match runtime.store.list_by_subject(&subject).await {
        Ok(list) => list,
        Err(_) => {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                words.error(AccountError::Unavailable),
            );
        }
    };
    if existing.len() >= MAX_PASSKEYS_PER_SUBJECT {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "limit_reached",
            words.t("fly-passkeys-limit-reached"),
        );
    }
    let profile = match accounts.resolve_account_profile(&viewer).await {
        Ok(profile) => profile,
        Err(_) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                "signed_out",
                words.error(AccountError::SignedOut),
            );
        }
    };
    let exclude_ids: Vec<webauthn_rs::prelude::CredentialID> = existing
        .into_iter()
        .map(|cred| cred.credential_id)
        .collect();
    let user_uuid = user_uuid_for_subject(&subject);
    let user_name = profile.identifier();
    let display_name = if profile.display_name.trim().is_empty() {
        user_name
    } else {
        profile.display_name.as_str()
    };
    let (ccr, reg_state) = match runtime.webauthn.start_passkey_registration(
        user_uuid,
        user_name,
        display_name,
        (!exclude_ids.is_empty()).then_some(exclude_ids),
    ) {
        Ok(pair) => pair,
        Err(err) => {
            tracing::warn!(target: "kxed::livecell::auth", error = %err, "passkey registration start failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "passkey_start_failed",
                words.t("fly-passkeys-register-failed"),
            );
        }
    };
    let pending = PendingPasskeyRegistration {
        subject,
        state: reg_state,
        expires_at: now_unix() + PASSKEY_CHALLENGE_TTL_SECS,
    };
    if session
        .insert(session::PASSKEY_REG_KEY, pending)
        .await
        .is_err()
        || session.save().await.is_err()
    {
        return json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            words.error(AccountError::Unavailable),
        );
    }
    protected((StatusCode::OK, Json(ccr)).into_response())
}
