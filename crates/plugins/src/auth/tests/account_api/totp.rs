//! TOTP 绑定：需要最近确认过密码，确认用的 step 不能在登录第二步重放。

use super::{plugin, unique, Api, PASSWORD};
use crate::auth::{TotpSecret, TOTP_STEP_SECONDS};
use axum::http::StatusCode;
use serde_json::json;
use std::time::UNIX_EPOCH;

fn code_for(secret: &str, step_offset: i64) -> String {
    let now = kxed_core::clock::now().duration_since(UNIX_EPOCH).unwrap();
    TotpSecret::from_base32(secret)
        .unwrap()
        .code(now.as_secs() as i64 / TOTP_STEP_SECONDS + step_offset)
}

#[tokio::test]
async fn totp_enrollment_needs_a_recent_password_confirmation_and_rejects_replay() {
    let api = Api::boot(plugin()).await;
    let name = unique("totp");
    let token = api.register(&name).await;

    let (status, body) = api.post("/api/auth/totp", Some(&token), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"], "auth_password_confirmation_required");

    let (status, body) = api
        .post(
            "/api/auth/confirm-password",
            Some(&token),
            json!({ "password": "wrong horse battery" }),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid_password"))
    );
    let (status, body) = api
        .post(
            "/api/auth/confirm-password",
            Some(&token),
            json!({ "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let confirmation = body["confirmation"].as_str().unwrap().to_owned();
    let confirmed = [("x-password-confirmation", confirmation.as_str())];

    let (status, enrollment) = api
        .post_with("/api/auth/totp", Some(&token), &confirmed, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{enrollment}");
    let secret = enrollment["secret"].as_str().unwrap();
    assert!(enrollment["uri"].as_str().unwrap().contains("issuer=kxed"));
    let setup = enrollment["setup"].as_str().unwrap();

    let (status, body) = api
        .post_with(
            "/api/auth/totp/confirm",
            Some(&token),
            &confirmed,
            json!({ "setup": setup, "code": "000000" }),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("totp_invalid_code"))
    );
    let code = code_for(secret, 0);
    let (status, body) = api
        .post_with(
            "/api/auth/totp/confirm",
            Some(&token),
            &confirmed,
            json!({ "setup": setup, "code": code }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["recovery_codes"].as_array().unwrap().len(), 8);
    assert_eq!(
        api.post("/api/auth/logout", Some(&token), json!({}))
            .await
            .0,
        StatusCode::UNAUTHORIZED,
        "enabling TOTP changes the security stamp"
    );

    let (status, body) = api
        .post(
            "/api/auth/login",
            None,
            json!({ "username": name, "password": PASSWORD }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.get("token").is_none(), "{body}");
    let challenge = body["two_factor"].as_str().unwrap();

    let (status, body) = api
        .post(
            "/api/auth/login/two-factor",
            None,
            json!({ "challenge": challenge, "code": code }),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("invalid_two_factor")),
        "the step used to confirm enrollment cannot be replayed"
    );
    let next = code_for(secret, 1);
    let (status, body) = api
        .post(
            "/api/auth/login/two-factor",
            None,
            json!({ "challenge": challenge, "code": next }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["token"].as_str().unwrap();
    assert_eq!(
        api.post("/api/auth/logout", Some(token), json!({})).await.0,
        StatusCode::NO_CONTENT
    );
    api.finish().await;
}
