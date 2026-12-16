use super::support::{
    basic_auth, build_harness, generate_p256_pkcs8_pem, send_form, send_get, DemoSubjectSource,
    TEST_RSA_PEM,
};
use crate::auth::oauth::pkce_s256_challenge;
use crate::auth::provider::crypto::{hash_secret, now_unix_secs};
use crate::auth::provider::{
    AppCtxOAuthProvider, MemoryOAuthProviderStore, OAuthProviderConfig, OAuthProviderPlugin,
    OAuthProviderService, OAuthProviderStore, OAuthResourceConfig, OAuthResourceLayer,
    OAuthResourceVerifier, OAuthSubjectSource, SigningKey, SigningKeySet, StoredAuthCode,
    StoredToken, StoredTokenKind,
};
use axum::http::header::LOCATION;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessLocalSurface};
use serde_json::{json, Value};
use std::sync::Arc;
use url::Url;

#[tokio::test]
async fn plugin_disabled_has_zero_routes_zero_state_and_no_process_local_warning() {
    let config = ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(config.clone(), Vec::new());
    let plugin = OAuthProviderPlugin::new(DemoSubjectSource::default());
    plugin.check_config(&probe).unwrap();
    assert!(plugin.process_local_surfaces(&probe).unwrap().is_empty());
    assert!(plugin.routes(&config).unwrap().is_empty());

    let mut running = PluginHarness::new()
        .plugin(plugin)
        .boot()
        .await
        .expect("disabled plugin must boot cleanly without signing keys");
    assert!(running.app().oauth_provider().is_err());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn plugin_enabled_boots_registers_routes_and_reports_process_local_memory() {
    let ec_pem = generate_p256_pkcs8_pem();
    let key = SigningKey::from_ec_p256_pem(Some("ec-live".to_owned()), &ec_pem).unwrap();
    let keys = SigningKeySet::new(key, vec![]).unwrap();

    // 缺少密钥且未通过 with_signing_keys 注入时，check_config 必须快速失败。
    let enabled_cfg = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(enabled_cfg.clone(), Vec::new());
    let missing_keys_plugin = OAuthProviderPlugin::new(DemoSubjectSource::default());
    assert!(missing_keys_plugin.check_config(&probe).is_err());

    let plugin =
        OAuthProviderPlugin::new(DemoSubjectSource::default()).with_signing_keys(keys.clone());
    plugin.check_config(&probe).unwrap();
    let locals = plugin.process_local_surfaces(&probe).unwrap();
    assert_eq!(locals.len(), 1);
    assert_eq!(locals[0].surface, ProcessLocalSurface::Auth);
    assert!(plugin.routes(&enabled_cfg).unwrap().len() >= 10);

    let mut running = PluginHarness::new()
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com"
            }),
        )
        .plugin(OAuthProviderPlugin::new(DemoSubjectSource::default()).with_signing_keys(keys))
        .boot()
        .await
        .expect("enabled plugin must boot cleanly");
    let svc = running.app().oauth_provider().expect("service registered");
    assert_eq!(svc.config().issuer, "https://idp.example.com");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn pkce_mismatch_client_auth_failure_and_invalid_csrf_are_rejected() {
    let h = build_harness(None, |_| {}).await;
    let verifier = "correct-verifier-0123456789abcdefghijklmnopqrstuvwxyz";
    let challenge = pkce_s256_challenge(verifier);
    let cb = "https://app.example.com/callback";

    let (st, headers, _) = send_get(
        &h.router,
        &format!(
            "/oauth2/authorize?response_type=code&client_id=web-app&redirect_uri={cb}&scope=openid&code_challenge={challenge}&code_challenge_method=S256"
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::SEE_OTHER);
    let code = Url::parse(headers.get(LOCATION).unwrap().to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    // 1. 错误的客户端密钥返 401 invalid_client。
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "wrong-secret")),
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", cb),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "invalid_client"
    );

    // 2. Basic 与表单携带不同 client_id 返 401。
    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("client_id", "consent-app"),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", cb),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 3. 错误的 code_verifier 返 400 invalid_grant。
    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", cb),
            (
                "code_verifier",
                "wrong-verifier-0123456789abcdefghijklmnopqrstuvwxyz",
            ),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "invalid_grant"
    );

    // 4. 非法 CSRF 令牌提交同意页与设备确认页均返 400。
    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/consent",
        None,
        &[("csrf_token", "forged.csrf.token"), ("decision", "approve")],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _, _) = send_form(
        &h.router,
        "/oauth2/device",
        None,
        &[
            ("csrf_token", "forged.csrf.token"),
            ("user_code", "ABCD-EFGH"),
            ("decision", "approve"),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn expired_auth_code_and_expired_refresh_token_are_rejected() {
    let store = Arc::new(MemoryOAuthProviderStore::new());
    let h = build_harness(
        Some(Arc::clone(&store) as Arc<dyn OAuthProviderStore>),
        |_| {},
    )
    .await;
    let now = now_unix_secs().unwrap();
    let verifier = "expired-code-verifier-0123456789abcdefghijklmnopqrstuv";
    let challenge = pkce_s256_challenge(verifier);

    // 写入一条已过期的授权码记录。
    let expired_code = "kxac_expired_test_code";
    store
        .save_auth_code(StoredAuthCode {
            code_hash: hash_secret(expired_code),
            grant_id: "grant_expired".to_owned(),
            client_id: "web-app".to_owned(),
            subject: "emp_1001".to_owned(),
            sid: Some("sess_expired".to_owned()),
            redirect_uri: "https://app.example.com/callback".to_owned(),
            scope: "openid".to_owned(),
            code_challenge: challenge,
            code_challenge_method: "S256".to_owned(),
            nonce: None,
            auth_time: now - 300,
            acr: None,
            amr: vec![],
            tenant: None,
            expires_at: now - 10,
            consumed_at: None,
        })
        .await
        .unwrap();

    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", "authorization_code"),
            ("code", expired_code),
            ("redirect_uri", "https://app.example.com/callback"),
            ("code_verifier", verifier),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "invalid_grant"
    );

    // 写入一条已过期的 refresh_token 记录。
    let expired_rt = "kxrt_expired_test_token";
    store
        .save_token(StoredToken {
            token_hash: hash_secret(expired_rt),
            token_kind: StoredTokenKind::Refresh,
            grant_id: "grant_expired_rt".to_owned(),
            family_id: "fam_expired".to_owned(),
            parent_token_hash: None,
            client_id: "web-app".to_owned(),
            subject: Some("emp_1001".to_owned()),
            sid: None,
            scope: "openid offline_access".to_owned(),
            audience: vec!["https://api.example.com/mcp".to_owned()],
            auth_time: Some(now - 7200),
            acr: None,
            amr: vec![],
            tenant: None,
            issued_at: now - 7200,
            expires_at: now - 5,
            consumed_at: None,
            revoked_at: None,
        })
        .await
        .unwrap();

    let (st, _, body) = send_form(
        &h.router,
        "/oauth2/token",
        Some(&basic_auth("web-app", "web-secret")),
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", expired_rt),
        ],
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "invalid_grant"
    );
}

#[tokio::test]
async fn es256_signing_key_rotation_verifies_old_rs256_and_rejects_wrong_audience() {
    let rsa_old = SigningKey::from_rsa_pem(Some("rsa-old".to_owned()), TEST_RSA_PEM).unwrap();
    let ec_pem = generate_p256_pkcs8_pem();
    let ec_new = SigningKey::from_ec_p256_pem(Some("ec-current".to_owned()), &ec_pem).unwrap();

    // 先用旧 RSA 密钥签发一枚 JWT，再切换到 ES256 主密钥 + RSA 旧密钥验签集。
    let old_set = SigningKeySet::new(rsa_old.clone(), vec![]).unwrap();
    let now = now_unix_secs().unwrap();
    let old_jwt = old_set
        .sign_jwt(
            "at+jwt",
            &json!({
                "iss": "https://idp.example.com",
                "sub": "emp_1001",
                "aud": ["https://api.example.com/mcp"],
                "exp": now + 300,
                "iat": now,
                "jti": "jti_old_1",
                "client_id": "web-app",
                "scope": "mcp:read"
            }),
        )
        .unwrap();

    let rotated = SigningKeySet::new(ec_new, vec![rsa_old]).unwrap();
    let (_, verified): (_, Value) = rotated
        .verifying_set()
        .verify_jwt(&old_jwt, Some("at+jwt"))
        .unwrap();
    assert_eq!(verified["sub"], "emp_1001");

    // 用 ES256 主密钥签发的新 JWT 也应能被自己验签。
    let new_jwt = rotated
        .sign_jwt(
            "at+jwt",
            &json!({
                "iss": "https://idp.example.com",
                "sub": "emp_1001",
                "aud": ["https://other-api.example.com"],
                "exp": now + 300,
                "iat": now,
                "jti": "jti_new_1",
                "client_id": "web-app",
                "scope": "mcp:read"
            }),
        )
        .unwrap();
    let header = jsonwebtoken::decode_header(&new_jwt).unwrap();
    assert_eq!(header.alg, jsonwebtoken::Algorithm::ES256);
    assert_eq!(header.kid.as_deref(), Some("ec-current"));

    // 资源服务器要求 audience = https://api.example.com/mcp，应拒绝 aud 不匹配的 JWT。
    let cfg = OAuthProviderConfig {
        enabled: true,
        issuer: "https://idp.example.com".to_owned(),
        ..Default::default()
    };
    let service = Arc::new(
        OAuthProviderService::new(
            cfg,
            rotated,
            Arc::new(MemoryOAuthProviderStore::new()),
            DemoSubjectSource::with_alice() as Arc<dyn OAuthSubjectSource>,
        )
        .unwrap(),
    );
    let verifier = OAuthResourceVerifier::from_service(
        &service,
        OAuthResourceConfig::new("https://idp.example.com", "https://api.example.com/mcp"),
    );
    let protected = Router::new()
        .route("/protected", get(|| async { "ok" }))
        .layer(OAuthResourceLayer::new(verifier));

    let (st, _, _) = send_get(&protected, "/protected", Some(&new_jwt)).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}
