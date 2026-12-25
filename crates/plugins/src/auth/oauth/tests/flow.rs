use crate::auth::oauth::{
    OAuthAuthorizationOptions, OAuthClient, OAuthError, OAuthProviderConfig, pkce_s256_challenge,
};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use kxed_core::{ExposeSecret, SecretString};
use serde_json::json;
use std::collections::HashMap;
use url::Url;

fn google_provider() -> OAuthProviderConfig {
    OAuthProviderConfig::google(
        "client-google-123",
        Some(SecretString::from("super-secret-value")),
        Some("https://app.example.com/auth/google/callback".to_owned()),
    )
}

#[test]
fn pkce_s256_challenge_matches_rfc_7636_vector() {
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    assert_eq!(pkce_s256_challenge(verifier), expected);
}

#[test]
fn authorization_start_includes_pkce_state_nonce_and_blocks_reserved_overrides() {
    let fake = HttpFake::new();
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = google_provider();

    let first = client
        .begin_authorization(
            &provider,
            OAuthAuthorizationOptions::new()
                .with_extra_query("prompt", "consent")
                .with_extra_query("access_type", "offline"),
        )
        .unwrap();
    let second = client
        .begin_authorization(&provider, OAuthAuthorizationOptions::new())
        .unwrap();

    assert_ne!(first.pending.state, second.pending.state);
    assert_ne!(first.pending.nonce, second.pending.nonce);
    assert_ne!(first.pending.code_verifier, second.pending.code_verifier);
    assert!(first.pending.state.len() >= 43);

    let parsed = Url::parse(&first.authorization_url).unwrap();
    let query: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    let verifier = first.pending.code_verifier.as_deref().unwrap();
    assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(
        query.get("client_id").map(String::as_str),
        Some("client-google-123")
    );
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some("https://app.example.com/auth/google/callback")
    );
    assert_eq!(query.get("state"), Some(&first.pending.state));
    assert_eq!(query.get("nonce"), first.pending.nonce.as_ref());
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert_eq!(
        query.get("code_challenge").map(String::as_str),
        Some(pkce_s256_challenge(verifier).as_str())
    );
    assert_eq!(query.get("prompt").map(String::as_str), Some("consent"));
    assert_eq!(
        query.get("access_type").map(String::as_str),
        Some("offline")
    );

    let overridden = client.begin_authorization(
        &provider,
        OAuthAuthorizationOptions::new().with_extra_query("state", "attacker-state"),
    );
    assert!(matches!(overridden, Err(OAuthError::InvalidInput { .. })));
}

/// 换 token 要能放进 `tokio::spawn` 与 HTTP handler：future 必须是 `Send`，编译通过即合同成立。
#[test]
fn code_exchange_future_is_send() {
    fn assert_send<T: Send>(_: T) {}
    let client = OAuthClient::new(HttpClient::fake(&HttpFake::new()));
    let provider = google_provider();
    let started = client
        .begin_authorization(&provider, OAuthAuthorizationOptions::new())
        .unwrap();
    let state = started.pending.state.clone();
    assert_send(client.exchange_code(&provider, "code", &state, started.pending));
}

#[tokio::test]
async fn code_exchange_sends_pkce_verifier_and_parses_tokens() {
    let fake = HttpFake::new().route(
        Method::POST,
        "https://oauth2.googleapis.com/token",
        |request| {
            let form: HashMap<String, String> = form_urlencoded::parse(request.body())
                .into_owned()
                .collect();
            assert_eq!(
                form.get("grant_type").map(String::as_str),
                Some("authorization_code")
            );
            assert_eq!(form.get("code").map(String::as_str), Some("auth-code-999"));
            assert_eq!(
                form.get("client_id").map(String::as_str),
                Some("client-google-123")
            );
            assert_eq!(
                form.get("client_secret").map(String::as_str),
                Some("super-secret-value")
            );
            assert!(
                form.get("code_verifier")
                    .is_some_and(|value| value.len() >= 43)
            );
            FakeResponse::json(&json!({
                "access_token": "ya29.access-token",
                "token_type": "Bearer",
                "expires_in": 3599,
                "refresh_token": "1//refresh-token",
                "id_token": "header.payload.sig",
                "scope": "openid email profile"
            }))
        },
    );
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = google_provider();
    let started = client
        .begin_authorization(&provider, OAuthAuthorizationOptions::new())
        .unwrap();
    let returned_state = started.pending.state.clone();
    let expected_verifier = started.pending.code_verifier.clone().unwrap();

    let tokens = client
        .exchange_code(&provider, "auth-code-999", &returned_state, started.pending)
        .await
        .unwrap();

    assert_eq!(tokens.access_token.expose_secret(), "ya29.access-token");
    assert_eq!(tokens.token_type, "Bearer");
    assert_eq!(tokens.expires_in, Some(3599));
    assert_eq!(
        tokens
            .refresh_token
            .as_ref()
            .map(ExposeSecret::expose_secret),
        Some("1//refresh-token")
    );
    assert_eq!(
        tokens.id_token.as_ref().map(ExposeSecret::expose_secret),
        Some("header.payload.sig")
    );
    fake.assert_sent_count(1);
    let sent_form: HashMap<String, String> = form_urlencoded::parse(fake.sent()[0].body())
        .into_owned()
        .collect();
    assert_eq!(
        sent_form.get("code_verifier").map(String::as_str),
        Some(expected_verifier.as_str())
    );
}

#[tokio::test]
async fn code_exchange_rejects_tampered_state_and_expired_pending_before_http() {
    let fake = HttpFake::new();
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = google_provider();

    let started = client
        .begin_authorization(&provider, OAuthAuthorizationOptions::new())
        .unwrap();
    let mut tampered_state = started.pending.state.clone();
    tampered_state.pop();
    tampered_state.push(if started.pending.state.ends_with('a') {
        'b'
    } else {
        'a'
    });
    let mismatch = client
        .exchange_code(
            &provider,
            "code-1",
            &tampered_state,
            started.pending.clone(),
        )
        .await;
    assert!(matches!(mismatch, Err(OAuthError::StateMismatch)));

    let mut wrong_provider = started.pending.clone();
    wrong_provider.provider = "github".to_owned();
    let wrong_provider_err = client
        .exchange_code(&provider, "code-1", &started.pending.state, wrong_provider)
        .await;
    assert!(matches!(wrong_provider_err, Err(OAuthError::StateMismatch)));

    let mut expired = started.pending;
    expired.created_at -= 3600;
    expired.expires_at = expired.created_at + 60;
    let state = expired.state.clone();
    let expired_err = client
        .exchange_code(&provider, "code-1", &state, expired)
        .await;
    assert!(matches!(expired_err, Err(OAuthError::StateExpired)));
    fake.assert_nothing_sent();
}

#[tokio::test]
async fn code_exchange_maps_upstream_oauth_error_body_to_provider_error() {
    let fake = HttpFake::new().route(Method::POST, "https://oauth2.googleapis.com/token", |_| {
        FakeResponse::json(&json!({
            "error": "invalid_grant",
            "error_description": "authorization code already consumed"
        }))
        .with_status(400)
    });
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = google_provider();
    let started = client
        .begin_authorization(&provider, OAuthAuthorizationOptions::new())
        .unwrap();
    let state = started.pending.state.clone();

    let error = client
        .exchange_code(&provider, "reused-code", &state, started.pending)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        OAuthError::ProviderError { ref error, .. } if error == "invalid_grant"
    ));
}

#[tokio::test]
async fn pure_oauth2_userinfo_fetches_profile_with_strict_email_verified_default() {
    let fake = HttpFake::new().route(Method::GET, "https://api.github.com/user", |request| {
        assert_eq!(
            request.header("authorization"),
            Some("Bearer gho_test_token")
        );
        FakeResponse::json(&json!({
            "id": 424242,
            "login": "octocat",
            "name": "The Octocat",
            "email": "octocat@example.com",
            "avatar_url": "https://avatars.example.com/u/424242"
        }))
    });
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = OAuthProviderConfig::oauth2(
        "github",
        "gh-client",
        Some(SecretString::from("gh-secret")),
        "https://github.com/login/oauth/authorize",
        "https://github.com/login/oauth/access_token",
        "https://app.example.com/auth/github/callback",
    )
    .with_userinfo_url("https://api.github.com/user")
    .with_scopes(["read:user", "user:email"]);

    let info = client
        .fetch_userinfo(&provider, &SecretString::from("gho_test_token"))
        .await
        .unwrap();
    let profile = info.to_identity_profile("github");
    assert_eq!(profile.provider, "github");
    assert_eq!(profile.external_sub, "424242");
    assert_eq!(profile.username.as_deref(), Some("octocat"));
    assert_eq!(profile.email.as_deref(), Some("octocat@example.com"));
    assert!(!profile.email_verified);
}
