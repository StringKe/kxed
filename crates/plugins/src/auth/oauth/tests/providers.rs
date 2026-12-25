use super::support::{EcTestKey, now_unix};
use crate::auth::jwt::crypto::jsonwebtoken::{
    Algorithm, DecodingKey, Validation, decode, decode_header,
};
use crate::auth::oauth::{
    APPLE_ISSUER, AppleClientSecretConfig, OAuthAuthorizationOptions, OAuthClient, OAuthError,
    OAuthProviderConfig, generate_apple_client_secret_at, parse_apple_form_post_user,
};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::{ExposeSecret, SecretString};
use ring::rand::SystemRandom;
use ring::signature::{self, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

fn build_pem(label: &str, der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----")
}

/// 构造省略 `[1] publicKey` 的真实 Apple `.p8` 风格 PKCS#8 v1 PEM，并返回对应的 65 字节未压缩公钥。
fn generate_apple_p8_without_public_key() -> (SecretString, Vec<u8>) {
    let rng = SystemRandom::new();
    let full_pkcs8 =
        EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        full_pkcs8.as_ref(),
        &rng,
    )
    .unwrap();
    let public_key = pair.public_key().as_ref().to_vec();
    // 从完整 PKCS#8 中抽取 32 字节原始私钥，封装为省略 `[1] publicKey` 的 67 字节 PKCS#8 v1。
    const MARKER: [u8; 5] = [0x02, 0x01, 0x01, 0x04, 0x20];
    let pos = full_pkcs8
        .as_ref()
        .windows(MARKER.len())
        .position(|w| w == MARKER)
        .unwrap();
    let scalar = &full_pkcs8.as_ref()[pos + MARKER.len()..pos + MARKER.len() + 32];
    let mut minimal_pkcs8 = vec![
        0x30, 0x41, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
        0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x27, 0x30, 0x25,
        0x02, 0x01, 0x01, 0x04, 0x20,
    ];
    minimal_pkcs8.extend_from_slice(scalar);
    // 确认 ring 原生拒绝无公钥 PKCS#8，从而实证我们的归一化路径生效。
    assert!(
        EcdsaKeyPair::from_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            &minimal_pkcs8,
            &rng
        )
        .is_err()
    );
    (
        SecretString::from(build_pem("PRIVATE KEY", &minimal_pkcs8)),
        public_key,
    )
}

#[tokio::test]
async fn apple_preset_signs_es256_client_secret_from_p8_and_exchanges_code() {
    let (p8_pem, uncompressed_public) = generate_apple_p8_without_public_key();
    let apple_secret = AppleClientSecretConfig::new("TEAM123456", "KEY7890123", p8_pem)
        .with_lifetime(Duration::from_secs(600));
    let now = now_unix();

    let jwt_secret =
        generate_apple_client_secret_at("com.example.web", &apple_secret, now).unwrap();
    let header = decode_header(jwt_secret.expose_secret()).unwrap();
    assert_eq!(header.alg, Algorithm::ES256);
    assert_eq!(header.kid.as_deref(), Some("KEY7890123"));

    let decoding_key = DecodingKey::from_ec_der(&uncompressed_public);
    let mut validation = Validation::new(Algorithm::ES256);
    validation.validate_exp = false;
    validation.set_audience(&[APPLE_ISSUER]);
    validation.set_issuer(&["TEAM123456"]);
    let verified = decode::<Value>(jwt_secret.expose_secret(), &decoding_key, &validation).unwrap();
    assert_eq!(verified.claims["sub"], "com.example.web");
    assert_eq!(verified.claims["iat"], now);
    assert_eq!(verified.claims["exp"], now + 600);

    // 验证 OAuthClient::exchange_code 自动在表单中注入动态签发的 ES256 client_secret。
    let pub_for_route = uncompressed_public.clone();
    let fake = HttpFake::new().route(
        Method::POST,
        "https://appleid.apple.com/auth/token",
        move |request| {
            let form: HashMap<String, String> = form_urlencoded::parse(request.body())
                .into_owned()
                .collect();
            assert_eq!(
                form.get("client_id").map(String::as_str),
                Some("com.example.web")
            );
            let sent_secret = form.get("client_secret").expect("must send dynamic JWT");
            let mut val = Validation::new(Algorithm::ES256);
            val.validate_exp = false;
            val.set_audience(&[APPLE_ISSUER]);
            val.set_issuer(&["TEAM123456"]);
            let decoded =
                decode::<Value>(sent_secret, &DecodingKey::from_ec_der(&pub_for_route), &val)
                    .expect("sent client_secret must be a valid ES256 JWT");
            assert_eq!(decoded.claims["sub"], "com.example.web");
            FakeResponse::json(&json!({
                "access_token": "apple-access-token",
                "token_type": "Bearer",
                "id_token": "apple.id.token"
            }))
        },
    );
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let provider = OAuthProviderConfig::apple(
        "com.example.web",
        Some(apple_secret),
        Some("https://app.example.com/auth/apple/callback".to_owned()),
    );
    let started = client
        .begin_authorization(
            &provider,
            OAuthAuthorizationOptions::new().with_extra_query("response_mode", "form_post"),
        )
        .unwrap();
    let state = started.pending.state.clone();
    let tokens = client
        .exchange_code(&provider, "apple-auth-code", &state, started.pending)
        .await
        .unwrap();
    assert_eq!(tokens.access_token.expose_secret(), "apple-access-token");
    fake.assert_sent_count(1);
}

#[tokio::test]
async fn apple_id_token_supports_string_boolean_claims_and_form_post_user_helper() {
    let key = EcTestKey::generate("apple-k1");
    let jwks_body = json!({ "keys": [key.jwk.clone()] });
    let fake = HttpFake::new().route(
        Method::GET,
        "https://appleid.apple.com/auth/keys",
        move |_| FakeResponse::json(&jwks_body),
    );
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let apple = OAuthProviderConfig::apple("com.example.ios", None, None);
    let now = now_unix();

    let token = key.sign(&json!({
        "iss": APPLE_ISSUER,
        "sub": "001234.abcdef",
        "aud": "com.example.ios",
        "exp": now + 600,
        "email": "hidden@privaterelay.appleid.com",
        "email_verified": "true",
        "is_private_email": "true"
    }));
    let claims = client.verify_id_token(&apple, &token, None).await.unwrap();
    assert!(claims.email_verified);
    assert_eq!(claims.is_private_email(), Some(true));

    // 字符串 "false" 或非布尔字符串不可被误判为已验证。
    let unverified_token = key.sign(&json!({
        "iss": APPLE_ISSUER,
        "sub": "001234.unverified",
        "aud": "com.example.ios",
        "exp": now + 600,
        "email": "user@example.com",
        "email_verified": "yes",
        "is_private_email": "false"
    }));
    let unverified = client
        .verify_id_token(&apple, &unverified_token, None)
        .await
        .unwrap();
    assert!(!unverified.email_verified);
    assert_eq!(unverified.is_private_email(), Some(false));

    // 解析 Apple form_post 首次回调 user JSON 并补充姓名（不提升未验证邮箱状态）。
    let parsed = parse_apple_form_post_user(
        r#"{"name":{"firstName":"Jane","middleName":"Q","lastName":"Doe"},"email":"jane@example.com"}"#,
    )
    .unwrap();
    assert_eq!(parsed.display_name().as_deref(), Some("Jane Q Doe"));
    let mut profile = unverified.to_identity_profile("apple");
    parsed.apply_to_profile(&mut profile);
    assert_eq!(profile.display_name.as_deref(), Some("Jane Q Doe"));
    assert!(!profile.email_verified);

    assert!(matches!(
        parse_apple_form_post_user(""),
        Err(OAuthError::InvalidInput { .. })
    ));
    assert!(matches!(
        parse_apple_form_post_user("{bad-json"),
        Err(OAuthError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn facebook_preset_parses_nested_picture_and_verifies_limited_login_oidc() {
    let key = EcTestKey::generate("fb-limited-k1");
    let jwks_body = json!({ "keys": [key.jwk.clone()] });
    let fake = HttpFake::new()
        .route(
            Method::GET,
            "https://graph.facebook.com/me?fields=id,name,email,picture.type(large)",
            |_| {
                FakeResponse::json(&json!({
                    "id": "101581234567890",
                    "name": "Grace Hopper",
                    "email": "grace@example.com",
                    "picture": {
                        "data": {
                            "height": 200,
                            "is_silhouette": false,
                            "url": "https://platform-lookaside.fbsbx.com/avatar/grace.jpg",
                            "width": 200
                        }
                    }
                }))
            },
        )
        .route(
            Method::GET,
            "https://www.facebook.com/.well-known/oauth/openid/jwks/",
            move |_| FakeResponse::json(&jwks_body),
        );
    let client = OAuthClient::new(HttpClient::fake(&fake));
    let facebook = OAuthProviderConfig::facebook(
        "fb-app-123",
        Some(SecretString::from("fb-secret")),
        Some("https://app.example.com/auth/facebook/callback".to_owned()),
    );

    let info = client
        .fetch_userinfo(&facebook, &SecretString::from("fb-access-tok"))
        .await
        .unwrap();
    let profile = info.to_identity_profile("facebook");
    assert_eq!(profile.external_sub, "101581234567890");
    assert_eq!(profile.display_name.as_deref(), Some("Grace Hopper"));
    assert_eq!(
        profile.avatar_url.as_deref(),
        Some("https://platform-lookaside.fbsbx.com/avatar/grace.jpg")
    );
    assert!(!profile.email_verified);

    // Facebook Limited Login OIDC ID Token 直接通过同一预设验签。
    let now = now_unix();
    let limited_token = key.sign(&json!({
        "iss": "https://www.facebook.com",
        "sub": "fb-limited-sub-77",
        "aud": "fb-app-123",
        "exp": now + 600,
        "nonce": "fb-nonce-1",
        "name": "Grace Limited",
        "picture": "https://platform-lookaside.fbsbx.com/limited.jpg"
    }));
    let claims = client
        .verify_id_token(&facebook, &limited_token, Some("fb-nonce-1"))
        .await
        .unwrap();
    assert_eq!(claims.subject, "fb-limited-sub-77");
    assert_eq!(claims.name.as_deref(), Some("Grace Limited"));
    assert_eq!(
        claims.picture.as_deref(),
        Some("https://platform-lookaside.fbsbx.com/limited.jpg")
    );
}

#[test]
fn apple_rejects_out_of_range_private_scalars_before_signing() {
    for byte in [0, u8::MAX] {
        let mut der = vec![0x30, 0x25, 0x02, 0x01, 0x01, 0x04, 0x20];
        der.extend_from_slice(&[byte; 32]);
        let pem = SecretString::from(build_pem("EC PRIVATE KEY", &der));
        let config = AppleClientSecretConfig::new("TEAM123456", "KEY7890123", pem);
        assert!(matches!(
            generate_apple_client_secret_at("com.example.web", &config, now_unix()),
            Err(OAuthError::InvalidConfig { reason }) if reason == "Apple P-256 private key scalar must be in 1..n"
        ));
    }
}
