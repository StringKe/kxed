use super::support::Fixture;
use kxed_core::http::StatusCode;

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

/// 账户页上修改密码与 TOTP 表单都有 current_password：字段错误必须标在实际提交的那张表单里，且缺填不能显示成凭据错误。
#[tokio::test]
async fn a_missing_totp_field_is_reported_on_the_submitted_form() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    fixture.directory.require_totp();
    let profile = fixture.browser.get("/account/profile").await;
    let rejected = fixture
        .browser
        .post(
            "/account/totp-disable",
            &profile.csrf(),
            &[("current_password", "correct-password")],
        )
        .await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        !rejected.html.contains("Invalid credentials"),
        "{}",
        rejected.html
    );
    let form = |action: &str| {
        rejected
            .html
            .split("<form")
            .find(|form| form.contains(&format!("action=\"{action}\"")))
            .unwrap_or_else(|| panic!("{action} form"))
            .to_string()
    };
    let disable = form("/account/totp-disable");
    let code = disable
        .split("<label")
        .find(|label| label.contains("name=\"code\""))
        .expect("code field");
    assert!(code.contains("aria-invalid=\"true\""), "{code}");
    assert!(code.contains("This field is required"), "{code}");
    assert!(
        !form("/account/password").contains("aria-invalid"),
        "{}",
        rejected.html
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_missing_totp_confirmation_code_is_reported_on_its_field() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let setup = fixture
        .browser
        .post(
            "/account/totp-start",
            &profile.csrf(),
            &[("current_password", "correct-password")],
        )
        .await;
    let material = [
        "test-secret",
        "otpauth://totp/test?secret=test-secret",
        "recovery-code",
    ];
    let present = |html: &str| material.map(|item| html.contains(&format!(">{item}<")));
    assert_eq!(present(&setup.html), [true; 3]);
    let mut page = setup;
    for retry in 1..=3 {
        page = fixture
            .browser
            .post("/account/totp-confirm", &page.csrf(), &[("code", "")])
            .await;
        assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(present(&page.html), [true; 3], "retry={retry}");
        assert!(!page.html.contains("Invalid credentials"));
        let code = page
            .html
            .split("<label")
            .find(|label| label.contains("name=\"code\""))
            .expect("code field");
        assert!(code.contains("aria-invalid=\"true\""), "{code}");
    }
    fixture.running.shutdown().await.unwrap();
}

/// 提取器拒绝的表单保留 422，结论页说明表单无法处理并重新打开提交它的账户页，不冒充无权或凭据错误。
#[tokio::test]
async fn a_form_the_extractor_rejects_explains_itself_and_reopens_the_form() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let rejected = fixture
        .browser
        .post(
            "/account/profile",
            &profile.csrf(),
            &[("display_name", "Alice"), ("unexpected", "1")],
        )
        .await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        rejected.html.contains(
            "The submitted form cannot be processed; reload the page and fill it in again"
        ),
        "{}",
        rejected.html
    );
    let extra = rejected
        .html
        .split_once("class=\"kxed-result-extra\"")
        .expect("recovery")
        .1;
    assert!(extra.contains("href=\"/account/profile\""), "{extra}");
    assert!(extra.contains("Reload the page"), "{extra}");
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_missing_challenge_code_is_reported_on_its_field() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let page = fixture.browser.get("/account/challenge").await;
    let rejected = fixture
        .browser
        .post("/account/challenge", &page.csrf(), &[("code", "")])
        .await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        !rejected.html.contains("Invalid credentials"),
        "{}",
        rejected.html
    );
    let code = rejected
        .html
        .split("<label")
        .find(|label| label.contains("name=\"code\""))
        .expect("code field");
    assert!(code.contains("aria-invalid=\"true\""), "{code}");
    assert!(code.contains("This field is required"), "{code}");
    fixture.running.shutdown().await.unwrap();
}
