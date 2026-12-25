use super::{
    DEVICE_QUOTA, check_rate_limit, json_no_store, redirect_no_store, secure_html_response,
};
use crate::auth::provider::OAuthProviderService;
use crate::auth::provider::crypto::escape_html;
use crate::auth::provider::service::{
    ClientCredentials, DeviceAuthorizeRequest, DeviceVerifyOutcome,
};
use kxed_core::http::extract::{Form, OriginalUri, Query, State};
use kxed_core::http::header::AUTHORIZATION;
use kxed_core::http::response::Response;
use kxed_core::http::{Extensions, HeaderMap, StatusCode};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Default, Deserialize)]
pub(super) struct DevicePageQuery {
    #[serde(default)]
    user_code: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct DeviceVerifyForm {
    csrf_token: String,
    user_code: String,
    decision: String,
}

pub(super) async fn device_authorization(
    State(service): State<Arc<OAuthProviderService>>,
    headers: HeaderMap,
    Form(req): Form<DeviceAuthorizeRequest>,
) -> Response {
    if let Err(err) = check_rate_limit(&service, &headers, "device_auth", &DEVICE_QUOTA).await {
        return err.into_oauth_response();
    }
    let auth_header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    let creds = match ClientCredentials::from_authorization_header(auth_header) {
        Ok(creds) => creds,
        Err(err) => return err.into_oauth_response(),
    };
    match service.handle_device_authorization(creds, req).await {
        Ok(resp) => json_no_store(StatusCode::OK, &resp),
        Err(err) => err.into_oauth_response(),
    }
}

pub(super) async fn device_page_get(
    State(service): State<Arc<OAuthProviderService>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    Query(query): Query<DevicePageQuery>,
) -> Response {
    let subject = match service
        .subjects
        .resolve_session(&headers, &extensions)
        .await
    {
        Ok(Some(sub)) => sub,
        Ok(None) => {
            let login_url = service.subjects.login_redirect_url(&uri.to_string(), false);
            return redirect_no_store(&login_url);
        }
        Err(err) => return err.into_oauth_response(),
    };
    let csrf = match service.issue_device_csrf(&subject.subject) {
        Ok(token) => token,
        Err(err) => return err.into_oauth_response(),
    };
    let prefix = service.config().path_prefix.trim_end_matches('/');
    let prefill = escape_html(query.user_code.as_deref().unwrap_or_default());
    let csrf_escaped = escape_html(&csrf);
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Device Verification</title></head>\
         <body><h1>Device Verification</h1>\
         <form method=\"post\" action=\"{prefix}/device\">\
         <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf_escaped}\">\
         <label>User Code: <input type=\"text\" name=\"user_code\" value=\"{prefill}\" required></label>\
         <button type=\"submit\" name=\"decision\" value=\"approve\">Approve</button>\
         <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button>\
         </form></body></html>"
    );
    secure_html_response(StatusCode::OK, html)
}

pub(super) async fn device_page_post(
    State(service): State<Arc<OAuthProviderService>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    Form(form): Form<DeviceVerifyForm>,
) -> Response {
    if let Err(err) = check_rate_limit(&service, &headers, "device_verify", &DEVICE_QUOTA).await {
        return err.into_oauth_response();
    }
    let subject = match service
        .subjects
        .resolve_session(&headers, &extensions)
        .await
    {
        Ok(Some(sub)) => sub,
        Ok(None) => {
            let login_url = service.subjects.login_redirect_url(&uri.to_string(), false);
            return redirect_no_store(&login_url);
        }
        Err(err) => return err.into_oauth_response(),
    };
    match service
        .handle_device_verification(&subject, &form.csrf_token, &form.user_code, &form.decision)
        .await
    {
        Ok(DeviceVerifyOutcome::Approved { client_name }) => secure_html_response(
            StatusCode::OK,
            format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Device Approved</title></head>\
                 <body><h1>Device Approved</h1><p>Authorized {}.</p></body></html>",
                escape_html(&client_name)
            ),
        ),
        Ok(DeviceVerifyOutcome::Denied { client_name }) => secure_html_response(
            StatusCode::OK,
            format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Device Denied</title></head>\
                 <body><h1>Device Denied</h1><p>Denied access for {}.</p></body></html>",
                escape_html(&client_name)
            ),
        ),
        Ok(DeviceVerifyOutcome::InvalidOrExpired) => secure_html_response(
            StatusCode::BAD_REQUEST,
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>Invalid Code</title></head>\
             <body><h1>Invalid or Expired Code</h1><p>The user code is invalid or expired.</p></body></html>"
                .to_owned(),
        ),
        Err(err) => err.into_oauth_response(),
    }
}
