use super::support::Fixture;
use crate::auth::AuthSessions;
use kxed_core::http::StatusCode;

#[tokio::test]
async fn password_and_totp_logins_record_accurate_amr() {
    let mut fixture = Fixture::boot().await;
    let auth = fixture.running.state::<AuthSessions>().unwrap();

    // 纯密码登录：amr = ["pwd"]
    assert_eq!(fixture.browser.login().await.status, StatusCode::SEE_OTHER);
    let viewer = fixture.viewer().await;
    let sid = viewer.auth_session().expect("session id");
    let info = auth.session(sid).await.unwrap().expect("session info");
    assert_eq!(info.amr, vec!["pwd".to_owned()]);
    assert!(info.created_at > 0);

    // 开启 TOTP 后再次登录：amr = ["pwd", "otp"]
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(
        fixture
            .browser
            .post("/account/logout", &profile.csrf(), &[])
            .await
            .status,
        StatusCode::SEE_OTHER
    );
    fixture.directory.require_totp();
    let step1 = fixture.browser.login().await;
    assert_eq!(step1.status, StatusCode::SEE_OTHER);
    assert_eq!(step1.location.as_deref(), Some("/account/challenge"));
    let challenge = fixture.browser.get("/account/challenge").await;
    assert_eq!(challenge.status, StatusCode::OK);
    let step2 = fixture
        .browser
        .post(
            "/account/challenge",
            &challenge.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(step2.status, StatusCode::SEE_OTHER);

    let viewer = fixture.viewer().await;
    let sid = viewer.auth_session().expect("session id after totp");
    let info = auth.session(sid).await.unwrap().expect("session info");
    assert_eq!(info.amr, vec!["pwd".to_owned(), "otp".to_owned()]);

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn prompt_login_renders_login_form_when_signed_in_and_returns_to_target() {
    let mut fixture = Fixture::boot().await;
    assert_eq!(fixture.browser.login().await.status, StatusCode::SEE_OTHER);
    let before = fixture.viewer().await;
    let old_sid = before.auth_session().expect("initial sid").to_owned();

    // 已登录状态下普通 GET /account/login 会自动跳回落点
    let normal = fixture.browser.get("/account/login").await;
    assert_eq!(normal.status, StatusCode::SEE_OTHER);

    // 带 prompt=login 时必须展示登录表单，不自动跳回，且保留 return_to
    let reauth_page = fixture
        .browser
        .get("/account/login?prompt=login&return_to=%2Ft%2Falpha%2Fwork%3Fprompt%3Dlogin")
        .await;
    assert_eq!(reauth_page.status, StatusCode::OK, "{}", reauth_page.html);
    assert!(reauth_page.html.contains("name=\"password\""));

    let submitted = fixture
        .browser
        .post(
            "/account/login",
            &reauth_page.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(submitted.status, StatusCode::SEE_OTHER);
    assert_eq!(
        submitted.location.as_deref(),
        Some("/t/alpha/work?prompt=login")
    );

    let after = fixture.viewer().await;
    let new_sid = after.auth_session().expect("new sid").to_owned();
    assert_ne!(new_sid, old_sid);

    fixture.running.shutdown().await.unwrap();
}
