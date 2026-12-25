use super::{PendingPasskeyAuth, json_error, now_unix, verify_json_csrf};
use crate::auth::user_uuid_for_subject;
use crate::livecell::fly::FlyAccounts;
use crate::livecell::fly::http::actions::{attach_cookie, landing};
use crate::livecell::fly::http::source::LoginSource;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{protected, session};
use crate::session::Session;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::Json;
use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountError, AccountPrincipal, account_id};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use webauthn_rs::prelude::PublicKeyCredential;

#[derive(Deserialize)]
struct FinishLoginBody {
    csrf: Option<String>,
    remember: Option<bool>,
    credential: PublicKeyCredential,
}

#[derive(Serialize)]
struct LoginFinishResponse {
    ok: bool,
    redirect: String,
}

/// `POST {base}/login/passkey/finish`：完成 Passkey 登录验签并经 `FlyAccounts::establish` 签发会话与 SSO Cookie。
pub(in crate::livecell::fly::http) async fn login_finish(
    State(accounts): State<Arc<FlyAccounts>>,
    source: LoginSource,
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
    let parsed: FinishLoginBody = match serde_json::from_slice(&body) {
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
    let pending = match session
        .remove::<PendingPasskeyAuth>(session::PASSKEY_AUTH_KEY)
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
    if pending.expires_at() <= now_unix() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "challenge_expired",
            words.t("fly-passkeys-challenge-expired"),
        );
    }

    let (cred, mut passkey, auth_result) = match pending {
        PendingPasskeyAuth::Known { subject, state, .. } => {
            let cred_id = parsed.credential.raw_id.as_ref();
            let cred = match runtime.store.find_by_credential_id(cred_id).await {
                Ok(Some(cred)) if cred.subject == subject => cred,
                Ok(_) => {
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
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
            let passkey = match cred.to_webauthn_passkey() {
                Ok(pk) => pk,
                Err(_) => {
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
                    );
                }
            };
            let result = match runtime
                .webauthn
                .finish_passkey_authentication(&parsed.credential, &state)
            {
                Ok(result) => result,
                Err(err) => {
                    tracing::warn!(target: "kxed::livecell::auth", error = %err, subject, "passkey login verification failed");
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
                    );
                }
            };
            (cred, passkey, result)
        }
        PendingPasskeyAuth::Discoverable { state, .. } => {
            let (user_unique_id, cred_id) = match runtime
                .webauthn
                .identify_discoverable_authentication(&parsed.credential)
            {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!(target: "kxed::livecell::auth", error = %err, "discoverable passkey identification failed");
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
                    );
                }
            };
            let cred = match runtime.store.find_by_credential_id(cred_id).await {
                Ok(Some(cred)) if user_uuid_for_subject(&cred.subject) == user_unique_id => cred,
                Ok(_) => {
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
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
            let passkey = match cred.to_webauthn_passkey() {
                Ok(pk) => pk,
                Err(_) => {
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
                    );
                }
            };
            let result = match runtime.webauthn.finish_discoverable_authentication_v2(
                &parsed.credential,
                state,
                &passkey,
            ) {
                Ok(result) => result,
                Err(err) => {
                    tracing::warn!(target: "kxed::livecell::auth", error = %err, subject = %cred.subject, "discoverable passkey verification failed");
                    return json_error(
                        StatusCode::UNAUTHORIZED,
                        "invalid_credentials",
                        words.t("fly-passkeys-login-failed"),
                    );
                }
            };
            (cred, passkey, result)
        }
    };

    passkey.update_credential(&auth_result);
    if let Ok(updated_json) = serde_json::to_string(&passkey) {
        let _ = runtime
            .store
            .touch_used(cred.id, auth_result.counter(), &updated_json, now_unix())
            .await;
    }

    let principal = match resolve_principal_for_subject(&accounts, &cred.subject).await {
        Ok(Some(principal)) => principal,
        Ok(None) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                words.error(AccountError::InvalidCredentials),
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

    let sso_next = session
        .get::<String>(session::SSO_NEXT_KEY)
        .await
        .ok()
        .flatten();
    let remember = parsed.remember.unwrap_or(false);
    if let Err(err) = accounts
        .establish_with_context(
            &session,
            principal,
            session::EstablishContext {
                amr: vec!["hwk".to_owned(), "passkey".to_owned()],
                remember,
                ip: source.ip,
                user_agent: source.user_agent,
                reauth_hint: false,
            },
        )
        .await
    {
        let (status, code) = match err {
            AccountError::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
            AccountError::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
            _ => (StatusCode::FORBIDDEN, "denied"),
        };
        return json_error(status, code, words.error(err));
    }
    let _ = session.remove_value(session::SSO_NEXT_KEY).await;

    let target = if let Some(target) = sso_next
        .as_deref()
        .and_then(|raw| landing::resolve_sso_next(&accounts, raw, &headers))
    {
        if landing::ensure_session_tenant(&accounts, &session, landing::url_path(&target))
            .await
            .is_err()
        {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                words.error(AccountError::Unavailable),
            );
        }
        target
    } else {
        let intended = match landing::take_intended(&accounts, &session).await {
            Ok(intended) => intended,
            Err(_) => {
                return json_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "unavailable",
                    words.error(AccountError::Unavailable),
                );
            }
        };
        match landing::landing(&accounts, &session, intended).await {
            Ok(target) => target,
            Err(_) => {
                return json_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "unavailable",
                    words.error(AccountError::Unavailable),
                );
            }
        }
    };

    let sso_cookie = accounts.issue_stateless_cookie(&session).await;
    let response = protected(
        (
            StatusCode::OK,
            Json(LoginFinishResponse {
                ok: true,
                redirect: target,
            }),
        )
            .into_response(),
    );
    attach_cookie(response, sso_cookie)
}

async fn resolve_principal_for_subject(
    accounts: &FlyAccounts,
    subject: &str,
) -> Result<Option<AccountPrincipal>, AccountError> {
    let service = accounts.service()?;
    if let Some(admin) = service.admin_ref() {
        let Some(user_id) = account_id(subject) else {
            return Ok(None);
        };
        let Some(security_stamp) = admin.find_security_stamp(user_id).await? else {
            return Ok(None);
        };
        return Ok(Some(AccountPrincipal {
            subject: subject.to_owned(),
            security_stamp,
        }));
    }
    // 无 AccountAdmin 的自定义 AccountService 场景：用 subject 构造 Viewer 验证账户是否仍存在。
    let viewer = Viewer::authenticated(subject.to_owned());
    match service.profile(&viewer).await {
        Ok(_) => Ok(Some(AccountPrincipal {
            subject: subject.to_owned(),
            security_stamp: "passkey".to_owned(),
        })),
        Err(
            AccountError::SignedOut | AccountError::NotFound | AccountError::InvalidCredentials,
        ) => Ok(None),
        Err(err) => Err(err),
    }
}
