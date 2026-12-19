use super::apple::generate_apple_client_secret_at;
use super::pkce::{now_unix_secs, validate_pending_state};
use super::redirect::assert_redirect_uri_matches;
use super::{OAuthError, OAuthPendingState, OAuthProviderConfig, OAuthTokenResponse};
use crate::http_client::HttpClient;
use kxed_core::{ExposeSecret, SecretString};
use serde::Deserialize;

#[derive(Deserialize)]
struct RawTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct RawProviderError {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

pub(crate) async fn exchange_code(
    http: &HttpClient,
    provider: &OAuthProviderConfig,
    code: &str,
    returned_state: &str,
    pending: OAuthPendingState,
    expected_redirect_uri: Option<&str>,
    allow_insecure_http: bool,
) -> Result<OAuthTokenResponse, OAuthError> {
    provider.check_provider_identity()?;
    if code.trim().is_empty() {
        return Err(OAuthError::invalid_input(
            "authorization code must not be empty",
        ));
    }
    let token_url = provider.require_http_url(
        "token_url",
        provider.token_url.as_deref(),
        allow_insecure_http,
    )?;
    let now_unix = now_unix_secs()?;
    validate_pending_state(&provider.provider, returned_state, &pending, now_unix)?;
    let locked_redirect_uri = assert_redirect_uri_matches(
        &pending.redirect_uri,
        expected_redirect_uri,
        allow_insecure_http,
    )?;
    let dynamic_secret = provider
        .apple_client_secret
        .as_ref()
        .map(|config| generate_apple_client_secret_at(&provider.client_id, config, now_unix))
        .transpose()?;
    // Serializer 不是 Send，必须在 await 之前构造完 body，否则整个换 token 的 future 进不了 tokio::spawn。
    let body = {
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", "authorization_code");
        form.append_pair("code", code);
        // 使用发起阶段锁定的 redirect_uri，防止回调参数篡改导致授权码重定向泄露。
        form.append_pair("redirect_uri", &locked_redirect_uri);
        form.append_pair("client_id", &provider.client_id);
        if let Some(secret) = dynamic_secret.as_ref().or(provider.client_secret.as_ref()) {
            form.append_pair("client_secret", secret.expose_secret());
        }
        if let Some(verifier) = &pending.code_verifier {
            form.append_pair("code_verifier", verifier);
        }
        form.finish()
    };
    let response = http
        .post(token_url.as_str())
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(body)
        .send()
        .await?;
    let response = if response.is_success() {
        response
    } else {
        if let Ok(provider_error) = response.json::<RawProviderError>() {
            return Err(OAuthError::ProviderError {
                error: provider_error.error,
                description: provider_error.error_description,
            });
        }
        response.require_success()?
    };
    let parsed: RawTokenResponse = response.json()?;
    if let Some(error) = parsed.error {
        return Err(OAuthError::ProviderError {
            error,
            description: parsed.error_description,
        });
    }
    let access_token = parsed
        .access_token
        .filter(|token| !token.is_empty())
        .ok_or_else(|| OAuthError::invalid_token("token response missing access_token"))?;
    Ok(OAuthTokenResponse {
        access_token: SecretString::from(access_token),
        token_type: parsed.token_type.unwrap_or_else(|| "Bearer".to_owned()),
        expires_in: parsed.expires_in,
        refresh_token: parsed
            .refresh_token
            .filter(|token| !token.is_empty())
            .map(SecretString::from),
        id_token: parsed
            .id_token
            .filter(|token| !token.is_empty())
            .map(SecretString::from),
        scope: parsed.scope.filter(|scope| !scope.is_empty()),
    })
}
