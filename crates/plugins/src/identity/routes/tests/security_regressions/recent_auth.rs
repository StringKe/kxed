//! 删除账号、签发 API key 与修改提现 PIN 要求近期验证；无密码账号用验证码确认，游客可直接删号。

use super::{send_json, test_handle};
use crate::identity::config::IdentityConfig;
use crate::identity::factors::OtpPurpose;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::IdentityType;
use crate::identity::routes::IdentityRoutes;
use crate::identity::service::IdentityHandle;
use crate::identity::tests::{SerialClock, shared_clock_guard};
use kxed_core::http::{Method, Router, StatusCode};
use serde_json::{Value, json};
use std::time::Duration;

const PASSWORD: &str = "StrongPassword#123";
const EMAIL: &str = "code-only@example.com";

fn setup() -> (IdentityHandle, Router) {
    let mut config = IdentityConfig::default();
    config.policy.sessions.guest.enabled = true;
    config.policy.credentials.withdrawal_pin.enabled = true;
    let handle = test_handle(config);
    let app = IdentityRoutes::new(handle.clone())
        .prefix("/api/auth")
        .build();
    (handle, app)
}

async fn post(app: &Router, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    let uri = format!("/api/auth{path}");
    send_json(app, Method::POST, &uri, token, Some(body)).await
}

async fn assert_needs_recent_auth(app: &Router, path: &str, token: &str, body: Value) {
    let (status, reply) = post(app, path, Some(token), body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
    assert_eq!(reply["error"]["code"], "recent_auth_required", "{path}");
}

async fn password_login(app: &Router, username: &str) -> String {
    let login = json!({
        "identity_type": "username",
        "identifier": username,
        "password": PASSWORD
    });
    let (status, _) = post(app, "/register", None, login.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, user) = post(app, "/login", None, login).await;
    assert_eq!(status, StatusCode::OK);
    user["access_token"].as_str().unwrap().to_owned()
}

async fn send_code(handle: &IdentityHandle, purpose: OtpPurpose) -> String {
    let risk = RiskCtx::default();
    handle
        .send_otp(
            purpose,
            "default",
            &IdentityType::Email,
            EMAIL,
            None,
            false,
            &risk,
        )
        .await
        .unwrap()
        .code
}

/// 用验证码注册并登录，返回令牌与邮箱标识的 id。
async fn code_login(handle: &IdentityHandle, app: &Router) -> (String, String) {
    let code = send_code(handle, OtpPurpose::Login).await;
    let body = json!({ "identity_type": "email", "identifier": EMAIL, "code": code });
    let (status, user) = post(app, "/otp/verify", None, body).await;
    assert_eq!(status, StatusCode::OK, "{user}");
    let token = user["access_token"].as_str().unwrap().to_owned();
    let (status, me) = send_json(app, Method::GET, "/api/auth/me", Some(&token), None).await;
    assert_eq!(status, StatusCode::OK);
    let id = me["identities"][0]["id"].as_str().unwrap().to_owned();
    (token, id)
}

#[tokio::test]
async fn sensitive_routes_wait_for_a_password_confirmation() {
    let _clock = shared_clock_guard().await;
    let (_, app) = setup();
    let token = password_login(&app, "sensitive_owner").await;
    let key = json!({ "label": "ci", "abilities": ["orders.read"], "ttl_days": 7 });

    let (status, _) = post(&app, "/pin/set", Some(&token), json!({ "pin": "123456" })).await;
    assert_eq!(status, StatusCode::OK, "first pin needs no confirmation");
    assert_needs_recent_auth(&app, "/pin/set", &token, json!({ "pin": "654321" })).await;
    assert_needs_recent_auth(&app, "/api-keys", &token, key.clone()).await;
    assert_needs_recent_auth(&app, "/account/delete", &token, json!({})).await;
    let (status, _) = post(
        &app,
        "/pin/verify",
        Some(&token),
        json!({ "pin": "123456" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refused change keeps the old pin");

    let confirm = json!({ "password": PASSWORD });
    let (status, _) = post(&app, "/recent-auth/confirm", Some(&token), confirm).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post(&app, "/pin/set", Some(&token), json!({ "pin": "654321" })).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post(&app, "/api-keys", Some(&token), key).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = post(&app, "/account/delete", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn passwordless_account_confirms_with_a_code_for_its_own_email() {
    let clock = SerialClock::lock().await;
    let (handle, app) = setup();
    let (token, email_id) = code_login(&handle, &app).await;
    let confirm = async |code: &str| {
        let body = json!({ "otp_code": code, "identity_id": email_id });
        post(&app, "/recent-auth/confirm", Some(&token), body)
            .await
            .0
    };

    let login_code = send_code(&handle, OtpPurpose::Login).await;
    assert_eq!(confirm(&login_code).await, StatusCode::UNAUTHORIZED);
    assert_needs_recent_auth(&app, "/account/delete", &token, json!({})).await;

    // 重新发码不清掉账户的失败数。
    send_code(&handle, OtpPurpose::RecentAuth).await;
    for _ in 0..4 {
        assert_eq!(confirm("not-the-code").await, StatusCode::UNAUTHORIZED);
    }
    clock.advance(Duration::from_secs(60));
    let code = send_code(&handle, OtpPurpose::RecentAuth).await;
    assert_eq!(confirm("not-the-code").await, StatusCode::UNAUTHORIZED);
    assert_eq!(confirm(&code).await, StatusCode::TOO_MANY_REQUESTS);
    clock.advance(Duration::from_secs(5));
    assert_eq!(confirm(&code).await, StatusCode::OK);

    let (status, _) = post(&app, "/account/delete", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_code_cannot_replace_the_password_or_use_someone_elses_email() {
    let _clock = shared_clock_guard().await;
    let (handle, app) = setup();
    let (_, email_id) = code_login(&handle, &app).await;
    let code = send_code(&handle, OtpPurpose::RecentAuth).await;
    let body = json!({ "otp_code": code, "identity_id": email_id });

    let guest = post(&app, "/guest", None, json!({})).await.1;
    let guest = guest["access_token"].as_str().unwrap().to_owned();
    let (status, _) = post(&app, "/recent-auth/confirm", Some(&guest), body.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let owner = password_login(&app, "password_owner").await;
    let (status, reply) = post(&app, "/recent-auth/confirm", Some(&owner), body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(reply["error"]["code"], "forbidden");
}

#[tokio::test]
async fn guest_deletes_directly_but_cannot_issue_api_keys() {
    let _clock = shared_clock_guard().await;
    let (_, app) = setup();
    let (status, guest) = post(&app, "/guest", None, json!({})).await;
    assert_eq!(status, StatusCode::CREATED);
    let token = guest["access_token"].as_str().unwrap();
    let key = json!({ "label": "ci", "abilities": ["orders.read"], "ttl_days": 7 });
    assert_needs_recent_auth(&app, "/api-keys", token, key).await;
    let (status, _) = post(&app, "/account/delete", Some(token), json!({})).await;
    assert_eq!(status, StatusCode::OK);
}
