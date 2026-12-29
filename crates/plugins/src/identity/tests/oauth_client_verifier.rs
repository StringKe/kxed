//! `OAuthClientVerifier` 对假提供商换码：身份只取自提供商的响应，换码或验签失败都不签发会话。

use super::fake_verifiers::{authenticated, oauth_callback};
use super::{TestIdentityHarness, default_test_config, shared_clock_guard, test_keyring};
use crate::auth::{OAuthClient, OAuthProviderConfig};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use crate::identity::error::IdentityError;
use crate::identity::factors::OAuthClientVerifier;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::IdentityType;
use crate::identity::service::IdentityService;
use crate::identity::types::{IssueSessionOptions, LoginOutcome};
use kxed_core::SecretString;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

const PROVIDER: &str = "oidc:acme";
const OWNER_EMAIL: &str = "owner@example.com";

/// 只接受授权码 `good` 的提供商，UserInfo 里带一个已验证邮箱。
fn upstream() -> HttpFake {
    HttpFake::new()
        .route(Method::POST, "https://acme.example/token", |request| {
            let form: HashMap<String, String> = form_urlencoded::parse(request.body())
                .into_owned()
                .collect();
            assert!(form["code_verifier"].len() >= 43);
            if form["code"] != "good" {
                return FakeResponse::json(&json!({ "error": "invalid_grant" })).with_status(400);
            }
            FakeResponse::json(&json!({ "access_token": "access-1", "token_type": "Bearer" }))
        })
        .route(Method::GET, "https://acme.example/userinfo", |_| {
            FakeResponse::json(&json!({
                "sub": "acme-7",
                "name": "Acme User",
                "email": OWNER_EMAIL,
                "email_verified": true
            }))
        })
        .route(Method::POST, "https://oauth2.googleapis.com/token", |_| {
            FakeResponse::json(&json!({
                "access_token": "access-2",
                "token_type": "Bearer",
                "id_token": "header.payload.sig"
            }))
        })
}

fn acme() -> OAuthProviderConfig {
    OAuthProviderConfig::oauth2(
        PROVIDER,
        "client-1",
        Some(SecretString::from("secret-1")),
        "https://acme.example/authorize",
        "https://acme.example/token",
        "https://app.example.test/callback",
    )
    .with_userinfo_url("https://acme.example/userinfo")
}

fn google() -> OAuthProviderConfig {
    OAuthProviderConfig::google(
        "client-2",
        Some(SecretString::from("secret-2")),
        Some("https://app.example.test/callback".to_owned()),
    )
}

/// 与 `h` 共用存储、改用默认验证器的服务。
fn service(h: &TestIdentityHarness, verifier: OAuthClientVerifier) -> IdentityService {
    IdentityService::new(
        h.store.clone(),
        default_test_config(),
        test_keyring(b"kxed-identity-test-primary-key!!"),
    )
    .unwrap()
    .with_oauth_verifier(Arc::new(verifier))
}

async fn login(
    service: &IdentityService,
    provider: &str,
    code: &str,
) -> Result<LoginOutcome, IdentityError> {
    let start = service
        .oauth_factor()
        .begin_authorization(provider, "member", None, None)
        .unwrap();
    service
        .complete_oauth_login(
            provider,
            oauth_callback(start, code),
            IssueSessionOptions::default(),
            RiskCtx::default(),
        )
        .await
}

fn verifier() -> OAuthClientVerifier {
    OAuthClientVerifier::new(OAuthClient::new(HttpClient::fake(&upstream())))
}

#[tokio::test]
async fn oauth_client_verifier_signs_in_the_subject_the_provider_returns() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    let (owner, _) = h
        .register_email("member", OWNER_EMAIL, "Pass#202612", true)
        .await
        .unwrap();

    let untrusted = service(&h, verifier().with_provider(acme()));
    let session = authenticated(login(&untrusted, PROVIDER, "good").await.unwrap());
    assert_ne!(
        session.user.id, owner.id,
        "an email the app does not trust must not link accounts"
    );
    let identities = h
        .store
        .list_identities_by_user(session.user.id, None)
        .await
        .unwrap();
    assert_eq!(
        identities[0].identity_type,
        IdentityType::Oidc("acme".to_owned())
    );
    assert_eq!(identities[0].identifier_raw.as_deref(), Some("acme-7"));

    let h = TestIdentityHarness::memory();
    let (owner, _) = h
        .register_email("member", OWNER_EMAIL, "Pass#202612", true)
        .await
        .unwrap();
    let trusted = service(&h, verifier().with_email_trusted_provider(acme()));
    let session = authenticated(login(&trusted, PROVIDER, "good").await.unwrap());
    assert_eq!(session.user.id, owner.id);
}

#[tokio::test]
async fn oauth_client_verifier_rejects_bad_codes_bad_id_tokens_and_unknown_providers() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    let service = service(&h, verifier().with_provider(acme()).with_provider(google()));
    let bad_code = login(&service, PROVIDER, "bad").await;
    assert!(matches!(bad_code, Err(IdentityError::Unauthenticated(_))));
    let bad_id_token = login(&service, "google", "good").await;
    assert!(matches!(
        bad_id_token,
        Err(IdentityError::Unauthenticated(_))
    ));
    let unknown = login(&service, "oidc:other", "good").await;
    assert!(matches!(unknown, Err(IdentityError::FeatureDisabled(_))));
}
