use super::{json_error, render, verify_json_csrf};
use crate::livecell::fly::FlyAccounts;
use crate::livecell::fly::http::pages::sign_in_again;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::http::{
    Failure, authenticated_with_headers, protected, rejected, session,
};
use crate::session::Session;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::Json;
use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Redirect, Response};
use kxed_core::http::{HeaderMap, StatusCode, header};
use kxed_livecell::fly::account::AccountError;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
struct DeleteBody {
    csrf: Option<String>,
    id: String,
    return_to: Option<String>,
}

/// `POST {base}/passkeys/delete`：校验 CSRF 与归属后删除通行密钥。
pub(in crate::livecell::fly::http) async fn delete(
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
            None => return rejected(StatusCode::UNPROCESSABLE_ENTITY),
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
        return protected(
            (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        );
    }
    let _ = session
        .insert(session::NOTICE_KEY, "fly-passkeys-deleted")
        .await;
    let _ = session.save().await;
    let target = render::passkeys_url(&accounts, parsed.return_to.as_deref());
    protected(Redirect::to(&target).into_response())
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
