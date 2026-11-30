use super::support::{
    now_unix, oidc_provider_with_jwks, EcTestKey, TEST_CLIENT_ID, TEST_ISSUER, TEST_JWKS_URI,
};
use crate::auth::oauth::{OAuthClient, OAuthClientConfig, OAuthError};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn jwks_kid_rotation_refreshes_once_and_verifies_new_key() {
    let key1 = EcTestKey::generate("rot-k1");
    let key2 = EcTestKey::generate("rot-k2");
    let first_set = json!({ "keys": [key1.jwk.clone()] });
    let rotated_set = json!({ "keys": [key1.jwk.clone(), key2.jwk.clone()] });
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = calls.clone();
    let fake = HttpFake::new().route(Method::GET, TEST_JWKS_URI, move |_| {
        let count = calls_ref.fetch_add(1, Ordering::SeqCst);
        if count == 0 {
            FakeResponse::json(&first_set)
        } else {
            FakeResponse::json(&rotated_set)
        }
    });
    let config = OAuthClientConfig::default().with_jwks_min_refresh_interval(Duration::ZERO);
    let client = OAuthClient::with_config(HttpClient::fake(&fake), config);
    let provider = oidc_provider_with_jwks();
    let now = now_unix();
    let claims = json!({
        "iss": TEST_ISSUER,
        "sub": "u-rotate",
        "aud": TEST_CLIENT_ID,
        "exp": now + 600
    });
    let token1 = key1.sign(&claims);
    let token2 = key2.sign(&claims);

    client
        .verify_id_token(&provider, &token1, None)
        .await
        .unwrap();
    client
        .verify_id_token(&provider, &token1, None)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let verified2 = client
        .verify_id_token(&provider, &token2, None)
        .await
        .unwrap();
    assert_eq!(verified2.subject, "u-rotate");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    client
        .verify_id_token(&provider, &token2, None)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn jwks_unknown_kid_triggers_rate_limit_without_hammering_upstream() {
    let key1 = EcTestKey::generate("stable-k1");
    let unknown_key = EcTestKey::generate("attacker-unknown-kid");
    let jwks_body = json!({ "keys": [key1.jwk.clone()] });
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = calls.clone();
    let fake = HttpFake::new().route(Method::GET, TEST_JWKS_URI, move |_| {
        calls_ref.fetch_add(1, Ordering::SeqCst);
        FakeResponse::json(&jwks_body)
    });
    let config =
        OAuthClientConfig::default().with_jwks_min_refresh_interval(Duration::from_secs(60));
    let client = OAuthClient::with_config(HttpClient::fake(&fake), config);
    let provider = oidc_provider_with_jwks();
    let now = now_unix();
    let valid_token = key1.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": TEST_CLIENT_ID,
        "exp": now + 600
    }));
    let unknown_token = unknown_key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": TEST_CLIENT_ID,
        "exp": now + 600
    }));

    client
        .verify_id_token(&provider, &valid_token, None)
        .await
        .unwrap();
    let limited = client
        .verify_id_token(&provider, &unknown_token, None)
        .await
        .unwrap_err();
    assert!(matches!(limited, OAuthError::JwksRateLimited));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
