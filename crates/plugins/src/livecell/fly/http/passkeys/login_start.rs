use super::{
    json_error, now_unix, verify_json_csrf, PendingPasskeyAuth, PASSKEY_CHALLENGE_TTL_SECS,
};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{protected, session};
use crate::livecell::fly::FlyAccounts;
use crate::session::Session;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_livecell::fly::account::AccountError;
use serde::Deserialize;
use std::sync::Arc;
use webauthn_rs::prelude::Passkey;

#[derive(Default, Deserialize)]
struct StartLoginBody {
    csrf: Option<String>,
    username: Option<String>,
}

/// `POST {base}/login/passkey/start`：发起 Passkey 登录（支持无用户名 discoverable / Conditional UI 与带用户名两种模式）。
pub(in crate::livecell::fly::http) async fn login_start(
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
    let parsed: StartLoginBody = if body.is_empty() {
        StartLoginBody::default()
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

    let username = parsed
        .username
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    // 带用户名时尝试查该用户已绑定的 passkeys；查不到或未绑定时静默降级到 discoverable 模式，避免泄露账户是否存在。
    if let Some(username) = username {
        if let Some((subject, passkeys)) =
            lookup_user_passkeys(&accounts, &runtime.store, username).await
        {
            if !passkeys.is_empty() {
                let (rcr, auth_state) = match runtime
                    .webauthn
                    .start_passkey_authentication(&passkeys)
                {
                    Ok(pair) => pair,
                    Err(err) => {
                        tracing::warn!(target: "kxed::livecell::auth", error = %err, "passkey auth start failed");
                        return json_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "passkey_start_failed",
                            words.t("fly-passkeys-login-failed"),
                        );
                    }
                };
                let pending = PendingPasskeyAuth::Known {
                    subject,
                    state: auth_state,
                    expires_at: now_unix() + PASSKEY_CHALLENGE_TTL_SECS,
                };
                if session
                    .insert(session::PASSKEY_AUTH_KEY, pending)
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
                return protected((StatusCode::OK, Json(rcr)).into_response());
            }
        }
    }

    let (rcr, auth_state) = match runtime.webauthn.start_discoverable_authentication() {
        Ok(pair) => pair,
        Err(err) => {
            tracing::warn!(target: "kxed::livecell::auth", error = %err, "discoverable passkey auth start failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "passkey_start_failed",
                words.t("fly-passkeys-login-failed"),
            );
        }
    };
    let pending = PendingPasskeyAuth::Discoverable {
        state: auth_state,
        expires_at: now_unix() + PASSKEY_CHALLENGE_TTL_SECS,
    };
    if session
        .insert(session::PASSKEY_AUTH_KEY, pending)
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
    protected((StatusCode::OK, Json(rcr)).into_response())
}

async fn lookup_user_passkeys(
    accounts: &FlyAccounts,
    store: &crate::auth::SharedPasskeyStore,
    username: &str,
) -> Option<(String, Vec<Passkey>)> {
    let service = accounts.service().ok()?;
    let admin = service.admin_ref()?;
    let user_id = admin.find_user_id(username).await.ok()??;
    let subject = user_id.to_string();
    let creds = store.list_by_subject(&subject).await.ok()?;
    let passkeys: Vec<Passkey> = creds
        .into_iter()
        .filter_map(|cred| cred.to_webauthn_passkey().ok())
        .collect();
    Some((subject, passkeys))
}
