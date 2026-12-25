//! 标准身份路由（`IdentityRoutes`）端到端 HTTP 闭环测试。

use crate::auth::TotpSecret;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::{
    IdentityConfig, IdentityRule, PasskeyRealmConfig, RealmConfig, SessionTransport,
};
use crate::identity::factors::OAuthProviderProfile;
use crate::identity::model::{IdentityType, UserKind};
use crate::identity::routes::{IdentityRoutes, RouteSlot};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::tenancy::TenancyService;
use axum::Json;
use axum::body::Body;
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::get;
use kxed_core::crypto::{AppKey, AppKeyRing};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

fn build_test_handle(mut config: IdentityConfig) -> (IdentityHandle, TenancyService) {
    config.policy.sessions.guest.enabled = true;
    config.policy.credentials.withdrawal_pin.enabled = true;
    config.policy.credentials.oauth.enabled = true;
    config
        .policy
        .identity_rules
        .insert("google".to_owned(), IdentityRule::email_default());
    config.policy.sessions.web.transport = SessionTransport::CookieOrBearer;
    config.policy.sessions.web.cookie.secure = false;
    let mut realm = RealmConfig::new("default");
    realm.default_kind = UserKind::Member;
    realm.passkey = Some(PasskeyRealmConfig {
        rp_id: "example.test".to_owned(),
        rp_origin: "https://example.test".to_owned(),
        rp_name: Some("Example".to_owned()),
        allowed_origins: vec![],
    });
    config.policy.realms.insert("default".to_owned(), realm);
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11));
    let ring = AppKeyRing::new(AppKey::from_bytes(&raw_key).unwrap(), None);
    let svc = IdentityService::new(Arc::new(MemoryIdentityStore::new()), config, ring).unwrap();
    let handle = IdentityHandle::new(svc);
    let tenancy = TenancyService::new(handle.clone());
    (handle, tenancy)
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(c) = cookie {
        builder = builder.header(COOKIE, c);
    }
    let req = match body {
        Some(payload) => builder
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn assert_clean_response(headers: &HeaderMap, body: &Value) {
    assert_eq!(
        headers.get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("private, no-store")
    );
    let text = body.to_string();
    for secret in [
        "secret_hash",
        "secret_enc",
        "token_hash",
        "lookup_hash",
        "security_stamp",
    ] {
        assert!(!text.contains(secret), "leaked secret {secret}: {text}");
    }
}

async fn register_and_login(app: &axum::Router, username: &str) -> (i64, String, HeaderMap) {
    let (st, h, reg) = call(
        app,
        Method::POST,
        "/api/auth/register",
        None,
        None,
        Some(json!({ "identity_type": "username", "identifier": username, "password": "StrongPassword#123" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_clean_response(&h, &reg);
    let (st, lh, login) = call(
        app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "identity_type": "username", "identifier": username, "password": "StrongPassword#123" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_clean_response(&lh, &login);
    let uid = login["user"]["id"].as_str().unwrap().parse().unwrap();
    (uid, login["access_token"].as_str().unwrap().to_owned(), lh)
}

#[tokio::test]
async fn register_login_me_profile_identities_and_password_change_flow() {
    let (handle, tenancy) = build_test_handle(IdentityConfig::default());
    let routes = IdentityRoutes::new(handle)
        .prefix("/api/auth")
        .allow_self_service_identities()
        .with_tenancy(tenancy);
    let anon = routes.public_anonymous_paths();
    assert!(anon.iter().any(|(_, p)| p == "/api/auth/login"));
    assert!(
        !anon
            .iter()
            .any(|(_, p)| p.contains("/me") || p.contains("/sessions"))
    );
    let app = routes.build();

    let (_, token, login_headers) = register_and_login(&app, "alice_dev").await;
    assert!(login_headers.get(SET_COOKIE).is_some());

    let (st, h, me) = call(&app, Method::GET, "/api/auth/me", Some(&token), None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_clean_response(&h, &me);
    assert_eq!(me["has_password"], json!(true));

    let (st, _, prof) = call(
        &app,
        Method::PATCH,
        "/api/auth/me/profile",
        Some(&token),
        None,
        Some(json!({ "preferred_locale": "zh-CN", "timezone": "Asia/Dubai" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prof["user"]["preferred_locale"], json!("zh-CN"));
    assert_eq!(prof["user"]["timezone"], json!("Asia/Dubai"));

    let (st, _, bound) = call(
        &app,
        Method::POST,
        "/api/auth/identities/bind",
        Some(&token),
        None,
        Some(json!({ "identity_type": "email", "identifier": "alice@example.com" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let email_id = bound["identity"]["id"].as_str().unwrap().to_owned();
    let (st, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/identities/primary",
        Some(&token),
        None,
        Some(json!({ "identity_id": email_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/password/change",
        Some(&token),
        None,
        Some(json!({ "current_password": "StrongPassword#123", "new_password": "NewStrongPassword#456" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, _) = call(&app, Method::GET, "/api/auth/me", Some(&token), None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn guest_upgrade_session_ticket_and_oauth_login_csrf_cookie() {
    let (handle, _) = build_test_handle(IdentityConfig::default());
    let app = IdentityRoutes::new(handle).prefix("/api/auth").build();

    let (st, _, guest) = call(&app, Method::POST, "/api/auth/guest", None, None, None).await;
    assert_eq!(st, StatusCode::CREATED);
    let guest_uid = guest["user"]["id"].as_str().unwrap().to_owned();
    let guest_tok = guest["access_token"].as_str().unwrap().to_owned();

    let (st, _, up) = call(
        &app,
        Method::POST,
        "/api/auth/guest/upgrade",
        Some(&guest_tok),
        None,
        Some(json!({ "identity_type": "email", "identifier": "guest_up@example.com" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(up["user"]["id"].as_str(), Some(guest_uid.as_str()));
    assert_eq!(up["user"]["kind"], json!("member"));

    // 30s 一次性跨源换票：首次成功、二次重放 401。
    let (st, _, tk) = call(
        &app,
        Method::POST,
        "/api/auth/session/ticket",
        Some(&guest_tok),
        None,
        Some(json!({ "audience": "embed-app" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let ticket = tk["ticket"].as_str().unwrap().to_owned();
    let (st, _, ex) = call(
        &app,
        Method::POST,
        "/api/auth/session/exchange",
        None,
        None,
        Some(json!({ "ticket": ticket, "audience": "embed-app" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ex["user"]["id"].as_str(), Some(guest_uid.as_str()));
    let (st_replay, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/session/exchange",
        None,
        None,
        Some(json!({ "ticket": ticket, "audience": "embed-app" })),
    )
    .await;
    assert_eq!(st_replay, StatusCode::UNAUTHORIZED);

    // OAuth start 下发 HttpOnly Login CSRF Cookie；带匹配 Cookie 的 callback 成功并清除 Cookie。
    let (st, h_start, start_body) = call(
        &app,
        Method::GET,
        "/api/auth/oauth/google/start",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let set_cookie = h_start
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(set_cookie.contains("HttpOnly"));
    let oauth_state = start_body["state"].as_str().unwrap().to_owned();
    let profile = OAuthProviderProfile {
        identity_type: IdentityType::Google,
        external_sub: "google-sub-999".to_owned(),
        email: Some("oauth_user@gmail.com".to_owned()),
        email_verified: true,
        email_trusted_for_auto_link: true,
        display_name: Some("OAuth User".to_owned()),
        avatar_url: None,
        meta_json: None,
    };
    // 缺少 Login CSRF Cookie 时回调必须拒绝 401。
    let (st_no_csrf, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/oauth/google/callback",
        None,
        None,
        Some(json!({ "state": oauth_state, "profile": profile })),
    )
    .await;
    assert_eq!(st_no_csrf, StatusCode::UNAUTHORIZED);

    // 重新发起授权，带匹配 HttpOnly Login CSRF Cookie 的 callback 成功并清除 CSRF Cookie。
    let (st, h_start, start_body) = call(
        &app,
        Method::GET,
        "/api/auth/oauth/google/start",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let set_cookie = h_start
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap();
    let cookie_kv = set_cookie.split(';').next().unwrap().to_owned();
    let oauth_state = start_body["state"].as_str().unwrap().to_owned();
    let (st_ok, h_cb, cb_body) = call(
        &app,
        Method::POST,
        "/api/auth/oauth/google/callback",
        None,
        Some(&cookie_kv),
        Some(json!({ "state": oauth_state, "profile": profile })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);
    assert!(cb_body["access_token"].is_string());
    assert!(
        h_cb.get_all(SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|s| s.contains("kxed_oauth_csrf_default=") && s.contains("Max-Age=0"))
    );
}

#[tokio::test]
async fn totp_api_key_pin_tenancy_and_route_override_work() {
    let (handle, tenancy) = build_test_handle(IdentityConfig::default());
    let app = IdentityRoutes::new(handle)
        .prefix("/api/auth")
        .with_tenancy(tenancy.clone())
        .override_route(
            RouteSlot::SessionCurrent,
            get(|| async { Json(json!({ "overridden": true })) }),
        )
        .build();

    let (uid, tok, _) = register_and_login(&app, "bob_ops").await;
    let (st, _, ov) = call(
        &app,
        Method::GET,
        "/api/auth/session/current",
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ov["overridden"], json!(true));

    let (st, _, begin) = call(
        &app,
        Method::POST,
        "/api/auth/totp/begin",
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let secret = TotpSecret::from_base32(begin["secret_base32"].as_str().unwrap()).unwrap();
    let code = secret.code(UtcTimestamp::now().as_unix_secs() / 30);
    let (st, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/totp/confirm",
        Some(&tok),
        None,
        Some(json!({ "code": code })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, chal) = call(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "identity_type": "username", "identifier": "bob_ops", "password": "StrongPassword#123" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(chal["status"], json!("challenge_required"));
    let (st, _, mfa) = call(
        &app,
        Method::POST,
        "/api/auth/mfa/verify",
        None,
        None,
        Some(json!({ "challenge_token": chal["challenge_token"], "code": begin["recovery_codes"][0] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tok2 = mfa["access_token"].as_str().unwrap().to_owned();

    let (st, h, key_res) = call(
        &app,
        Method::POST,
        "/api/auth/api-keys",
        Some(&tok2),
        None,
        Some(json!({ "label": "ci-bot", "abilities": ["orders.read"], "ttl_days": 7 })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_clean_response(&h, &key_res);
    let key_id = key_res["credential"]["id"].as_str().unwrap();
    let (st, _, _) = call(
        &app,
        Method::DELETE,
        &format!("/api/auth/api-keys/{key_id}"),
        Some(&tok2),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/pin/set",
        Some(&tok2),
        None,
        Some(json!({ "pin": "123456" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, pv) = call(
        &app,
        Method::POST,
        "/api/auth/pin/verify",
        Some(&tok2),
        None,
        Some(json!({ "pin": "123456" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pv["verified"], json!(true));

    tenancy
        .provision_tenant(
            "acme",
            "default",
            "Acme",
            uid,
            "owner",
            &AuditActorStamp::system(),
        )
        .await
        .unwrap();
    let (st, _, tenants) = call(
        &app,
        Method::GET,
        "/api/auth/tenants",
        Some(&tok2),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tenants["tenants"].as_array().unwrap().len(), 1);
    let (st, _, sw) = call(
        &app,
        Method::POST,
        "/api/auth/tenants/switch",
        Some(&tok2),
        None,
        Some(json!({ "tenant_id": "acme" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sw["switched"], json!(true));
    let (st, _, inv) = call(
        &app,
        Method::POST,
        "/api/auth/tenants/acme/invitations",
        Some(&tok2),
        None,
        Some(json!({ "identity_type": "email", "identifier": "invitee@acme.test", "role": "member" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(inv["token"].is_string());
}
