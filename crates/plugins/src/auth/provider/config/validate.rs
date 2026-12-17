use super::{OAuthProviderConfig, SigningKeyConfig, StaticClientConfig};
use crate::auth::provider::{OAuthErrorCode, OAuthProviderError, SigningKey};
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret};
use std::time::Duration;
use url::Url;
use zeroize::Zeroizing;

const MAX_PRIVATE_KEY_PEM_B64_BYTES: usize = 64 * 1024;

impl SigningKeyConfig {
    /// 解析签名私钥 PEM 原文；支持 `private_key_pem`（含 `_FILE`）与 `private_key_pem_b64`，两者互斥且错误信息绝不回显密钥。
    pub fn resolve_private_key_pem(&self) -> Result<Zeroizing<String>, OAuthProviderError> {
        let pem = self
            .private_key_pem
            .as_ref()
            .map(|secret| secret.expose_secret().trim())
            .filter(|text| !text.is_empty());
        let b64 = self
            .private_key_pem_b64
            .as_ref()
            .map(|secret| secret.expose_secret().trim())
            .filter(|text| !text.is_empty());
        match (pem, b64) {
            (Some(_), Some(_)) => Err(OAuthProviderError::signing_key(
                "signing key must set only one of private_key_pem or private_key_pem_b64",
            )),
            (None, None) => Err(OAuthProviderError::signing_key(
                "signing key requires private_key_pem or private_key_pem_b64",
            )),
            (Some(raw), None) => Ok(Zeroizing::new(raw.to_owned())),
            (None, Some(encoded)) => decode_pem_b64(encoded),
        }
    }
}

fn decode_pem_b64(encoded: &str) -> Result<Zeroizing<String>, OAuthProviderError> {
    if encoded.len() > MAX_PRIVATE_KEY_PEM_B64_BYTES {
        return Err(OAuthProviderError::signing_key(
            "private_key_pem_b64 exceeds maximum allowed length",
        ));
    }
    let compact: Zeroizing<String> = Zeroizing::new(
        encoded
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect(),
    );
    if compact.is_empty() {
        return Err(OAuthProviderError::signing_key(
            "private_key_pem_b64 must not be empty",
        ));
    }
    let decoded = STANDARD
        .decode(compact.as_bytes())
        .or_else(|err| {
            if compact.contains('=') {
                Err(err)
            } else {
                STANDARD_NO_PAD.decode(compact.as_bytes())
            }
        })
        .map(Zeroizing::new)
        .map_err(|_| OAuthProviderError::signing_key("invalid base64 in private_key_pem_b64"))?;
    let pem = std::str::from_utf8(&decoded).map_err(|_| {
        OAuthProviderError::signing_key("decoded private_key_pem_b64 is not valid UTF-8")
    })?;
    if pem.trim().is_empty() {
        return Err(OAuthProviderError::signing_key(
            "decoded private_key_pem_b64 must not be empty",
        ));
    }
    Ok(Zeroizing::new(pem.to_owned()))
}

pub(super) fn validate_provider_config(config: &OAuthProviderConfig) -> Result<(), ConfigError> {
    if !config.enabled {
        return Ok(());
    }
    validate_issuer(&config.issuer, config.allow_insecure_http).map_err(section_error)?;
    validate_path_prefix(&config.path_prefix).map_err(section_error)?;
    if config.code_lifetime < Duration::from_secs(10)
        || config.code_lifetime > Duration::from_secs(600)
    {
        return Err(section_error("code_lifetime must be between 10s and 10m"));
    }
    if config.access_token_lifetime < Duration::from_secs(30) {
        return Err(section_error("access_token_lifetime must be at least 30s"));
    }
    if config.device_poll_interval < Duration::from_secs(1) {
        return Err(section_error("device_poll_interval must be at least 1s"));
    }
    for client in &config.clients {
        validate_static_client(client, config.allow_insecure_http).map_err(section_error)?;
    }
    if config.protected_resource.enabled && config.protected_resource.resource.trim().is_empty() {
        return Err(section_error(
            "protected_resource.resource must be set when protected_resource.enabled=true",
        ));
    }
    if let Some(key) = &config.signing_key {
        SigningKey::from_config(key).map_err(|err| section_error(err.to_string()))?;
    }
    for key in &config.previous_signing_keys {
        SigningKey::from_config(key).map_err(|err| section_error(err.to_string()))?;
    }
    Ok(())
}

/// 校验规范化 Issuer URL（禁止尾斜杠、查询串与 fragment；生产要求 https）。
pub(crate) fn validate_issuer(issuer: &str, allow_insecure_http: bool) -> Result<(), String> {
    let trimmed = issuer.trim();
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return Err("issuer must be a non-empty URL without trailing slash".to_owned());
    }
    let parsed = Url::parse(trimmed).map_err(|err| format!("invalid issuer URL: {err}"))?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("issuer URL must not contain query or fragment".to_owned());
    }
    validate_scheme(&parsed, allow_insecure_http, "issuer")
}

/// 校验单个重定向或回调 URL（禁止通配符、fragment 与相对路径，生产要求 https 或 loopback）。
pub(crate) fn validate_endpoint_uri(
    field: &str,
    uri: &str,
    allow_insecure_http: bool,
) -> Result<(), OAuthProviderError> {
    if uri.contains('*') {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidRedirectUri,
            format!("{field} must not contain wildcards"),
        ));
    }
    let parsed = Url::parse(uri).map_err(|_| {
        OAuthProviderError::protocol(
            OAuthErrorCode::InvalidRedirectUri,
            format!("{field} is not a valid absolute URI"),
        )
    })?;
    if parsed.fragment().is_some() {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidRedirectUri,
            format!("{field} must not contain a fragment"),
        ));
    }
    validate_scheme(&parsed, allow_insecure_http, field)
        .map_err(|msg| OAuthProviderError::protocol(OAuthErrorCode::InvalidRedirectUri, msg))
}

fn validate_scheme(url: &Url, allow_insecure_http: bool, field: &str) -> Result<(), String> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if allow_insecure_http || is_loopback_host(url) => Ok(()),
        other => Err(format!(
            "{field} scheme `{other}` is not allowed; use https"
        )),
    }
}

fn is_loopback_host(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    )
}

fn validate_path_prefix(prefix: &str) -> Result<(), String> {
    if !prefix.starts_with('/') || (prefix.len() > 1 && prefix.ends_with('/')) {
        return Err("path_prefix must start with `/` and not end with `/`".to_owned());
    }
    Ok(())
}

fn validate_static_client(
    client: &StaticClientConfig,
    allow_insecure_http: bool,
) -> Result<(), String> {
    if client.client_id.trim().is_empty() {
        return Err("static client_id must not be empty".to_owned());
    }
    for uri in &client.redirect_uris {
        validate_endpoint_uri("redirect_uri", uri, allow_insecure_http)
            .map_err(|err| err.to_string())?;
    }
    for uri in &client.post_logout_redirect_uris {
        validate_endpoint_uri("post_logout_redirect_uri", uri, allow_insecure_http)
            .map_err(|err| err.to_string())?;
    }
    if let Some(uri) = &client.backchannel_logout_uri {
        validate_endpoint_uri("backchannel_logout_uri", uri, allow_insecure_http)
            .map_err(|err| err.to_string())?;
    }
    for grant in &client.grant_types {
        if grant == "password" || grant == "implicit" {
            return Err(format!("grant_type `{grant}` is forbidden by OAuth 2.1"));
        }
    }
    Ok(())
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: OAuthProviderConfig::NAMESPACE,
        message: message.into(),
    }
}
