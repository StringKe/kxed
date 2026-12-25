use super::FrontendMount;
use crate::livecell::error_response::{error_body, live_status};
use crate::livecell::http;
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, RETRY_AFTER};
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderValue, StatusCode};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use kxed_livecell::{Language, LiveError};
use serde_json::Value;

pub(super) fn json_response(mount: &FrontendMount, status: StatusCode, value: &Value) -> Response {
    let bytes = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    let mut response = Response::new(kxed_core::http::body::Body::from(bytes));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(CONTENT_SECURITY_POLICY, mount.csp.clone());
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response
}

pub(super) fn resource_error_response(error: ResourceError, language: &Language) -> Response {
    let (status, code) = match error.kind() {
        ResourceErrorKind::NotFound => (StatusCode::NOT_FOUND, "fly_frontend_not_found"),
        ResourceErrorKind::Denied => (StatusCode::FORBIDDEN, "fly_frontend_denied"),
        ResourceErrorKind::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "fly_frontend_invalid"),
        ResourceErrorKind::Conflict => (StatusCode::CONFLICT, "fly_frontend_conflict"),
        ResourceErrorKind::Unconfirmed => (StatusCode::CONFLICT, "fly_frontend_unconfirmed"),
        ResourceErrorKind::Failed => (StatusCode::SERVICE_UNAVAILABLE, "fly_frontend_unavailable"),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "fly_frontend_internal"),
    };
    let body = error_body(status, error.localized_message(language), Some(code), None);
    http::json_bytes(status, body)
}

pub(super) fn live_error_response(error: LiveError) -> Response {
    let status = live_status(&error);
    let body = error_body(
        status,
        error.message().to_string(),
        Some(error.code()),
        Some(&error),
    );
    let mut response = http::json_bytes(status, body);
    if error.kind().is_retryable() {
        response.headers_mut().insert(
            RETRY_AFTER,
            HeaderValue::from_static(crate::livecell::forward::RETRY_AFTER),
        );
    }
    response
}
