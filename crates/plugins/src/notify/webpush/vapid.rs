use super::config::WebPushConfig;
use super::message::validate_endpoint;
use super::WebPushError;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::EcdsaKeyPair;
use serde::Serialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

const VAPID_JWT_HEADER_B64: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiJ9";

#[derive(Serialize)]
struct VapidClaims<'a> {
    aud: &'a str,
    exp: u64,
    sub: &'a str,
}

/// 依 RFC 8292 为指定推送 `endpoint` 签发 ES256 VAPID JWT（`header.claims.signature`）。
pub fn sign_vapid_jwt(
    config: &WebPushConfig,
    endpoint: &str,
    now_unix_secs: u64,
) -> Result<String, WebPushError> {
    let parsed_endpoint = validate_endpoint(endpoint, config.allow_insecure_http)?;
    let parsed_key = config.build_vapid_key()?;
    sign_with_key(
        &parsed_key.key_pair,
        &config.subject,
        config.vapid_expiration,
        &parsed_endpoint,
        now_unix_secs,
    )
}

pub(super) fn sign_with_key(
    key_pair: &EcdsaKeyPair,
    subject: &str,
    expiration: Duration,
    endpoint: &Url,
    now_unix_secs: u64,
) -> Result<String, WebPushError> {
    let audience = endpoint.origin().ascii_serialization();
    if audience == "null" {
        return Err(WebPushError::InvalidSubscription(
            "subscription endpoint has no valid origin".to_owned(),
        ));
    }
    let claims = VapidClaims {
        aud: &audience,
        exp: now_unix_secs.saturating_add(expiration.as_secs()),
        sub: subject,
    };
    let claims_json = serde_json::to_vec(&claims)
        .map_err(|error| WebPushError::CryptoFailed(format!("serialize VAPID claims: {error}")))?;
    let claims_b64 = URL_SAFE_NO_PAD.encode(claims_json);
    let signing_input = format!("{VAPID_JWT_HEADER_B64}.{claims_b64}");

    let rng = SystemRandom::new();
    let signature = key_pair
        .sign(&rng, signing_input.as_bytes())
        .map_err(|_| WebPushError::CryptoFailed("ES256 VAPID signing failed".to_owned()))?;
    let sig_b64 = URL_SAFE_NO_PAD.encode(signature.as_ref());
    Ok(format!("{signing_input}.{sig_b64}"))
}

pub(super) fn authorization_header(jwt: &str, public_key_b64: &str) -> String {
    format!("vapid t={jwt}, k={public_key_b64}")
}

pub(super) fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
