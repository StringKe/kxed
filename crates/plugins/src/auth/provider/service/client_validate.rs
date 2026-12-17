use crate::auth::provider::config::validate_endpoint_uri;
use crate::auth::provider::{
    AccessTokenFormat, OAuthClientType, OAuthErrorCode, OAuthProviderError, StoredClient,
    GRANT_AUTHORIZATION_CODE, GRANT_CLIENT_CREDENTIALS, GRANT_DEVICE_CODE, GRANT_REFRESH_TOKEN,
};
use serde::{Deserialize, Serialize};

/// 创建 OAuth 客户端输入参数（对应后台控制台「新建客户端」）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CreateClientInput {
    pub client_id: Option<String>,
    pub client_name: String,
    pub description: Option<String>,
    pub logo_uri: Option<String>,
    pub client_uri: Option<String>,
    pub policy_uri: Option<String>,
    pub client_type: OAuthClientType,
    pub grant_types: Vec<String>,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub backchannel_logout_uri: Option<String>,
    pub allowed_scopes: Vec<String>,
    pub allowed_claims: Vec<String>,
    pub allowed_app_roles: Vec<String>,
    pub audiences: Vec<String>,
    pub skip_consent: bool,
    pub access_token_format: Option<AccessTokenFormat>,
    pub initial_secret_override: Option<String>,
}

/// 更新 OAuth 客户端配置输入参数。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateClientInput {
    pub client_name: String,
    pub description: Option<String>,
    pub logo_uri: Option<String>,
    pub client_uri: Option<String>,
    pub policy_uri: Option<String>,
    pub client_type: OAuthClientType,
    pub grant_types: Vec<String>,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub backchannel_logout_uri: Option<String>,
    pub allowed_scopes: Vec<String>,
    pub allowed_claims: Vec<String>,
    pub allowed_app_roles: Vec<String>,
    pub audiences: Vec<String>,
    pub skip_consent: bool,
    pub access_token_format: Option<AccessTokenFormat>,
}

/// 创建客户端返回结果；机密客户端的 `client_secret` 明文仅此一次返回。
#[derive(Clone, Debug)]
pub struct CreatedClientResult {
    pub client: StoredClient,
    pub client_secret: Option<String>,
    pub secret_id: Option<String>,
}

pub(super) struct ValidatedClientFields {
    pub(super) client_name: String,
    pub(super) grant_types: Vec<String>,
    pub(super) response_types: Vec<String>,
    pub(super) redirect_uris: Vec<String>,
    pub(super) post_logout_redirect_uris: Vec<String>,
    pub(super) backchannel_logout_uri: Option<String>,
    pub(super) logo_uri: Option<String>,
    pub(super) client_uri: Option<String>,
    pub(super) policy_uri: Option<String>,
    pub(super) allowed_scopes: Vec<String>,
}

pub(super) fn secret_prefix(raw: &str) -> String {
    raw.chars().take(12).collect()
}

pub(super) fn opt_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn clean_list(items: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

pub(super) fn validate_client_id(client_id: &str) -> Result<(), OAuthProviderError> {
    let ok = (2..=128).contains(&client_id.len())
        && client_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if !ok {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidClientMetadata,
            "client_id must be 2..=128 ASCII alphanumeric, `_`, `-`, or `.` characters",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn validate_client_fields(
    client_name: &str,
    client_type: OAuthClientType,
    grant_types: &[String],
    redirect_uris: &[String],
    post_logout_redirect_uris: &[String],
    backchannel_logout_uri: Option<&str>,
    logo_uri: Option<&str>,
    client_uri: Option<&str>,
    policy_uri: Option<&str>,
    allowed_scopes: &[String],
    supported_scopes: &[String],
    allow_insecure_http: bool,
) -> Result<ValidatedClientFields, OAuthProviderError> {
    let name = client_name.trim();
    if name.is_empty() || name.len() > 255 {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidClientMetadata,
            "client_name must be 1..=255 characters",
        ));
    }
    let mut grants = clean_list(grant_types);
    if grants.is_empty() {
        grants.push(match client_type {
            OAuthClientType::Device => GRANT_DEVICE_CODE.to_owned(),
            _ => GRANT_AUTHORIZATION_CODE.to_owned(),
        });
    }
    for grant in &grants {
        if !matches!(
            grant.as_str(),
            GRANT_AUTHORIZATION_CODE
                | GRANT_REFRESH_TOKEN
                | GRANT_CLIENT_CREDENTIALS
                | GRANT_DEVICE_CODE
        ) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                format!("unsupported grant_type `{grant}`"),
            ));
        }
        if grant == GRANT_CLIENT_CREDENTIALS && client_type != OAuthClientType::Confidential {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClientMetadata,
                "client_credentials grant requires a confidential client",
            ));
        }
    }
    let redirects = clean_list(redirect_uris);
    if grants.iter().any(|g| g == GRANT_AUTHORIZATION_CODE) && redirects.is_empty() {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidClientMetadata,
            "authorization_code grant requires at least one redirect_uri",
        ));
    }
    for uri in &redirects {
        validate_endpoint_uri("redirect_uri", uri, allow_insecure_http)?;
    }
    let post_logouts = clean_list(post_logout_redirect_uris);
    for uri in &post_logouts {
        validate_endpoint_uri("post_logout_redirect_uri", uri, allow_insecure_http)?;
    }
    let backchannel = opt_trimmed(backchannel_logout_uri);
    if let Some(uri) = &backchannel {
        validate_endpoint_uri("backchannel_logout_uri", uri, allow_insecure_http)?;
    }
    let logo = opt_trimmed(logo_uri);
    if let Some(uri) = &logo {
        validate_endpoint_uri("logo_uri", uri, allow_insecure_http)?;
    }
    let homepage = opt_trimmed(client_uri);
    if let Some(uri) = &homepage {
        validate_endpoint_uri("client_uri", uri, allow_insecure_http)?;
    }
    let policy = opt_trimmed(policy_uri);
    if let Some(uri) = &policy {
        validate_endpoint_uri("policy_uri", uri, allow_insecure_http)?;
    }
    let mut scopes = clean_list(allowed_scopes);
    if scopes.is_empty() {
        scopes = vec!["openid".to_owned(), "profile".to_owned()];
    }
    if !supported_scopes.is_empty() {
        for scope in &scopes {
            if !supported_scopes.iter().any(|s| s == scope) && scope != "offline_access" {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClientMetadata,
                    format!("scope `{scope}` is not supported by this provider"),
                ));
            }
        }
    }
    let response_types = if grants.iter().any(|g| g == GRANT_AUTHORIZATION_CODE) {
        vec!["code".to_owned()]
    } else {
        Vec::new()
    };
    Ok(ValidatedClientFields {
        client_name: name.to_owned(),
        grant_types: grants,
        response_types,
        redirect_uris: redirects,
        post_logout_redirect_uris: post_logouts,
        backchannel_logout_uri: backchannel,
        logo_uri: logo,
        client_uri: homepage,
        policy_uri: policy,
        allowed_scopes: scopes,
    })
}

pub(super) fn extract_http_origin(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host.is_empty() || host.contains('*') {
        return None;
    }
    let authority = match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    };
    Some(format!("{scheme}://{authority}"))
}
