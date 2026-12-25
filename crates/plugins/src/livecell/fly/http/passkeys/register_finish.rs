use super::{
    PendingPasskeyRegistration, json_error, now_unix, require_register_viewer, verify_json_csrf,
};
use crate::auth::{PasskeyCredential, PasskeyStoreError, is_valid_passkey_name};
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
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use webauthn_rs::prelude::RegisterPublicKeyCredential;

#[derive(Deserialize)]
struct FinishRegisterBody {
    csrf: Option<String>,
    name: Option<String>,
    credential: RegisterPublicKeyCredential,
}

#[derive(Serialize)]
struct RegisterFinishResponse {
    ok: bool,
    id: String,
    name: String,
    redirect: String,
    message: String,
}

/// `POST {base}/passkeys/register/finish`：完成注册验签并落库 `PasskeyStore`。
pub(in crate::livecell::fly::http) async fn register_finish(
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
    let parsed: FinishRegisterBody = match serde_json::from_slice(&body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                words.t("fly-passkeys-invalid-request"),
            );
        }
    };
    if let Some(resp) = verify_json_csrf(&session, &headers, parsed.csrf.as_deref(), &words).await {
        return resp;
    }
    let (_, subject) = match require_register_viewer(&accounts, &session, &headers, &words).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let pending = match session
        .remove::<PendingPasskeyRegistration>(session::PASSKEY_REG_KEY)
        .await
    {
        Ok(Some(pending)) => pending,
        Ok(None) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "challenge_missing",
                words.t("fly-passkeys-challenge-expired"),
            );
        }
        Err(_) => {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                words.error(AccountError::Unavailable),
            );
        }
    };
    let _ = session.save().await;
    if pending.subject != subject || pending.expires_at <= now_unix() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "challenge_expired",
            words.t("fly-passkeys-challenge-expired"),
        );
    }
    let passkey = match runtime
        .webauthn
        .finish_passkey_registration(&parsed.credential, &pending.state)
    {
        Ok(passkey) => passkey,
        Err(err) => {
            tracing::warn!(target: "kxed::livecell::auth", error = %err, subject, "passkey registration verification failed");
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "verification_failed",
                words.t("fly-passkeys-register-failed"),
            );
        }
    };
    let raw_name = parsed.name.as_deref().map(str::trim).unwrap_or("");
    let name = if raw_name.is_empty() {
        words.t("fly-passkeys-default-name")
    } else if is_valid_passkey_name(raw_name) {
        raw_name.to_owned()
    } else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_name",
            words.t("fly-passkeys-invalid-name"),
        );
    };
    let transports = extract_transports(&parsed.credential);
    let record = match PasskeyCredential::from_webauthn(
        &subject,
        name.clone(),
        &passkey,
        transports,
        now_unix(),
    ) {
        Ok(record) => record,
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "save_failed",
                words.t("fly-passkeys-register-failed"),
            );
        }
    };
    let record_id = record.id;
    match runtime.store.save(record).await {
        Ok(()) => {}
        Err(PasskeyStoreError::DuplicateCredential) => {
            return json_error(
                StatusCode::CONFLICT,
                "duplicate_credential",
                words.t("fly-passkeys-duplicate"),
            );
        }
        Err(_) => {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                words.error(AccountError::Unavailable),
            );
        }
    }
    let _ = session
        .insert(session::NOTICE_KEY, "fly-passkeys-added")
        .await;
    let _ = session.save().await;
    tracing::info!(
        target: "kxed::livecell::admin",
        subject = %subject,
        passkey_id = record_id,
        operation = "passkey_registered",
        "Fly account passkey registered"
    );
    protected(
        (
            StatusCode::OK,
            Json(RegisterFinishResponse {
                ok: true,
                id: record_id.to_string(),
                name,
                redirect: accounts.path("passkeys"),
                message: words.t("fly-passkeys-added"),
            }),
        )
            .into_response(),
    )
}

fn extract_transports(credential: &RegisterPublicKeyCredential) -> Vec<String> {
    let Some(transports) = credential.response.transports.as_ref() else {
        return Vec::new();
    };
    transports
        .iter()
        .filter_map(|transport| {
            serde_json::to_value(transport)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
        })
        .collect()
}
