use super::{extract_bearer, json_no_store, redirect_no_store, secure_page_response};
use crate::auth::provider::service::{
    AuthorizeDecision, AuthorizeRequest, ConsentDecision, LogoutRequest, LogoutResolution,
};
use crate::auth::provider::{
    ConsentRenderCtx, LogoutConfirmRenderCtx, OAuthErrorCode, OAuthProviderError,
    OAuthProviderService,
};
use axum::extract::{Form, OriginalUri, Query, State};
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::Response;
use std::sync::Arc;

pub(super) async fn authorize(
    State(service): State<Arc<OAuthProviderService>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    Query(req): Query<AuthorizeRequest>,
) -> Response {
    let subject = match service
        .subjects
        .resolve_session(&headers, &extensions)
        .await
    {
        Ok(sub) => sub,
        Err(err) => return err.into_oauth_response(),
    };
    let raw_url = uri.to_string();
    let prefix = service.config().path_prefix.trim_end_matches('/');
    match service.handle_authorize(req, &raw_url, subject).await {
        Ok(AuthorizeDecision::Redirect(target)) => redirect_no_store(&target),
        Ok(AuthorizeDecision::ShowConsent(prompt)) => {
            let page = service.page_renderer().render_consent(&ConsentRenderCtx {
                headers: &headers,
                raw_uri: &raw_url,
                path_prefix: prefix,
                prompt: &prompt,
            });
            secure_page_response(StatusCode::OK, page)
        }
        Ok(AuthorizeDecision::DirectError { code, description }) => {
            let page = service.page_renderer().render_error(
                &headers,
                &raw_url,
                code.as_str(),
                &description,
            );
            secure_page_response(StatusCode::BAD_REQUEST, page)
        }
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn consent(
    State(service): State<Arc<OAuthProviderService>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    Form(decision): Form<ConsentDecision>,
) -> Response {
    let subject = match service
        .subjects
        .resolve_session(&headers, &extensions)
        .await
    {
        Ok(sub) => sub,
        Err(err) => return err.into_oauth_response(),
    };
    let raw_url = uri.to_string();
    let prefix = service.config().path_prefix.trim_end_matches('/');
    match service.handle_consent(decision, subject).await {
        Ok(AuthorizeDecision::Redirect(target)) => redirect_no_store(&target),
        Ok(AuthorizeDecision::ShowConsent(prompt)) => {
            let page = service.page_renderer().render_consent(&ConsentRenderCtx {
                headers: &headers,
                raw_uri: &raw_url,
                path_prefix: prefix,
                prompt: &prompt,
            });
            secure_page_response(StatusCode::OK, page)
        }
        Ok(AuthorizeDecision::DirectError { code, description }) => {
            let page = service.page_renderer().render_error(
                &headers,
                &raw_url,
                code.as_str(),
                &description,
            );
            secure_page_response(StatusCode::BAD_REQUEST, page)
        }
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn userinfo(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = extract_bearer(&headers) else {
        return OAuthProviderError::protocol(
            OAuthErrorCode::InvalidToken,
            "missing Bearer access token",
        )
        .into_bearer_response(None);
    };
    match service.handle_userinfo(&token).await {
        Ok(claims) => json_no_store(StatusCode::OK, &claims),
        Err(err) => err.into_bearer_response(None),
    }
}

pub(super) async fn logout_get(
    State(service): State<Arc<OAuthProviderService>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    Query(req): Query<LogoutRequest>,
) -> Response {
    run_logout(service, uri.to_string(), headers, extensions, req, false).await
}

pub(super) async fn logout_post(
    State(service): State<Arc<OAuthProviderService>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    Form(req): Form<LogoutRequest>,
) -> Response {
    run_logout(service, uri.to_string(), headers, extensions, req, true).await
}

async fn run_logout(
    service: Arc<OAuthProviderService>,
    raw_url: String,
    headers: HeaderMap,
    extensions: Extensions,
    req: LogoutRequest,
    is_post: bool,
) -> Response {
    let session = match service
        .subjects
        .resolve_session(&headers, &extensions)
        .await
    {
        Ok(sub) => sub,
        Err(err) => return err.into_oauth_response(),
    };
    match service.handle_logout(req, session, is_post).await {
        Ok(LogoutResolution::RequireConfirmation { csrf_token, .. }) => {
            let prefix = service.config().path_prefix.trim_end_matches('/');
            let page = service
                .page_renderer()
                .render_logout_confirm(&LogoutConfirmRenderCtx {
                    headers: &headers,
                    raw_uri: &raw_url,
                    path_prefix: prefix,
                    csrf_token: &csrf_token,
                });
            secure_page_response(StatusCode::OK, page)
        }
        Ok(LogoutResolution::Completed {
            subject,
            sid,
            redirect_to,
        }) => {
            let mut resp = match redirect_to {
                Some(target) => redirect_no_store(&target),
                None => {
                    let page = service
                        .page_renderer()
                        .render_logged_out(&headers, &raw_url);
                    secure_page_response(StatusCode::OK, page)
                }
            };
            if let Some(sub) = subject {
                if let Ok(outcome) = service
                    .subjects
                    .end_local_session(&headers, &extensions, &sub, sid.as_deref())
                    .await
                {
                    for (name, value) in outcome.response_headers {
                        resp.headers_mut().append(name, value);
                    }
                }
            }
            resp
        }
        Err(err) => {
            let (code, desc) = err.rfc_error();
            let page =
                service
                    .page_renderer()
                    .render_error(&headers, &raw_url, code.as_str(), desc);
            secure_page_response(code.status_code(), page)
        }
    }
}
