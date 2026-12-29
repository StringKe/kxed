//! 只拿到会话的人不能给账号加上自己的验证器、Passkey 或标识，也不能靠旧票据留在账号里。

use super::{confirm_password, send_json, test_handle};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::IdentityConfig;
use crate::identity::factors::OtpPurpose;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::IdentityType;
use crate::identity::routes::IdentityRoutes;
use crate::identity::service::IdentityHandle;
use crate::identity::tests::{SerialClock, shared_clock_guard};
use crate::identity::types::BindIdentityRequest;
use kxed_core::http::{Method, Router, StatusCode};
use serde_json::{Value, json};
use std::time::Duration;

const PASSWORD: &str = "StrongPassword#123";
const EMAIL: &str = "contact@example.com";

fn setup() -> (IdentityHandle, Router) {
    let mut config = IdentityConfig::default();
    config.policy.sessions.guest.enabled = true;
    let handle = test_handle(config);
    let app = IdentityRoutes::new(handle.clone())
        .prefix("/api/auth")
        .allow_self_service_identities()
        .build();
    (handle, app)
}

async fn post(app: &Router, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    let uri = format!("/api/auth{path}");
    send_json(app, Method::POST, &uri, token, Some(body)).await
}

/// 注册并登录，返回令牌与用户名标识的 id。
async fn password_login(app: &Router, username: &str) -> (String, String) {
    let login =
        json!({ "identity_type": "username", "identifier": username, "password": PASSWORD });
    let (status, account) = post(app, "/register", None, login.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, user) = post(app, "/login", None, login).await;
    assert_eq!(status, StatusCode::OK, "{user}");
    (
        user["access_token"].as_str().unwrap().to_owned(),
        account["identity"]["id"].as_str().unwrap().to_owned(),
    )
}

async fn guest(app: &Router) -> String {
    let (status, guest) = post(app, "/guest", None, json!({})).await;
    assert_eq!(status, StatusCode::CREATED);
    guest["access_token"].as_str().unwrap().to_owned()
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

#[tokio::test]
async fn a_bare_session_cannot_add_ways_to_sign_in() {
    let _clock = shared_clock_guard().await;
    let (_, app) = setup();
    let (token, identity_id) = password_login(&app, "takeover_owner").await;
    let finish = json!({
        "step": "finish",
        "challenge_id": "from-an-anonymous-login-start",
        "label": "thief",
        "credential_id_b64": "dGhpZWY",
        "passkey_json": "{}",
        "sign_count": 0
    });
    let requests = [
        ("/totp/begin", json!({})),
        (
            "/passkey/register",
            json!({ "step": "start", "state_json": "{}" }),
        ),
        ("/passkey/register", finish),
        (
            "/identities/bind",
            json!({ "identity_type": "email", "identifier": EMAIL }),
        ),
        ("/identities/primary", json!({ "identity_id": identity_id })),
        ("/identities/unbind", json!({ "identity_id": identity_id })),
    ];
    for (path, body) in &requests {
        let (status, reply) = post(&app, path, Some(&token), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        assert_eq!(reply["error"]["code"], "recent_auth_required", "{path}");
    }

    confirm_password(&app, &token, PASSWORD).await;
    for (path, body) in requests {
        let (_, reply) = post(&app, path, Some(&token), body).await;
        assert_ne!(reply["error"]["code"], "recent_auth_required", "{path}");
    }
}

/// 没有确认手段的游客照常绑定；绑了已验证邮箱以后就有确认手段，删号也要先确认。
#[tokio::test]
async fn an_account_without_a_way_to_confirm_can_still_add_one() {
    let _clock = shared_clock_guard().await;
    let (handle, app) = setup();
    let token = guest(&app).await;
    let (status, _) = post(&app, "/totp/begin", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let code = send_code(&handle, OtpPurpose::BindIdentity).await;
    let bind = json!({ "identity_type": "email", "identifier": EMAIL, "otp_code": code });
    let (status, bound) = post(&app, "/identities/bind", Some(&token), bind).await;
    assert_eq!(status, StatusCode::CREATED, "{bound}");

    let (status, reply) = post(&app, "/account/delete", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(reply["error"]["code"], "recent_auth_required");
    let code = send_code(&handle, OtpPurpose::RecentAuth).await;
    let confirm = json!({ "otp_code": code, "identity_id": bound["identity"]["id"] });
    let (status, _) = post(&app, "/recent-auth/confirm", Some(&token), confirm).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post(&app, "/account/delete", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn an_unverified_email_neither_confirms_nor_resets_the_password() {
    let clock = SerialClock::lock().await;
    let (handle, app) = setup();
    let token = guest(&app).await;
    let bind = json!({ "identity_type": "email", "identifier": EMAIL });
    let (status, bound) = post(&app, "/identities/bind", Some(&token), bind).await;
    assert_eq!(status, StatusCode::CREATED);
    let code = send_code(&handle, OtpPurpose::RecentAuth).await;
    let confirm = json!({ "otp_code": code, "identity_id": bound["identity"]["id"] });
    let (status, _) = post(&app, "/recent-auth/confirm", Some(&token), confirm).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (handle, app) = setup();
    let register = json!({ "identity_type": "email", "identifier": EMAIL, "password": PASSWORD });
    let (status, account) = post(&app, "/register", None, register).await;
    assert_eq!(status, StatusCode::CREATED);
    let user_id = account["user"]["id"].as_str().unwrap().parse().unwrap();
    let reset = async |code: String| {
        let body = json!({
            "identity_type": "email",
            "identifier": EMAIL,
            "otp_code": code,
            "new_password": "AnotherPassword#456"
        });
        post(&app, "/password/reset", None, body).await.0
    };
    let code = send_code(&handle, OtpPurpose::ResetPassword).await;
    assert_eq!(reset(code).await, StatusCode::NOT_FOUND);

    handle
        .bind_identity(BindIdentityRequest {
            user_id,
            identity_type: IdentityType::Email,
            identifier: EMAIL.to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("otp".to_owned()),
            set_primary: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();
    clock.advance(Duration::from_secs(60));
    let code = send_code(&handle, OtpPurpose::ResetPassword).await;
    assert_eq!(reset(code).await, StatusCode::OK);
}

#[tokio::test]
async fn a_ticket_dies_with_the_session_that_issued_it() {
    let clock = SerialClock::lock().await;
    let (handle, app) = setup();
    let ticket = async |token: &str| {
        let body = json!({ "audience": "embed-app" });
        let (status, reply) = post(&app, "/session/ticket", Some(token), body).await;
        assert_eq!(status, StatusCode::CREATED);
        json!({ "ticket": reply["ticket"], "audience": "embed-app" })
    };
    let exchange = async |body: Value| post(&app, "/session/exchange", None, body).await.0;

    let (token, _) = password_login(&app, "ticket_logout").await;
    let live = ticket(&token).await;
    assert_eq!(exchange(live).await, StatusCode::OK);
    let stale = ticket(&token).await;
    let (status, _) = post(&app, "/logout", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(exchange(stale).await, StatusCode::UNAUTHORIZED);

    let (token, _) = password_login(&app, "ticket_emergency").await;
    let stale = ticket(&token).await;
    clock.advance(Duration::from_secs(1));
    handle
        .emergency_revoke_realm("default", "incident_response", &AuditActorStamp::system())
        .await
        .unwrap();
    assert_eq!(exchange(stale).await, StatusCode::UNAUTHORIZED);
}
