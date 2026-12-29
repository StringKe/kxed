use kxed::serde_json::{Value, json};
use kxed::testing::TestApp;

async fn start() -> TestApp {
    let loader = kxed::testing::config();
    TestApp::start(super::app(loader).unwrap()).await.unwrap()
}

fn extract_cookie_pair(headers: &kxed::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(kxed::http::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|raw| {
            let pair = raw.split(';').next()?.trim();
            pair.starts_with(&format!("{name}="))
                .then(|| pair.to_owned())
        })
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn multi_region_guest_upgrade_ticket_otp_oauth_and_delete_reopen() {
    let app = start().await;

    // c_global 惰性创建游客并原地转正，保持同一个 user_id，且签发独立 Cookie kxed_sid_c_global。
    let guest_resp = app
        .client()
        .post("/global/auth/guest")
        .json(&json!({ "preferred_locale": "en" }))
        .await;
    guest_resp.assert_status(201);
    let global_cookie = extract_cookie_pair(guest_resp.headers(), "kxed_sid_c_global")
        .expect("c_global cookie should be set");
    let guest_body: Value = guest_resp.json();
    let guest_user_id = guest_body["user"]["id"].as_str().unwrap().to_owned();
    assert_eq!(guest_body["user"]["kind"], "guest");

    let upgraded: Value = app
        .client()
        .post("/global/auth/guest/upgrade")
        .header("cookie", &global_cookie)
        .json(&json!({
            "identity_type": "email",
            "identifier": "alice@example.com",
            "password": "StrongPassword!123"
        }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(upgraded["user"]["id"].as_str().unwrap(), guest_user_id);
    assert_eq!(upgraded["user"]["kind"], "member");

    // 跨 Realm Cookie 隔离：c_global Cookie 访问 c_in 必须返回 401。
    app.client()
        .get("/in/auth/me")
        .header("cookie", &global_cookie)
        .await
        .assert_status(401);

    // 30 秒一次性 SessionTicket 签发与跨源换票，二次重放必须被拒绝。
    let ticket_body: Value = app
        .client()
        .post("/global/auth/session/ticket")
        .header("cookie", &global_cookie)
        .json(&json!({ "audience": "https://game.example.com" }))
        .await
        .assert_status(201)
        .json();
    let ticket = ticket_body["ticket"].as_str().unwrap();

    let exchanged: Value = app
        .client()
        .post("/global/auth/session/exchange")
        .json(&json!({
            "ticket": ticket,
            "audience": "https://game.example.com",
            "device_id": "webview-1"
        }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(exchanged["user"]["id"].as_str().unwrap(), guest_user_id);

    app.client()
        .post("/global/auth/session/exchange")
        .json(&json!({
            "ticket": ticket,
            "audience": "https://game.example.com"
        }))
        .await
        .assert_status(401);

    // c_in 市场通过 OTP 验证码自动注册并签发独立 Cookie kxed_sid_c_in。
    let otp_issued: Value = app
        .client()
        .post("/demo/otp/issue")
        .json(&json!({
            "realm_id": "c_in",
            "identity_type": "phone",
            "identifier": "+919876543210"
        }))
        .await
        .assert_status(200)
        .json();
    let otp_code = otp_issued["code"].as_str().unwrap();

    let otp_resp = app
        .client()
        .post("/in/auth/otp/verify")
        .json(&json!({
            "identity_type": "phone",
            "identifier": "+919876543210",
            "code": otp_code,
            "allow_auto_register": true
        }))
        .await;
    otp_resp.assert_status(200);
    let in_cookie = extract_cookie_pair(otp_resp.headers(), "kxed_sid_c_in")
        .expect("c_in cookie should be set");
    let in_user_1: Value = otp_resp.json();
    let in_user_id_1 = in_user_1["user"]["id"].as_str().unwrap().to_owned();

    // OAuth 双向 Login CSRF Cookie 校验：无 Cookie 被拒，带 Cookie 成功建号登录。
    let oauth_start = app.client().get("/global/auth/oauth/google/start").await;
    oauth_start.assert_status(200);
    let csrf_cookie = extract_cookie_pair(oauth_start.headers(), "kxed_oauth_csrf_c_global")
        .expect("login csrf cookie should be set");
    let oauth_start_json: Value = oauth_start.json();
    let oauth_state = oauth_start_json["state"].as_str().unwrap();

    let oauth_payload = json!({
        "state": oauth_state,
        "profile": {
            "identity_type": "google",
            "external_sub": "google-sub-42",
            "email": "oauth-user@example.com",
            "email_verified": true,
            "email_trusted_for_auto_link": false,
            "display_name": "OAuth User",
            "avatar_url": null,
            "meta_json": null
        }
    });
    app.client()
        .post("/global/auth/oauth/google/callback")
        .json(&oauth_payload)
        .await
        .assert_status(401);

    let oauth_start_2 = app.client().get("/global/auth/oauth/google/start").await;
    oauth_start_2.assert_status(200);
    let csrf_cookie_2 = extract_cookie_pair(oauth_start_2.headers(), "kxed_oauth_csrf_c_global")
        .expect("second login csrf cookie should be set");
    let state_2 = oauth_start_2.json::<Value>()["state"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut oauth_payload_2 = oauth_payload;
    oauth_payload_2["state"] = json!(state_2);

    let oauth_ok: Value = app
        .client()
        .post("/global/auth/oauth/google/callback")
        .header("cookie", &csrf_cookie_2)
        .json(&oauth_payload_2)
        .await
        .assert_status(200)
        .json();
    assert_eq!(oauth_ok["user"]["realm_id"], "c_global");
    let _ = csrf_cookie;

    // 有密码的账号先确认密码才能注销；c_global 邮箱注销后按 ReopenOriginalAfterCooldown 恢复原 user_id。
    app.client()
        .post("/global/auth/account/delete")
        .header("cookie", &global_cookie)
        .json(&json!({ "reason": "member_request" }))
        .await
        .assert_status(403);
    app.client()
        .post("/global/auth/recent-auth/confirm")
        .header("cookie", &global_cookie)
        .json(&json!({ "password": "StrongPassword!123" }))
        .await
        .assert_status(200);
    app.client()
        .post("/global/auth/account/delete")
        .header("cookie", &global_cookie)
        .json(&json!({ "reason": "member_request" }))
        .await
        .assert_status(200);

    let reopened: Value = app
        .client()
        .post("/demo/reopen")
        .json(&json!({
            "realm_id": "c_global",
            "identity_type": "email",
            "identifier": "alice@example.com"
        }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(reopened["user"]["id"].as_str().unwrap(), guest_user_id);

    // 没有密码的账号用发到本人手机的验证码确认；c_in 手机号注销后按 AllowNewAccount 注册为全新 user_id。
    let in_me: Value = app
        .client()
        .get("/in/auth/me")
        .header("cookie", &in_cookie)
        .await
        .assert_status(200)
        .json();
    let confirm_issued: Value = app
        .client()
        .post("/demo/otp/issue")
        .json(&json!({
            "purpose": "recent_auth",
            "realm_id": "c_in",
            "identity_type": "phone",
            "identifier": "+919876543210"
        }))
        .await
        .assert_status(200)
        .json();
    app.client()
        .post("/in/auth/recent-auth/confirm")
        .header("cookie", &in_cookie)
        .json(&json!({
            "otp_code": confirm_issued["code"],
            "identity_id": in_me["identities"][0]["id"]
        }))
        .await
        .assert_status(200);
    app.client()
        .post("/in/auth/account/delete")
        .header("cookie", &in_cookie)
        .json(&json!({ "reason": "member_request" }))
        .await
        .assert_status(200);

    let otp_issued_2: Value = app
        .client()
        .post("/demo/otp/issue")
        .json(&json!({
            "realm_id": "c_in",
            "identity_type": "phone",
            "identifier": "+919876543210"
        }))
        .await
        .assert_status(200)
        .json();
    let otp_code_2 = otp_issued_2["code"].as_str().unwrap();

    let in_user_2: Value = app
        .client()
        .post("/in/auth/otp/verify")
        .json(&json!({
            "identity_type": "phone",
            "identifier": "+919876543210",
            "code": otp_code_2,
            "allow_auto_register": true
        }))
        .await
        .assert_status(200)
        .json();
    assert_ne!(in_user_2["user"]["id"].as_str().unwrap(), in_user_id_1);
}
