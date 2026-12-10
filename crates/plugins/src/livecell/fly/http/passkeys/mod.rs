//! Passkey（WebAuthn / FIDO2）HTTP 端点与账户中心管理页：
//! - `GET  {base}/passkeys`：账户中心通行密钥管理页
//! - `POST {base}/passkeys/register/start`：登录态发起注册，返回 `CreationChallengeResponse` JSON
//! - `POST {base}/passkeys/register/finish`：登录态完成注册验签并落库 `PasskeyStore`
//! - `POST {base}/passkeys/delete`：登录态删除当前用户的指定通行密钥（校验 CSRF 与归属）
//! - `POST {base}/login/passkey/start`：发起无用户名（Discoverable / Conditional UI）或带用户名登录
//! - `POST {base}/login/passkey/finish`：完成登录验签、更新计数器、经 `FlyAccounts::establish` 签发会话与 SSO Cookie

pub(super) mod render;

use super::actions::{attach_cookie, landing};
use super::pages::{render_workspace_with_csrf, sign_in_again};
use super::source::LoginSource;
use super::words::Words;
use super::{authenticated_with_headers, forms, protected, session, Failure};
use crate::auth::{
    is_valid_passkey_name, user_uuid_for_subject, PasskeyCredential, PasskeyStoreError,
    MAX_PASSKEYS_PER_SUBJECT,
};
use crate::livecell::fly::FlyAccounts;
use crate::session::{CsrfError, Session};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use kxed_livecell::fly::account::{account_id, AccountError, AccountPrincipal, ACCOUNT_SESSIONS_STYLE};
use kxed_livecell::Viewer;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyAuthentication, PasskeyRegistration,
    PublicKeyCredential, RegisterPublicKeyCredential,
};

const CSRF_HEADER: &str = "x-csrf-token";
const PASSKEY_CHALLENGE_TTL_SECS: i64 = 300;

#[derive(Default, Deserialize)]
pub(super) struct PasskeysQuery {
    return_to: Option<String>,
}

#[derive(Default, Deserialize)]
struct StartRegisterBody {
    csrf: Option<String>,
}

#[derive(Deserialize)]
struct FinishRegisterBody {
    csrf: Option<String>,
    name: Option<String>,
    credential: RegisterPublicKeyCredential,
}

#[derive(Default, Deserialize)]
struct StartLoginBody {
    csrf: Option<String>,
    username: Option<String>,
}

#[derive(Deserialize)]
struct FinishLoginBody {
    csrf: Option<String>,
    remember: Option<bool>,
    credential: PublicKeyCredential,
}

#[derive(Deserialize)]
struct DeleteBody {
    csrf: Option<String>,
    id: String,
    return_to: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PendingPasskeyRegistration {
    subject: String,
    state: PasskeyRegistration,
    expires_at: i64,
}

#[derive(Serialize, Deserialize)]
enum PendingPasskeyAuth {
    Known {
        subject: String,
        state: PasskeyAuthentication,
        expires_at: i64,
    },
    Discoverable {
        state: DiscoverableAuthentication,
        expires_at: i64,
    },
}

impl PendingPasskeyAuth {
    fn expires_at(&self) -> i64 {
        match self {
            Self::Known { expires_at, .. } | Self::Discoverable { expires_at, .. } => *expires_at,
        }
    }
}

#[derive(Serialize)]
struct ErrorPayload {
    error: &'static str,
    message: String,
}

#[derive(Serialize)]
struct RegisterFinishResponse {
    ok: bool,
    id: String,
    name: String,
    redirect: String,
    message: String,
}

#[derive(Serialize)]
struct LoginFinishResponse {
    ok: bool,
    redirect: String,
}

fn json_error(status: StatusCode, code: &'static str, message: impl Into<String>) -> Response {
    protected(
        (
            status,
            Json(ErrorPayload {
                error: code,
                message: message.into(),
            }),
        )
            .into_response(),
    )
}

fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

async fn verify_json_csrf(
    session: &Session,
    headers: &HeaderMap,
    body_csrf: Option<&str>,
    words: &Words,
) -> Option<Response> {
    let token = headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| body_csrf.map(str::trim).filter(|value| !value.is_empty()));
    let Some(token) = token else {
        return Some(json_error(
            StatusCode::FORBIDDEN,
            "csrf_rejected",
            words.error(AccountError::CsrfRejected),
        ));
    };
    match crate::session::verify_csrf(session, token).await {
        Ok(()) => None,
        Err(CsrfError::Rejected) => Some(json_error(
            StatusCode::FORBIDDEN,
            "csrf_rejected",
            words.error(AccountError::CsrfRejected),
        )),
        Err(CsrfError::Unavailable) => Some(json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            words.error(AccountError::Unavailable),
        )),
    }
}

/// `GET {base}/passkeys`：账户中心通行密钥管理页。
pub(super) async fn page(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    Query(query): Query<PasskeysQuery>,
) -> Result<Response, Failure> {
    if let Some(target) =
        accounts.hub_account_redirect(&headers, "passkeys", query.return_to.as_deref())
    {
        return Ok(Redirect::to(&target).into_response());
    }
    let Some(runtime) = accounts.passkey_runtime() else {
        return Err(Failure(AccountError::NotFound));
    };
    let viewer = match authenticated_with_headers(&accounts, &session, &headers).await {
        Ok(viewer) => viewer,
        Err(Failure(AccountError::SignedOut)) => {
            return Ok(sign_in_again(
                &accounts,
                query.return_to.as_deref(),
                &headers,
            ));
        }
        Err(error) => return Err(error),
    };
    let subject = viewer
        .subject()
        .ok_or(Failure(AccountError::SignedOut))?;
    let profile = accounts.resolve_account_profile(&viewer).await?;
    let credentials = runtime
        .store
        .list_by_subject(subject)
        .await
        .map_err(|_| Failure(AccountError::Unavailable))?;
    let notice = session.remove::<String>(session::NOTICE_KEY).await?;
    let csrf = forms::csrf(&session).await?;
    let page = render::build_page(
        &accounts,
        &words,
        &profile,
        &credentials,
        &csrf,
        query.return_to.as_deref(),
        notice.as_deref(),
        viewer.impersonator().is_some(),
    );
    let impersonated = viewer
        .impersonator()
        .is_some()
        .then_some(profile.display_name.as_str());
    Ok(render_workspace_with_csrf(
        &accounts,
        &words,
        &viewer,
        query.return_to.as_deref(),
        &words.t("fly-passkeys-title"),
        super::status::AccountSection::Passkeys,
        page,
        &csrf,
        &[ACCOUNT_SESSIONS_STYLE],
        impersonated,
    )
    .await)
}

/// `POST {base}/passkeys/register/start`：登录态发起 Passkey 注册。
pub(super) async fn register_start(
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
    let viewer = match authenticated_with_headers(&accounts, &session, &headers).await {
        Ok(viewer) => viewer,
        Err(_) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                "signed_out",
                words.error(AccountError::SignedOut),
            );
        }
    };
    if viewer.impersonator().is_some() {
        return json_error(
            StatusCode::FORBIDDEN,
            "impersonation_forbidden",
            words.t("fly-passkeys-impersonation-forbidden"),
        );
    }
    let Some(subject) = viewer.subject() else {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "signed_out",
            words.error(AccountError::SignedOut),
        );
    };
    let existing = match runtime.store.list_by_subject(subject).await {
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
    let user_uuid = user_uuid_for_subject(subject);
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
            tracing::warn!(target: "kxed::livecell::auth", %err, "passkey registration start failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "passkey_start_failed",
                words.t("fly-passkeys-register-failed"),
            );
        }
    };
    let pending = PendingPasskeyRegistration {
        subject: subject.to_owned(),
        state: reg_state,
        expires_at: now_unix() + PASSKEY_CHALLENGE_TTL_SECS,
    };
    if session.insert(session::PASSKEY_REG_KEY, pending).await.is_err()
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

/// `POST {base}/passkeys/register/finish`：完成注册验签并落库 `PasskeyStore`。
pub(super) async fn register_finish(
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
    let viewer = match authenticated_with_headers(&accounts, &session, &headers).await {
        Ok(viewer) => viewer,
        Err(_) => {
            return json_error(
                StatusCode::UNAUTHORIZED,
                "signed_out",
                words.error(AccountError::SignedOut),
            );
        }
    };
    if viewer.impersonator().is_some() {
        return json_error(
            StatusCode::FORBIDDEN,
            "impersonation_forbidden",
            words.t("fly-passkeys-impersonation-forbidden"),
        );
    }
    let Some(subject) = viewer.subject() else {
        return json_error(
            StatusCode::UNAUTHORIZED,
            "signed_out",
            words.error(AccountError::SignedOut),
        );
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
            tracing::warn!(target: "kxed::livecell::auth", %err, subject, "passkey registration verification failed");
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
        subject,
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

/// `POST {base}/passkeys/delete`：校验 CSRF 与归属后删除通行密钥。
pub(super) async fn delete(
    State(accounts): State<Arc<FlyAccounts>>,
    words: Words,
    session: Session,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let is_json = is_json_request(&headers);
    let Some(runtime) = accounts.passkey_runtime() else {
        return if is_json {
            json_error(
                StatusCode::NOT_FOUND,
                "passkey_disabled",
                words.t("fly-passkeys-disabled"),
            )
        } else {
            Failure(AccountError::NotFound).page(&words, None)
        };
    };
    let parsed: DeleteBody = if is_json {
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
    } else {
        match parse_delete_form(&body) {
            Some(parsed) => parsed,
            None => return super::rejected(StatusCode::UNPROCESSABLE_ENTITY),
        }
    };
    if let Some(resp) = verify_json_csrf(&session, &headers, parsed.csrf.as_deref(), &words).await {
        return if is_json {
            resp
        } else {
            Failure(AccountError::CsrfRejected).page(&words, None)
        };
    }
    let viewer = match authenticated_with_headers(&accounts, &session, &headers).await {
        Ok(viewer) => viewer,
        Err(_) => {
            return if is_json {
                json_error(
                    StatusCode::UNAUTHORIZED,
                    "signed_out",
                    words.error(AccountError::SignedOut),
                )
            } else {
                sign_in_again(&accounts, parsed.return_to.as_deref(), &headers)
            };
        }
    };
    if viewer.impersonator().is_some() {
        return if is_json {
            json_error(
                StatusCode::FORBIDDEN,
                "impersonation_forbidden",
                words.t("fly-passkeys-impersonation-forbidden"),
            )
        } else {
            Failure(AccountError::Denied).page(&words, None)
        };
    }
    let Some(subject) = viewer.subject() else {
        return if is_json {
            json_error(
                StatusCode::UNAUTHORIZED,
                "signed_out",
                words.error(AccountError::SignedOut),
            )
        } else {
            sign_in_again(&accounts, parsed.return_to.as_deref(), &headers)
        };
    };
    let Ok(id) = parsed.id.trim().parse::<i64>() else {
        return if is_json {
            json_error(
                StatusCode::BAD_REQUEST,
                "invalid_id",
                words.t("fly-passkeys-not-found"),
            )
        } else {
            Failure(AccountError::NotFound).page(&words, None)
        };
    };
    let deleted = match runtime.store.delete(id, subject).await {
        Ok(deleted) => deleted,
        Err(_) => {
            return if is_json {
                json_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "unavailable",
                    words.error(AccountError::Unavailable),
                )
            } else {
                Failure(AccountError::Unavailable).page(&words, None)
            };
        }
    };
    if !deleted {
        return if is_json {
            json_error(
                StatusCode::NOT_FOUND,
                "not_found",
                words.t("fly-passkeys-not-found"),
            )
        } else {
            Failure(AccountError::NotFound).page(&words, None)
        };
    }
    tracing::info!(
        target: "kxed::livecell::admin",
        subject = %subject,
        passkey_id = id,
        operation = "passkey_deleted",
        "Fly account passkey deleted"
    );
    if is_json {
        return protected((StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response());
    }
    let _ = session
        .insert(session::NOTICE_KEY, "fly-passkeys-deleted")
        .await;
    let _ = session.save().await;
    let target = render::passkeys_url(&accounts, parsed.return_to.as_deref());
    protected(Redirect::to(&target).into_response())
}

/// `POST {base}/login/passkey/start`：发起 Passkey 登录（支持无用户名 discoverable / Conditional UI 与带用户名两种模式）。
pub(super) async fn login_start(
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
        if let Some((subject, passkeys)) = lookup_user_passkeys(&accounts, &runtime.store, username).await {
            if !passkeys.is_empty() {
                let (rcr, auth_state) = match runtime.webauthn.start_passkey_authentication(&passkeys) {
                    Ok(pair) => pair,
                    Err(err) => {
                        tracing::warn!(target: "kxed::livecell::auth", %err, "passkey auth start failed");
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
                if session.insert(session::PASSKEY_AUTH_KEY, pending).await.is_err()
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
            tracing::warn!(target: "kxed::livecell::auth", %err, "discoverable passkey auth start failed");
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
    if session.insert(session::PASSKEY_AUTH_KEY, pending).await.is_err()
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

/// `POST {base}/login/passkey/finish`：完成 Passkey 登录验签并经 `FlyAccounts::establish` 签发会话与 SSO Cookie。
pub(super) async fn login_finish(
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
                    tracing::warn!(target: "kxed::livecell::auth", %err, subject, "passkey login verification failed");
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
                    tracing::warn!(target: "kxed::livecell::auth", %err, "discoverable passkey identification failed");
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
                    tracing::warn!(target: "kxed::livecell::auth", %err, subject = %cred.subject, "discoverable passkey verification failed");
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
        .establish(&session, principal, remember, source.ip, source.user_agent)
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
        Err(AccountError::SignedOut | AccountError::NotFound | AccountError::InvalidCredentials) => {
            Ok(None)
        }
        Err(err) => Err(err),
    }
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

fn parse_delete_form(body: &[u8]) -> Option<DeleteBody> {
    let mut csrf = None;
    let mut id = None;
    let mut return_to = None;
    for (key, value) in url::form_urlencoded::parse(body) {
        match key.as_ref() {
            "csrf" => csrf = Some(value.into_owned()),
            "id" => id = Some(value.into_owned()),
            "return_to" => return_to = Some(value.into_owned()),
            _ => return None,
        }
    }
    Some(DeleteBody {
        csrf,
        id: id?,
        return_to,
    })
}

fn is_json_request(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"))
}
