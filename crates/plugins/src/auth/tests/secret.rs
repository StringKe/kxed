use super::support::*;
use crate::auth::{AuthConfig, AuthPolicy};
use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use jsonwebtoken::Algorithm;
use kxed_core::ConfigLoader;
use serde_json::json;
use tower::ServiceExt;

fn with_secret(secret: &[u8]) -> ConfigLoader {
    loader(AuthPolicy::Required, &[], 8_192)
        .with_override("auth.jwt.keys", json!([]))
        .unwrap()
        .with_override("auth.jwt.secret", STANDARD.encode(secret))
        .unwrap()
}

#[tokio::test]
async fn a_single_secret_verifies_hs256_tokens_without_a_keys_entry() {
    let (router, mut manager) = boot(with_secret(KEY).load().unwrap()).await;
    let signed = token(Algorithm::HS256, KEY, None);
    let response = router
        .clone()
        .oneshot(request("/private", Some(&signed)))
        .await
        .unwrap();
    let (status, body) = response_body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "alice|tenant-a|admin");
    let forged = token(
        Algorithm::HS256,
        b"another-secret-another-secret-another-secret",
        None,
    );
    let response = router
        .oneshot(request("/private", Some(&forged)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    manager.shutdown().await.unwrap();
}

#[test]
fn secret_and_keys_together_fail_with_the_fix() {
    let both = loader(AuthPolicy::Required, &[], 8_192)
        .with_override("auth.jwt.secret", STANDARD.encode(KEY))
        .unwrap()
        .load()
        .unwrap();
    let error = both
        .config::<AuthConfig>()
        .err()
        .expect("secret and keys are exclusive")
        .to_string();
    assert!(
        error.contains("jwt.secret and jwt.keys are both set"),
        "{error}"
    );
    assert!(!error.contains(&STANDARD.encode(KEY)), "{error}");
}

#[test]
fn a_short_secret_is_rejected_without_echoing_it() {
    let short = STANDARD.encode([7u8; 31]);
    let repository = with_secret(&[7u8; 31]).load().unwrap();
    let error = repository
        .config::<AuthConfig>()
        .err()
        .expect("31 bytes is below HS256")
        .to_string();
    assert!(error.contains("at least 32 bytes"), "{error}");
    assert!(!error.contains(&short), "{error}");
}
