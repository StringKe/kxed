use super::{
    check_rate_limit, extract_bearer, json_no_store, json_public_cache, MANAGE_QUOTA,
    REVOCATION_STATUS_QUOTA, TOKEN_QUOTA,
};
use crate::auth::provider::service::{
    ClientCredentials, IntrospectRequest, RevocationStatusRequest, RevokeRequest, TokenRequest,
};
use crate::auth::provider::{
    DynamicClientRegistrationRequest, OAuthErrorCode, OAuthProviderError, OAuthProviderService,
};
use axum::extract::{Form, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, PRAGMA};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

pub(super) async fn discovery(State(service): State<Arc<OAuthProviderService>>) -> Response {
    json_public_cache(&service.metadata())
}

pub(super) async fn jwks(State(service): State<Arc<OAuthProviderService>>) -> Response {
    json_public_cache(&service.jwks())
}

pub(super) async fn protected_resource(
    State(service): State<Arc<OAuthProviderService>>,
) -> Response {
    match service.protected_resource_metadata() {
        Some(meta) => meta.to_http_response(),
        None => kxed_core::AppErr::not_found().into_response(),
    }
}

pub(super) async fn token(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    Form(req): Form<TokenRequest>,
) -> Response {
    if let Err(err) = check_rate_limit(&service, &headers, "token", &TOKEN_QUOTA).await {
        return err.into_oauth_response();
    }
    let auth_header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    let creds = match ClientCredentials::from_authorization_header(auth_header) {
        Ok(creds) => creds,
        Err(err) => return err.into_oauth_response(),
    };
    match service.handle_token(creds, req).await {
        Ok(bundle) => json_no_store(StatusCode::OK, &bundle),
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn revoke(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    Form(req): Form<RevokeRequest>,
) -> Response {
    if let Err(err) = check_rate_limit(&service, &headers, "revoke", &MANAGE_QUOTA).await {
        return err.into_oauth_response();
    }
    let auth_header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    let creds = match ClientCredentials::from_authorization_header(auth_header) {
        Ok(creds) => creds,
        Err(err) => return err.into_oauth_response(),
    };
    match service.handle_revoke(creds, req).await {
        Ok(()) => {
            let mut resp = StatusCode::OK.into_response();
            resp.headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp.headers_mut()
                .insert(PRAGMA, HeaderValue::from_static("no-cache"));
            resp
        }
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn introspect(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    Form(req): Form<IntrospectRequest>,
) -> Response {
    if let Err(err) = check_rate_limit(&service, &headers, "introspect", &MANAGE_QUOTA).await {
        return err.into_oauth_response();
    }
    let auth_header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    let creds = match ClientCredentials::from_authorization_header(auth_header) {
        Ok(creds) => creds,
        Err(err) => return err.into_oauth_response(),
    };
    match service.handle_introspect(creds, req).await {
        Ok(info) => json_no_store(StatusCode::OK, &info),
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn register(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    body: Result<
        axum::Json<DynamicClientRegistrationRequest>,
        axum::extract::rejection::JsonRejection,
    >,
) -> Response {
    if let Err(err) = check_rate_limit(&service, &headers, "register", &MANAGE_QUOTA).await {
        return err.into_oauth_response();
    }
    let req = match body {
        Ok(axum::Json(payload)) => payload,
        Err(_) => {
            return OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                "invalid JSON registration request body",
            )
            .into_oauth_response();
        }
    };
    let bearer = extract_bearer(&headers);
    match service.handle_register(bearer.as_deref(), req).await {
        Ok(created) => json_no_store(StatusCode::CREATED, &created),
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn revocation_status(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    body: Result<axum::Json<RevocationStatusRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if let Err(err) = check_rate_limit(
        &service,
        &headers,
        "revocation_status",
        &REVOCATION_STATUS_QUOTA,
    )
    .await
    {
        return err.into_oauth_response();
    }
    let auth_header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    let creds = match ClientCredentials::from_authorization_header(auth_header) {
        Ok(creds) => creds,
        Err(err) => return err.into_oauth_response(),
    };
    let req = match body {
        Ok(axum::Json(payload)) => payload,
        Err(_) => {
            return OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "invalid JSON revocation status request body",
            )
            .into_oauth_response();
        }
    };
    match service.handle_revocation_status(creds, req).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err(err) => err.into_oauth_response(),
    }
}
