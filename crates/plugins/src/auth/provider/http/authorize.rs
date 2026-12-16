use super::{extract_bearer, json_no_store, redirect_no_store, secure_html_response};
use crate::auth::provider::crypto::escape_html;
use crate::auth::provider::service::{
    AuthorizeDecision, AuthorizeRequest, ConsentDecision, ConsentPrompt, LogoutRequest,
    LogoutResolution,
};
use crate::auth::provider::{OAuthErrorCode, OAuthProviderError, OAuthProviderService};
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
    match service.handle_authorize(req, &raw_url, subject).await {
        Ok(AuthorizeDecision::Redirect(target)) => redirect_no_store(&target),
        Ok(AuthorizeDecision::ShowConsent(prompt)) => {
            let prefix = service.config().path_prefix.trim_end_matches('/');
            secure_html_response(StatusCode::OK, render_consent_page(prefix, &prompt))
        }
        Ok(AuthorizeDecision::DirectError { code, description }) => secure_html_response(
            StatusCode::BAD_REQUEST,
            render_error_page(code.as_str(), &description),
        ),
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn consent(
    State(service): State<Arc<OAuthProviderService>>,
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
    match service.handle_consent(decision, subject).await {
        Ok(AuthorizeDecision::Redirect(target)) => redirect_no_store(&target),
        Ok(AuthorizeDecision::ShowConsent(prompt)) => {
            let prefix = service.config().path_prefix.trim_end_matches('/');
            secure_html_response(StatusCode::OK, render_consent_page(prefix, &prompt))
        }
        Ok(AuthorizeDecision::DirectError { code, description }) => secure_html_response(
            StatusCode::BAD_REQUEST,
            render_error_page(code.as_str(), &description),
        ),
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
    headers: HeaderMap,
    extensions: Extensions,
    Query(req): Query<LogoutRequest>,
) -> Response {
    run_logout(service, headers, extensions, req, false).await
}

pub(super) async fn logout_post(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    extensions: Extensions,
    Form(req): Form<LogoutRequest>,
) -> Response {
    run_logout(service, headers, extensions, req, true).await
}

async fn run_logout(
    service: Arc<OAuthProviderService>,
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
            secure_html_response(
                StatusCode::OK,
                render_logout_confirm_page(prefix, &csrf_token),
            )
        }
        Ok(LogoutResolution::Completed {
            subject,
            sid,
            redirect_to,
        }) => {
            let mut resp = match redirect_to {
                Some(target) => redirect_no_store(&target),
                None => secure_html_response(
                    StatusCode::OK,
                    "<!doctype html><html><head><meta charset=\"utf-8\"><title>Signed Out</title></head><body><h1>Signed Out</h1><p>Your session has been ended.</p></body></html>".to_owned(),
                ),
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
            secure_html_response(code.status_code(), render_error_page(code.as_str(), desc))
        }
    }
}

fn render_consent_page(prefix: &str, prompt: &ConsentPrompt) -> String {
    let client_name = escape_html(&prompt.client_name);
    let csrf = escape_html(&prompt.csrf_token);
    let scopes_html: String = prompt
        .scopes
        .iter()
        .map(|s| format!("<li>{}</li>", escape_html(s)))
        .collect();
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Authorize {client_name}</title></head>\
         <body><h1>Authorize {client_name}</h1>\
         <p>The application requests access to the following scopes:</p>\
         <ul>{scopes_html}</ul>\
         <form method=\"post\" action=\"{prefix}/consent\">\
         <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">\
         <button type=\"submit\" name=\"decision\" value=\"approve\">Approve</button>\
         <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button>\
         </form></body></html>"
    )
}

fn render_logout_confirm_page(prefix: &str, csrf_token: &str) -> String {
    let csrf = escape_html(csrf_token);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Confirm Sign Out</title></head>\
         <body><h1>Confirm Sign Out</h1>\
         <form method=\"post\" action=\"{prefix}/logout\">\
         <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">\
         <button type=\"submit\">Sign Out</button>\
         </form></body></html>"
    )
}

fn render_error_page(code: &str, description: &str) -> String {
    let code = escape_html(code);
    let description = escape_html(description);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Authorization Error</title></head>\
         <body><h1>Authorization Error</h1><p><strong>{code}</strong>: {description}</p></body></html>"
    )
}
