//! 身份标准路由安全回归用例：必做动作校验顺序、未验证标识隔离、自助绑解绑钩子与审计。

mod account_takeover;
mod bind_and_hooks;
mod recent_auth;
mod recovery_codes;

use crate::auth::TotpSecret;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::{IdentityConfig, RealmConfig, SessionTransport};
use crate::identity::hooks::IdentityHooks;
use crate::identity::model::{CredentialStatus, CredentialType, UserKind};
use crate::identity::routes::IdentityRoutes;
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::tests::fake_verifiers::FakePasskeyVerifier;
use kxed_core::SecretString;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::http::header::{AUTHORIZATION, CONTENT_TYPE};
use kxed_core::http::{Body, Method, Request, Router, StatusCode, to_bytes};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) fn test_handle_with_hooks(
    mut config: IdentityConfig,
    hooks: Option<Arc<dyn IdentityHooks>>,
) -> IdentityHandle {
    config.enable_auth_events_table = true;
    config.policy.sessions.web.transport = SessionTransport::CookieOrBearer;
    config.policy.sessions.web.cookie.secure = false;
    let mut realm = RealmConfig::new("default");
    realm.default_kind = UserKind::Member;
    config.policy.realms.insert("default".to_owned(), realm);
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(41).wrapping_add(7));
    let ring = AppKeyRing::new(AppKey::from_bytes(&raw_key).unwrap(), None);
    let mut svc = IdentityService::new(Arc::new(MemoryIdentityStore::new()), config, ring)
        .unwrap()
        .with_passkey_verifier(Arc::new(FakePasskeyVerifier));
    if let Some(h) = hooks {
        svc = svc.with_hooks(h);
    }
    IdentityHandle::new(svc)
}

pub(super) fn test_handle(config: IdentityConfig) -> IdentityHandle {
    test_handle_with_hooks(config, None)
}

pub(super) async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = match body {
        Some(payload) => builder
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = app.call_oneshot(req).await;
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// 用密码完成一次近期验证。
pub(super) async fn confirm_password(app: &Router, token: &str, password: &str) {
    let (status, reply) = send_json(
        app,
        Method::POST,
        "/api/auth/recent-auth/confirm",
        Some(token),
        Some(json!({ "password": password })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
}

#[tokio::test]
async fn finish_required_action_verifies_totp_before_mutating_password() {
    let _clock = crate::identity::tests::shared_clock_guard().await;
    let handle = test_handle(IdentityConfig::default());
    let app = IdentityRoutes::new(handle.clone())
        .prefix("/api/auth")
        .build();

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/register",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "mfa_rotate_user",
            "password": "TempPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, login_ok) = send_json(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "mfa_rotate_user",
            "password": "TempPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let uid: i64 = login_ok["user"]["id"].as_str().unwrap().parse().unwrap();
    let orig_token = login_ok["access_token"].as_str().unwrap().to_owned();

    // 启用 TOTP，并将当前密码标记为必须改密。
    confirm_password(&app, &orig_token, "TempPassword#123").await;
    let (st, begin) = send_json(
        &app,
        Method::POST,
        "/api/auth/totp/begin",
        Some(&orig_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let secret = TotpSecret::from_base32(begin["secret_base32"].as_str().unwrap()).unwrap();
    let confirm_step = UtcTimestamp::now().as_unix_secs() / 30;
    let valid_code = secret.code(confirm_step);
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/totp/confirm",
        Some(&orig_token),
        Some(json!({ "code": valid_code })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let actor = AuditActorStamp::system();
    handle
        .change_password(
            uid,
            None,
            &SecretString::from("TempPassword#123".to_owned()),
            None,
            true,
            &actor,
        )
        .await
        .unwrap();

    // 用临时密码登录：同时要求 rotate_password 与 verify_totp。
    let (st, chal) = send_json(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "mfa_rotate_user",
            "password": "TempPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(chal["status"], json!("challenge_required"));
    let challenge_token = chal["challenge_token"].as_str().unwrap().to_owned();

    let user_before = handle.store().find_user_by_id(uid).await.unwrap().unwrap();
    let pwd_before = handle
        .store()
        .list_credentials_by_user(
            uid,
            Some(CredentialType::Password),
            Some(CredentialStatus::Active),
        )
        .await
        .unwrap();
    assert_eq!(pwd_before.len(), 1);
    assert!(pwd_before[0].is_must_rotate);
    let hash_before = pwd_before[0].secret_hash.clone();

    // TOTP 校验失败：不能改写密码，也不能修改 security_stamp 或 is_must_rotate。
    let (st_bad, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/required-action/complete",
        None,
        Some(json!({
            "challenge_token": challenge_token,
            "new_password": "AttackerPassword#999",
            "totp_code": "000000"
        })),
    )
    .await;
    assert_ne!(st_bad, StatusCode::OK);

    let user_after_bad = handle.store().find_user_by_id(uid).await.unwrap().unwrap();
    let pwd_after_bad = handle
        .store()
        .list_credentials_by_user(
            uid,
            Some(CredentialType::Password),
            Some(CredentialStatus::Active),
        )
        .await
        .unwrap();
    assert_eq!(
        user_after_bad.security_stamp, user_before.security_stamp,
        "failed TOTP must not rotate security_stamp"
    );
    assert_eq!(pwd_after_bad.len(), 1);
    assert_eq!(
        pwd_after_bad[0].secret_hash, hash_before,
        "failed TOTP must not write new password hash to database"
    );
    assert!(pwd_after_bad[0].is_must_rotate);

    // 传入正确 TOTP + 新密码：全部校验通过后才改密并签发正式会话。
    let valid_code_2 = secret.code(confirm_step + 1);
    let (st_ok, ok_body) = send_json(
        &app,
        Method::POST,
        "/api/auth/required-action/complete",
        None,
        Some(json!({
            "challenge_token": challenge_token,
            "new_password": "OwnerNewPassword#456",
            "totp_code": valid_code_2
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "expected 200, got: {ok_body}");
    assert!(ok_body["access_token"].is_string());

    let pwd_after_ok = handle
        .store()
        .list_credentials_by_user(
            uid,
            Some(CredentialType::Password),
            Some(CredentialStatus::Active),
        )
        .await
        .unwrap();
    assert_ne!(pwd_after_ok[0].secret_hash, hash_before);
    assert!(!pwd_after_ok[0].is_must_rotate);
}

#[tokio::test]
async fn recent_auth_confirm_counts_wrong_passwords_and_backs_off() {
    let clock = crate::identity::tests::SerialClock::lock().await;
    let app = IdentityRoutes::new(test_handle(IdentityConfig::default()))
        .prefix("/api/auth")
        .build();
    let login = json!({
        "identity_type": "username",
        "identifier": "recent_auth_guess",
        "password": "RightPassword#123"
    });
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/register",
        None,
        Some(login.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, user) = send_json(&app, Method::POST, "/api/auth/login", None, Some(login)).await;
    assert_eq!(st, StatusCode::OK);
    let token = user["access_token"].as_str().unwrap().to_owned();
    let confirm = async |password: &str| {
        send_json(
            &app,
            Method::POST,
            "/api/auth/recent-auth/confirm",
            Some(&token),
            Some(json!({ "password": password })),
        )
        .await
        .0
    };

    for _ in 0..5 {
        assert_eq!(confirm("WrongPassword#1").await, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        confirm("RightPassword#123").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    clock.advance(std::time::Duration::from_secs(3));
    assert_eq!(confirm("RightPassword#123").await, StatusCode::OK);
    // 成功已清零：下一次输错不会立即进入退避。
    assert_eq!(confirm("WrongPassword#1").await, StatusCode::UNAUTHORIZED);
    assert_eq!(confirm("RightPassword#123").await, StatusCode::OK);
}
