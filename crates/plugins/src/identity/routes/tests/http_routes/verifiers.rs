//! OAuth、Passkey 与验证码登录只认服务端验证过的身份：没有验证器不挂载，验证不通过不签发会话。

use super::{call, confirm_password, register_and_login};
use crate::auth::TotpSecret;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::factors::OtpPurpose;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{CredentialStatus, CredentialType, IdentityType, PasskeyMeta};
use crate::identity::routes::{IdentityRoutes, RouteSlot};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::tests::fake_verifiers::{VERIFIED_PASSKEY_JSON, signed_credential};
use crate::identity::tests::{
    TestIdentityHarness, default_test_config, shared_clock_guard, test_keyring,
};
use kxed_core::ExposeSecret;
use kxed_core::http::header::SET_COOKIE;
use kxed_core::http::{Method, Router, StatusCode, post};
use serde_json::{Value, json};
use std::sync::Arc;

const REALM: &str = "member";
const EMAIL: &str = "owner@example.com";
const PASSWORD: &str = "StrongPassword#123";
const PASSKEY_ID: &str = "Y3JlZC1pZC0xMjM0NTY";

fn routes(handle: IdentityHandle) -> IdentityRoutes {
    IdentityRoutes::new(handle).realm(REALM)
}

fn without_verifiers() -> IdentityRoutes {
    let service = IdentityService::new(
        Arc::new(MemoryIdentityStore::new()),
        default_test_config(),
        test_keyring(b"kxed-identity-test-primary-key!!"),
    )
    .unwrap();
    routes(IdentityHandle::new(service))
}

fn allows_anonymous(routes: &IdentityRoutes, path: &str) -> bool {
    routes
        .public_anonymous_paths()
        .iter()
        .any(|(_, public)| public == path)
}

async fn send(app: &Router, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    let uri = format!("/api/auth{path}");
    let (status, _, reply) = call(app, Method::POST, &uri, token, None, Some(body)).await;
    (status, reply)
}

/// 走完一次授权发起与回调，`extra` 是请求体里额外夹带的字段。
async fn oauth_login(app: &Router, code: &str, extra: Value) -> (StatusCode, Value) {
    let start = "/api/auth/oauth/google/start";
    let (status, headers, started) = call(app, Method::GET, start, None, None, None).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let cookie = headers[SET_COOKIE].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let mut body = json!({ "code": code, "state": started["state"] });
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let callback = "/api/auth/oauth/google/callback";
    let (status, _, reply) =
        call(app, Method::POST, callback, None, Some(cookie), Some(body)).await;
    (status, reply)
}

async fn login_code(h: &TestIdentityHarness) -> String {
    h.service
        .send_otp(
            OtpPurpose::Login,
            REALM,
            &IdentityType::Email,
            EMAIL,
            None,
            false,
            &RiskCtx::default(),
        )
        .await
        .unwrap()
        .code
}

#[tokio::test]
async fn without_verifiers_oauth_and_passkey_are_neither_mounted_nor_anonymous() {
    let routes = without_verifiers();
    assert_eq!(routes.public_oauth_prefix(), None);
    assert!(!allows_anonymous(&routes, "/api/auth/passkey/login"));
    assert_eq!(
        routes.unmounted_for_lack_of_verifier(),
        ["oauth", "passkey"]
    );

    let app = routes.build();
    for (method, path) in [
        (Method::GET, "/oauth/google/start"),
        (Method::POST, "/oauth/google/callback"),
        (Method::POST, "/passkey/login"),
        (Method::POST, "/passkey/register"),
    ] {
        let uri = format!("/api/auth{path}");
        let (status, _, _) = call(&app, method, &uri, None, None, Some(json!({}))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_handler_the_app_supplies_is_mounted_without_a_verifier() {
    let own = || post(|| async { StatusCode::NO_CONTENT });
    let routes = without_verifiers()
        .override_route(RouteSlot::OAuthCallback, own())
        .override_route(RouteSlot::PasskeyLogin, own());
    assert_eq!(
        routes.public_oauth_prefix().as_deref(),
        Some("/api/auth/oauth")
    );
    assert!(allows_anonymous(&routes, "/api/auth/passkey/login"));
    assert!(routes.unmounted_for_lack_of_verifier().is_empty());

    let app = routes.build();
    for (path, expected) in [
        ("/oauth/google/callback", StatusCode::NO_CONTENT),
        ("/passkey/login", StatusCode::NO_CONTENT),
        ("/passkey/register", StatusCode::NOT_FOUND),
    ] {
        assert_eq!(
            send(&app, path, None, json!({})).await.0,
            expected,
            "{path}"
        );
    }
}

#[tokio::test]
async fn the_oauth_callback_ignores_identities_claimed_in_the_body() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    let (owner, _) = h
        .register_email(REALM, EMAIL, PASSWORD, true)
        .await
        .unwrap();
    let app = routes(h.handle.clone()).build();
    let forged = json!({
        "identity_type": "email",
        "profile": {
            "identity_type": "email",
            "external_sub": EMAIL,
            "email": EMAIL,
            "email_verified": true,
            "email_trusted_for_auto_link": true
        }
    });

    let (status, reply) = oauth_login(&app, "rejected", forged.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{reply}");
    assert!(reply["access_token"].is_null(), "{reply}");

    let (status, reply) = oauth_login(&app, "ok:stranger", forged).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let user_id: i64 = reply["user"]["id"].as_str().unwrap().parse().unwrap();
    assert_ne!(owner.id, user_id);
    let identities = h
        .store
        .list_identities_by_user(user_id, None)
        .await
        .unwrap();
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0].identity_type, IdentityType::Google);
}

#[tokio::test]
async fn local_identity_types_are_not_oauth_providers() {
    let app = routes(TestIdentityHarness::memory().handle).build();
    for provider in ["email", "phone", "username", "employee_no"] {
        let uri = format!("/api/auth/oauth/{provider}/start");
        let (status, _, reply) = call(&app, Method::GET, &uri, None, None, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{provider}: {reply}");
    }
}

#[tokio::test]
async fn passkeys_store_and_accept_only_what_the_verifier_returned() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    let app = routes(h.handle.clone()).build();
    let (user_id, token, _) = register_and_login(&app, "passkey_owner").await;
    confirm_password(&app, &token).await;
    let stored = async || {
        let kind = Some(CredentialType::Passkey);
        let active = Some(CredentialStatus::Active);
        let list = h.store.list_credentials_by_user(user_id, kind, active);
        let list = list.await.unwrap();
        list.iter()
            .map(|row| {
                serde_json::from_str::<PasskeyMeta>(row.public_data_json.as_deref().unwrap())
                    .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let start = async |path: &str, token: Option<&str>| {
        // 夹带账号 id 也不改变结果：发起登录不透露任何账号的凭据。
        let body = json!({ "step": "start", "user_id": user_id.to_string() });
        let (status, reply) = send(&app, path, token, body).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert!(!reply.to_string().contains(PASSKEY_ID), "{reply}");
        reply["challenge_id"].clone()
    };
    let finish = |challenge_id: Value, credential: Value| {
        json!({
            "step": "finish",
            "challenge_id": challenge_id,
            "label": "laptop",
            "credential": credential,
            "credential_id_b64": "Zm9yZ2Vk",
            "passkey_json": "forged",
            "updated_passkey_json": "forged",
            "sign_count": 999,
            "new_sign_count": 999
        })
    };
    let mut unsigned = signed_credential(PASSKEY_ID, 900);
    unsigned["response"]["signature"] = json!("forged");

    let register = "/passkey/register";
    let challenge = start(register, Some(&token)).await;
    let body = finish(challenge, unsigned.clone());
    let (status, _) = send(&app, register, Some(&token), body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(stored().await.is_empty());

    let challenge = start(register, Some(&token)).await;
    let body = finish(challenge, signed_credential(PASSKEY_ID, 3));
    let (status, reply) = send(&app, register, Some(&token), body).await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    let expected = |sign_count| {
        vec![PasskeyMeta {
            credential_id_b64: PASSKEY_ID.to_owned(),
            passkey_json: VERIFIED_PASSKEY_JSON.to_owned(),
            transports: vec!["internal".to_owned()],
            sign_count,
            aaguid: None,
        }]
    };
    assert_eq!(stored().await, expected(3));

    let login = "/passkey/login";
    let challenge = start(login, None).await;
    let (status, reply) = send(&app, login, None, finish(challenge, unsigned)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(reply["access_token"].is_null(), "{reply}");
    assert_eq!(stored().await, expected(3));

    // 登记用的挑战不能拿来登录。
    let challenge = start(register, Some(&token)).await;
    let body = finish(challenge, signed_credential(PASSKEY_ID, 4));
    let (status, _) = send(&app, login, None, body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let challenge = start(login, None).await;
    let body = finish(challenge, signed_credential(PASSKEY_ID, 4));
    let (status, reply) = send(&app, login, None, body).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["user"]["id"], json!(user_id.to_string()));
    assert_eq!(stored().await, expected(4));
}

#[tokio::test]
async fn a_code_does_not_open_an_account_whose_email_nobody_verified() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    h.register_email(REALM, EMAIL, PASSWORD, false)
        .await
        .unwrap();
    let app = routes(h.handle.clone()).build();
    let body =
        json!({ "identity_type": "email", "identifier": EMAIL, "code": login_code(&h).await });
    let (status, reply) = send(&app, "/otp/verify", None, body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{reply}");
    assert!(reply["access_token"].is_null(), "{reply}");
}

#[tokio::test]
async fn code_and_oauth_logins_still_ask_for_the_second_factor() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    let (user, _) = h
        .register_email(REALM, EMAIL, PASSWORD, true)
        .await
        .unwrap();
    let actor = AuditActorStamp::system();
    let enrolled = h
        .service
        .begin_totp_enrollment(user.id, EMAIL, &actor)
        .await
        .unwrap();
    let step = UtcTimestamp::now().as_unix_secs().div_euclid(30);
    let secret = enrolled.secret_base32.expose_secret();
    let code = TotpSecret::from_base32(secret).unwrap().code(step);
    h.service
        .confirm_totp_enrollment(user.id, &code, &actor)
        .await
        .unwrap();
    let app = routes(h.handle.clone()).build();

    let body =
        json!({ "identity_type": "email", "identifier": EMAIL, "code": login_code(&h).await });
    let by_code = send(&app, "/otp/verify", None, body).await;
    let by_oauth = oauth_login(&app, &format!("ok:owner-sub:{EMAIL}"), json!({})).await;
    for ((status, reply), recovery) in [by_code, by_oauth].iter().zip(&enrolled.recovery_codes) {
        assert_eq!(*status, StatusCode::OK, "{reply}");
        assert_eq!(reply["status"], "challenge_required", "{reply}");
        assert!(reply["access_token"].is_null(), "{reply}");
        let body = json!({ "challenge_token": reply["challenge_token"], "code": recovery });
        let (status, session) = send(&app, "/mfa/verify", None, body).await;
        assert_eq!(status, StatusCode::OK, "{session}");
        assert_eq!(session["user"]["id"], json!(user.id.to_string()));
    }
}
