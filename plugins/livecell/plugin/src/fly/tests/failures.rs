use super::support::Fixture;
use axum::http::StatusCode;

/// CSRF 丢失或会话失效后的失败页必须给出回到登录的入口，否则用户被困在死页。
#[tokio::test]
async fn a_denied_account_request_links_back_to_sign_in() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.get("/account/login").await;
    let denied = fixture
        .browser
        .post(
            "/account/login",
            "forged",
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(
        denied.html.contains("href=\"/account/login\""),
        "{}",
        denied.html
    );
    fixture.running.shutdown().await.unwrap();
}

/// 两次新密码不一致是输入问题：报在确认框旁，不能显示成当前密码错误。
#[tokio::test]
async fn a_mismatched_password_confirmation_is_reported_on_its_field() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let rejected = fixture
        .browser
        .post(
            "/account/password",
            &profile.csrf(),
            &[
                ("current_password", "correct-password"),
                ("password", "new-password"),
                ("password_confirmation", "other-password"),
            ],
        )
        .await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        !rejected.html.contains("Invalid credentials"),
        "{}",
        rejected.html
    );
    let field = rejected
        .html
        .split("<label")
        .find(|label| label.contains("name=\"password_confirmation\""))
        .expect("confirmation field");
    assert!(field.contains("aria-invalid=\"true\""), "{field}");
    assert!(field.contains("The passwords do not match"), "{field}");
    fixture.running.shutdown().await.unwrap();
}
