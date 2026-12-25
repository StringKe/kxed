//! 缺口 1 回归：Fly 登录会话走到 OIDC 授权码签发、ID Token 声明核对、安全不变量与存储故障 503。

use super::{NEW_PASSWORD, PASSWORD, enroll_totp, seed_staff, staff_config, test_keyring};
use crate::auth::provider::{
    OAuthProviderError, OAuthProviderPlugin, OAuthSubjectSource, SigningKey, SigningKeySet,
};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::identity::IdentityOidcSubjects;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::model::{TenantStatus, UserStatus};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::{IdentityStore, MemoryIdentityStore, TenancyStore};
use crate::identity::tenancy::TenancyService;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, LivecellPlugin, Tenancy};
use crate::session::SessionPlugin;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_core::{GuardName, IdentitySet, RequestContext};
use serde_json::{Value, json};
use std::sync::Arc;

fn ephemeral_keys(kid: &str) -> SigningKeySet {
    let doc = ring::signature::EcdsaKeyPair::generate_pkcs8(
        &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &ring::rand::SystemRandom::new(),
    )
    .unwrap();
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(doc.as_ref())
    );
    let key = SigningKey::from_ec_p256_pem(Some(kid.to_owned()), &pem).unwrap();
    SigningKeySet::new(key, vec![]).unwrap()
}

#[tokio::test]
async fn gap1_fly_session_cookie_reaches_oidc_authorize_and_issues_code() {
    let store = Arc::new(MemoryIdentityStore::new());
    let handle = IdentityHandle::new(
        IdentityService::new(store, staff_config(false), test_keyring()).unwrap(),
    );
    seed_staff(&handle, "oidc_staff", false).await;

    let fly = FlyAccountPlugin::with_identity(handle.clone(), "staff", "/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Single);
    let accounts = fly.accounts().clone();
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(128).unwrap(), accounts)
        .with_sessions();
    let oidc_subjects =
        IdentityOidcSubjects::new(handle.clone(), "/account/login").with_realm("staff");

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.cookie.secure", json!(false))
        .config_override("fly.accounts.tenancy", "single")
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "http://127.0.0.1:8080",
                "allow_insecure_http": true,
                "scopes_supported": ["openid", "profile", "email"],
                "clients": [{
                    "client_id": "staff-app",
                    "client_name": "Staff App",
                    "client_secret": "staff-app-secret",
                    "redirect_uris": ["http://127.0.0.1:8080/cb"],
                    "grant_types": ["authorization_code"],
                    "response_types": ["code"],
                    "allowed_scopes": ["openid", "profile", "email"],
                    "skip_consent": true,
                    "access_token_format": "jwt"
                }]
            }),
        )
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(LivecellPlugin::new())
        .plugin(fly)
        .plugin(OAuthProviderPlugin::new(oidc_subjects).with_signing_keys(ephemeral_keys("g1")))
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let page = browser.get("/account/login").await;
    assert_eq!(page.status, StatusCode::OK);
    let login = browser
        .post(
            "/account/login",
            &page.csrf(),
            &[("username", "oidc_staff"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(login.status, StatusCode::SEE_OTHER);
    assert_eq!(login.location.as_deref(), Some("/admin"));

    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let authz = browser
        .get(&format!(
            "/oauth2/authorize?response_type=code&client_id=staff-app&redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Fcb&scope=openid%20profile&state=st1&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .await;
    assert_eq!(authz.status, StatusCode::SEE_OTHER);
    let loc = authz.location.as_deref().unwrap_or("");
    assert!(
        loc.starts_with("http://127.0.0.1:8080/cb?") && loc.contains("code="),
        "expected OIDC authorization code redirect, got: {loc}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn gap1_oidc_framework_session_checks_claims_stamp_watermark_tenant_and_outage() {
    let mut cfg = staff_config(false);
    cfg.enable_tenancy_tables = true;
    let store = Arc::new(MemoryIdentityStore::new());
    let handle =
        IdentityHandle::new(IdentityService::new(store.clone(), cfg, test_keyring()).unwrap());
    let tenancy = TenancyService::new(handle.clone());
    let user = seed_staff(&handle, "sec_staff", true).await;
    let actor = AuditActorStamp::system();
    tenancy
        .provision_tenant("hq", "staff", "HQ", user.id, "owner", &actor)
        .await
        .unwrap();
    let secret = enroll_totp(&handle, user.id, "sec_staff").await;

    let fly = FlyAccountPlugin::with_identity(handle.clone(), "staff", "/account", "/admin")
        .unwrap()
        .with_tenancy(Tenancy::Multi);
    let accounts = fly.accounts().clone();
    let auth = AuthPlugin::new()
        .with_store(MemoryAuthStore::new(128).unwrap(), accounts)
        .with_sessions();
    let oidc_subjects = IdentityOidcSubjects::new(handle.clone(), "/account/login")
        .with_realm("staff")
        .with_tenancy(tenancy);

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.cookie.secure", json!(false))
        .config_override("fly.accounts.tenancy", "multi")
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "http://127.0.0.1:8080",
                "allow_insecure_http": true,
                "scopes_supported": ["openid", "profile"],
                "clients": [{
                    "client_id": "sec-app",
                    "client_name": "Sec App",
                    "client_secret": "sec-app-secret",
                    "redirect_uris": ["http://127.0.0.1:8080/cb"],
                    "grant_types": ["authorization_code"],
                    "response_types": ["code"],
                    "allowed_scopes": ["openid", "profile"],
                    "skip_consent": true,
                    "access_token_format": "jwt"
                }]
            }),
        )
        .plugin(SessionPlugin::new())
        .plugin(auth)
        .plugin(LivecellPlugin::new())
        .plugin(fly)
        .plugin(
            OAuthProviderPlugin::new(oidc_subjects.clone())
                .with_signing_keys(ephemeral_keys("sec-k1")),
        )
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let lp = browser.get("/account/login").await;
    let r1 = browser
        .post(
            "/account/login",
            &lp.csrf(),
            &[("username", "sec_staff"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(r1.location.as_deref(), Some("/account/challenge"));
    let cp = browser.get("/account/challenge").await;
    let step = time::OffsetDateTime::now_utc().unix_timestamp() / 30;
    let r2 = browser
        .post(
            "/account/challenge",
            &cp.csrf(),
            &[("code", &secret.code(step))],
        )
        .await;
    assert_eq!(r2.location.as_deref(), Some("/account/password/setup"));

    // 改密前请求 /oauth2/authorize：requires_reauth=true 必须拒绝签发授权码。
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let authz_url = format!(
        "/oauth2/authorize?response_type=code&client_id=sec-app&redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Fcb&scope=openid%20profile&state=s1&code_challenge={challenge}&code_challenge_method=S256"
    );
    let pre_rot = browser.get(&authz_url).await;
    assert!(
        pre_rot
            .location
            .as_deref()
            .is_some_and(|l| l.starts_with("/account/login"))
    );

    // 改密后进入唯一租户 hq，且保留 ["pwd", "otp"]；OIDC 签发 code 并换出 ID Token。
    let sp = browser.get("/account/password/setup").await;
    let r3 = browser
        .post(
            "/account/password/setup",
            &sp.csrf(),
            &[
                ("password", NEW_PASSWORD),
                ("password_confirmation", NEW_PASSWORD),
            ],
        )
        .await;
    assert_eq!(r3.status, StatusCode::SEE_OTHER);

    let authz_ok = browser.get(&authz_url).await;
    let code = authz_ok
        .location
        .as_deref()
        .unwrap_or("")
        .split("code=")
        .nth(1)
        .and_then(|s| s.split('&').next())
        .expect("OIDC authorization code");
    let token_resp = browser
        .post(
            "/oauth2/token",
            "",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", "sec-app"),
                ("client_secret", "sec-app-secret"),
                ("code", code),
                ("redirect_uri", "http://127.0.0.1:8080/cb"),
                ("code_verifier", verifier),
            ],
        )
        .await;
    assert_eq!(token_resp.status, StatusCode::OK, "{}", token_resp.html);
    let tok: Value = serde_json::from_str(&token_resp.html).unwrap();
    let payload_b64 = tok["id_token"].as_str().unwrap().split('.').nth(1).unwrap();
    let claims: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload_b64).unwrap()).unwrap();
    assert_eq!(claims["sub"], user.id.to_string());
    assert_eq!(claims["tid"], "hq");
    assert!(claims["auth_time"].as_i64().unwrap_or(0) > 0);
    assert!(claims["sid"].as_str().is_some_and(|s| !s.is_empty()));
    let amr: Vec<&str> = claims["amr"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(amr.contains(&"pwd") && amr.contains(&"otp"), "{claims}");

    // 推进撤销水位（不换 security_stamp）：OIDC 必须拒绝旧会话。
    let mut loaded = store.find_user_by_id(user.id).await.unwrap().unwrap();
    loaded.revoked_before_at = Some(UtcTimestamp::from_unix_secs(
        UtcTimestamp::now().as_unix_secs() + 60,
    ));
    let mut loaded = store.update_user(loaded).await.unwrap();
    assert!(
        browser
            .get(&authz_url)
            .await
            .location
            .as_deref()
            .is_some_and(|l| l.starts_with("/account/login"))
    );

    // 恢复水位后停用租户：OIDC 必须拒绝该租户会话。
    loaded.revoked_before_at = None;
    store.update_user(loaded).await.unwrap();
    let mut tenant = store.find_tenant("hq").await.unwrap().unwrap();
    tenant.status = TenantStatus::Suspended;
    store.update_tenant(tenant).await.unwrap();
    assert!(
        browser
            .get(&authz_url)
            .await
            .location
            .as_deref()
            .is_some_and(|l| l.starts_with("/account/login"))
    );

    // 认证存储故障：resolve_session 必须返回 StorageUnavailable，绝不当未登录。
    let mut unavailable_set = IdentitySet::new(Some(GuardName::new("user").unwrap()));
    unavailable_set.mark_unavailable(GuardName::new("user").unwrap());
    let req_ctx = RequestContext::new("req-outage", kxed_core::plugin::AppState::default());
    req_ctx.set_identities(unavailable_set).unwrap();
    let mut exts = kxed_core::http::Extensions::new();
    exts.insert(req_ctx);
    let err = oidc_subjects
        .resolve_session(&kxed_core::http::HeaderMap::new(), &exts)
        .await
        .unwrap_err();
    assert!(matches!(err, OAuthProviderError::StorageUnavailable(_)));

    // 停用用户后拒绝。
    handle
        .set_user_status(user.id, UserStatus::Suspended, None, &actor)
        .await
        .unwrap();
    assert!(
        browser
            .get(&authz_url)
            .await
            .location
            .as_deref()
            .is_some_and(|l| l.starts_with("/account/login"))
    );
    running.shutdown().await.unwrap();
}
