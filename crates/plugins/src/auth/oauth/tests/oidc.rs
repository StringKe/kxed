use super::support::{
    now_unix, oidc_provider_with_jwks, EcTestKey, TEST_CLIENT_ID, TEST_ISSUER, TEST_JWKS_URI,
};
use crate::auth::jwt::crypto::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use crate::auth::oauth::{OAuthClient, OAuthError, OAuthProviderConfig};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn oidc_discovery_and_es256_id_token_verify_via_cached_jwks() {
    let key = EcTestKey::generate("es256-k1");
    let jwks_body = json!({ "keys": [key.jwk.clone()] });
    let discovery_hits = Arc::new(AtomicUsize::new(0));
    let jwks_hits = Arc::new(AtomicUsize::new(0));
    let d_hits = discovery_hits.clone();
    let j_hits = jwks_hits.clone();
    let fake = HttpFake::new()
        .route(
            Method::GET,
            "https://idp.example.com/.well-known/openid-configuration",
            move |_| {
                d_hits.fetch_add(1, Ordering::SeqCst);
                FakeResponse::json(&json!({
                    "issuer": TEST_ISSUER,
                    "authorization_endpoint": "https://idp.example.com/authorize",
                    "token_endpoint": "https://idp.example.com/token",
                    "userinfo_endpoint": "https://idp.example.com/userinfo",
                    "jwks_uri": TEST_JWKS_URI
                }))
            },
        )
        .route(Method::GET, TEST_JWKS_URI, move |_| {
            j_hits.fetch_add(1, Ordering::SeqCst);
            FakeResponse::json(&jwks_body)
        });
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = OAuthProviderConfig::oidc("custom", TEST_ISSUER, TEST_CLIENT_ID, None, None);
    let now = now_unix();
    let token = key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "ext-user-7",
        "aud": TEST_CLIENT_ID,
        "exp": now + 600,
        "iat": now,
        "nonce": "nonce-abc-123",
        "email": "alice@example.com",
        "email_verified": true,
        "name": "Alice"
    }));

    let first = client
        .verify_id_token(&provider, &token, Some("nonce-abc-123"))
        .await
        .unwrap();
    let second = client
        .verify_id_token(&provider, &token, Some("nonce-abc-123"))
        .await
        .unwrap();

    assert_eq!(first.subject, "ext-user-7");
    assert_eq!(first.email.as_deref(), Some("alice@example.com"));
    assert!(first.email_verified);
    assert_eq!(first, second);
    assert_eq!(discovery_hits.load(Ordering::SeqCst), 1);
    assert_eq!(jwks_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn id_token_rejects_bad_iss_aud_nonce_exp_nbf_and_alg_none() {
    let key = EcTestKey::generate("check-k1");
    let jwks_body = json!({ "keys": [key.jwk.clone()] });
    let fake = HttpFake::new().route(Method::GET, TEST_JWKS_URI, move |_| {
        FakeResponse::json(&jwks_body)
    });
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = oidc_provider_with_jwks();
    let now = now_unix();

    let wrong_iss = key.sign(&json!({
        "iss": "https://evil.example.com",
        "sub": "u-1",
        "aud": TEST_CLIENT_ID,
        "exp": now + 600
    }));
    assert!(matches!(
        client.verify_id_token(&provider, &wrong_iss, None).await,
        Err(OAuthError::InvalidToken { .. })
    ));

    let wrong_aud = key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": "other-client",
        "exp": now + 600
    }));
    assert!(matches!(
        client.verify_id_token(&provider, &wrong_aud, None).await,
        Err(OAuthError::InvalidToken { .. })
    ));

    let multi_aud_without_azp = key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": [TEST_CLIENT_ID, "second-client"],
        "exp": now + 600
    }));
    assert!(matches!(
        client
            .verify_id_token(&provider, &multi_aud_without_azp, None)
            .await,
        Err(OAuthError::InvalidToken { .. })
    ));

    let wrong_nonce = key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": TEST_CLIENT_ID,
        "exp": now + 600,
        "nonce": "nonce-wrong"
    }));
    assert!(matches!(
        client
            .verify_id_token(&provider, &wrong_nonce, Some("nonce-expected"))
            .await,
        Err(OAuthError::NonceMismatch)
    ));

    let expired = key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": TEST_CLIENT_ID,
        "exp": now - 300
    }));
    assert!(matches!(
        client.verify_id_token(&provider, &expired, None).await,
        Err(OAuthError::InvalidToken { .. })
    ));

    let not_yet_valid = key.sign(&json!({
        "iss": TEST_ISSUER,
        "sub": "u-1",
        "aud": TEST_CLIENT_ID,
        "exp": now + 900,
        "nbf": now + 300
    }));
    assert!(matches!(
        client
            .verify_id_token(&provider, &not_yet_valid, None)
            .await,
        Err(OAuthError::InvalidToken { .. })
    ));

    let alg_none_header = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let alg_none_payload = URL_SAFE_NO_PAD.encode(
        json!({
            "iss": TEST_ISSUER,
            "sub": "u-1",
            "aud": TEST_CLIENT_ID,
            "exp": now + 600
        })
        .to_string(),
    );
    let alg_none_token = format!("{alg_none_header}.{alg_none_payload}.");
    assert!(matches!(
        client
            .verify_id_token(&provider, &alg_none_token, None)
            .await,
        Err(OAuthError::InvalidToken { .. })
    ));

    let hmac_token = encode(
        &Header::new(Algorithm::HS256),
        &json!({
            "iss": TEST_ISSUER,
            "sub": "u-1",
            "aud": TEST_CLIENT_ID,
            "exp": now + 600
        }),
        &EncodingKey::from_secret(b"0123456789abcdef0123456789abcdef").unwrap(),
    )
    .unwrap();
    assert!(matches!(
        client.verify_id_token(&provider, &hmac_token, None).await,
        Err(OAuthError::InvalidToken { .. })
    ));
}

#[tokio::test]
async fn mobile_google_id_token_and_eddsa_jwks_verify_directly() {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let x = URL_SAFE_NO_PAD.encode(pair.public_key().as_ref());
    let jwks_body = json!({
        "keys": [{
            "kty": "OKP",
            "crv": "Ed25519",
            "use": "sig",
            "alg": "EdDSA",
            "kid": "ed-mobile-1",
            "x": x
        }]
    });
    let fake = HttpFake::new().route(
        Method::GET,
        "https://www.googleapis.com/oauth2/v3/certs",
        move |_| FakeResponse::json(&jwks_body),
    );
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let google = OAuthProviderConfig::google("mobile-ios-client", None, None);
    let now = now_unix();
    let mut header = Header::new(Algorithm::EdDSA);
    header.kid = Some("ed-mobile-1".to_owned());
    let token = encode(
        &header,
        &json!({
            "iss": "accounts.google.com",
            "sub": "google-sub-9001",
            "aud": "mobile-ios-client",
            "exp": now + 600,
            "email": "mobile@example.com",
            "email_verified": true
        }),
        &EncodingKey::from_ed_der(pkcs8.as_ref()),
    )
    .unwrap();

    let claims = client.verify_id_token(&google, &token, None).await.unwrap();
    assert_eq!(claims.subject, "google-sub-9001");
    assert_eq!(claims.issuer, "accounts.google.com");
    assert!(claims.email_verified);
}

#[tokio::test]
async fn rejects_insecure_http_issuer_and_discovery_endpoints_by_default() {
    let fake = HttpFake::new().route(
        Method::GET,
        "https://evil-idp.example.com/.well-known/openid-configuration",
        |_| {
            FakeResponse::json(&json!({
                "issuer": "https://evil-idp.example.com",
                "authorization_endpoint": "https://evil-idp.example.com/auth",
                "token_endpoint": "http://169.254.169.254/latest/meta-data/",
                "jwks_uri": "https://evil-idp.example.com/jwks.json"
            }))
        },
    );
    let client = OAuthClient::new(HttpClient::fake(&fake));

    let err = client
        .discover("http://idp.example.com")
        .await
        .expect_err("plain http issuer must be rejected by default");
    assert!(matches!(err, OAuthError::InvalidConfig { .. }), "{err:?}");

    let err = client
        .discover("https://evil-idp.example.com")
        .await
        .expect_err("plain http token_endpoint in discovery must be rejected by default");
    assert!(matches!(err, OAuthError::InvalidConfig { .. }), "{err:?}");

    // 显式开启测试开关后允许 http:// 本地 mock OIDC
    let local_fake = HttpFake::new().route(
        Method::GET,
        "http://127.0.0.1:18080/.well-known/openid-configuration",
        |_| {
            FakeResponse::json(&json!({
                "issuer": "http://127.0.0.1:18080",
                "authorization_endpoint": "http://127.0.0.1:18080/auth",
                "token_endpoint": "http://127.0.0.1:18080/token",
                "jwks_uri": "http://127.0.0.1:18080/jwks.json"
            }))
        },
    );
    let local_client = OAuthClient::with_config(
        HttpClient::fake(&local_fake),
        crate::auth::oauth::OAuthClientConfig::default()
            .with_allow_insecure_http(true)
            .with_allow_private_targets(true),
    );
    let doc = local_client
        .discover("http://127.0.0.1:18080")
        .await
        .expect("explicit opt-out should allow local mock OIDC");
    assert_eq!(doc.issuer, "http://127.0.0.1:18080");
}

#[tokio::test]
async fn default_oauth_client_blocks_private_target_ssrf() {
    use crate::http_client::{HttpClientError, HttpClientPlugin};
    use kxed_core::testing::PluginHarness;

    let mut harness = PluginHarness::new()
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .expect("boot http client");
    let http = (*harness.require_state::<HttpClient>().expect("http client")).clone();
    let client = OAuthClient::new(http);

    let err = client
        .discover("https://127.0.0.1:9")
        .await
        .expect_err("loopback issuer must be blocked by only_public_targets");
    assert!(
        matches!(err, OAuthError::Http(HttpClientError::PrivateTarget { .. })),
        "expected PrivateTarget SSRF block, got: {err:?}"
    );

    harness.shutdown().await.expect("shutdown");
}
