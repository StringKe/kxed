use super::support::{Browser, Fixture};
use kxed_core::http::StatusCode;
use kxed_livecell::fly::PanelAccess;

#[tokio::test]
async fn login_rotates_the_session_and_logout_revokes_the_original_viewer() {
    let mut fixture = Fixture::boot().await;
    let page = fixture.browser.get("/account/login").await;
    let original = fixture.browser.cookie.clone();
    let failed = fixture
        .browser
        .post(
            "/account/login",
            &page.csrf(),
            &[("username", "alice"), ("password", "bad-password")],
        )
        .await;
    assert_eq!(failed.status, StatusCode::UNAUTHORIZED);
    assert!(failed.html.contains("Invalid credentials"));
    assert!(failed.html.contains("value=\"alice\""));
    assert!(!failed.html.contains("bad-password"));
    assert_eq!(
        fixture
            .browser
            .post(
                "/account/login",
                "forged",
                &[("username", "alice"), ("password", "correct-password")]
            )
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(fixture.browser.login().await.status, StatusCode::SEE_OTHER);
    assert_ne!(fixture.browser.cookie, original);
    let viewer = fixture.viewer().await;
    assert!(fixture.accounts.is_session_valid(&viewer).await.unwrap());
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(
        fixture
            .browser
            .post("/account/logout", &profile.csrf(), &[])
            .await
            .status,
        StatusCode::SEE_OTHER
    );
    assert!(!fixture.accounts.is_session_valid(&viewer).await.unwrap());
    assert!(
        !fixture
            .accounts
            .allows("admin", &viewer, "/admin")
            .await
            .unwrap()
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn tenant_switch_is_authorized_and_old_page_identity_is_revoked() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let original = fixture.viewer().await;
    let profile = fixture.browser.get("/account/profile").await;
    let denied = fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "beta")])
        .await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);
    assert!(fixture.accounts.is_session_valid(&original).await.unwrap());
    let switched = fixture
        .browser
        .post("/account/tenant", &denied.csrf(), &[("tenant", "alpha")])
        .await;
    assert_eq!(switched.location.as_deref(), Some("/t/alpha/work"));
    assert!(!fixture.accounts.is_session_valid(&original).await.unwrap());
    let viewer = fixture.viewer().await;
    assert_eq!(viewer.tenant(), Some("alpha"));
    assert_eq!(
        fixture.browser.get("/t/beta/work").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        fixture.browser.get("/t/alpha/work").await.status,
        StatusCode::OK
    );
    fixture.directory.revoke_tenant();
    assert!(!fixture.accounts.is_session_valid(&viewer).await.unwrap());
    assert_eq!(
        fixture.browser.get("/t/alpha/work").await.status,
        StatusCode::FORBIDDEN
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn challenge_requires_two_factor_and_consumes_recovery_once() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    assert_eq!(
        fixture.browser.login().await.location.as_deref(),
        Some("/account/challenge")
    );
    assert!(
        fixture
            .browser
            .get("/who")
            .await
            .html
            .contains("\"subject\":null")
    );
    let page = fixture.browser.get("/account/challenge").await;
    let invalid = fixture
        .browser
        .post("/account/challenge", &page.csrf(), &[("code", "000000")])
        .await;
    assert_eq!(invalid.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        fixture
            .browser
            .post(
                "/account/challenge",
                &invalid.csrf(),
                &[("code", "recovery-code")]
            )
            .await
            .status,
        StatusCode::SEE_OTHER
    );
    let viewer = fixture.viewer().await;
    assert!(fixture.accounts.is_session_valid(&viewer).await.unwrap());
    let mut second = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    second.login().await;
    let page = second.get("/account/challenge").await;
    assert_eq!(
        second
            .post(
                "/account/challenge",
                &page.csrf(),
                &[("code", "recovery-code")]
            )
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    fixture.directory.revoke();
    assert!(!fixture.accounts.is_session_valid(&viewer).await.unwrap());
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn challenge_failures_are_limited_per_account_across_new_challenges() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    fixture.browser.login().await;
    let mut page = fixture.browser.get("/account/challenge").await;
    for _ in 0..super::service::CHALLENGE_FAILURES {
        page = fixture
            .browser
            .post("/account/challenge", &page.csrf(), &[("code", "000000")])
            .await;
        assert_eq!(page.status, StatusCode::UNAUTHORIZED);
    }
    let limited = fixture
        .browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    let mut second = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    second.login().await;
    let page = second.get("/account/challenge").await;
    let retried = second
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(retried.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(second.get("/who").await.html.contains("\"subject\":null"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_verified_challenge_survives_a_failed_login_write_without_spending_another_code() {
    let mut fixture = Fixture::with_auth_capacity(1).await;
    assert_eq!(fixture.browser.login().await.status, StatusCode::SEE_OTHER);
    fixture.directory.require_totp();
    let mut second = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    second.login().await;
    let page = second.get("/account/challenge").await;
    let full = second
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS);
    // 恢复入口必须回到保留的挑战：经账户页会绕回登录并新建一个未通过的挑战。
    assert!(
        full.html.contains("href=\"/account/challenge\""),
        "{}",
        full.html
    );
    assert!(
        !full.html.contains("href=\"/account/profile\""),
        "{}",
        full.html
    );
    let profile = fixture.browser.get("/account/profile").await;
    let logout = fixture
        .browser
        .post("/account/logout", &profile.csrf(), &[])
        .await;
    assert_eq!(logout.status, StatusCode::SEE_OTHER);
    let page = second.get("/account/challenge").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.html.contains("name=\"code\""), "{}", page.html);
    let retried = second
        .post("/account/challenge", &page.csrf(), &[("code", "")])
        .await;
    assert_eq!(retried.status, StatusCode::SEE_OTHER);
    assert!(
        second
            .get("/who")
            .await
            .html
            .contains("\"subject\":\"alice\"")
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn profile_saves_and_password_change_revokes_other_sessions() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let mut other = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    other.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let saved = fixture
        .browser
        .post(
            "/account/profile",
            &profile.csrf(),
            &[("display_name", "Alice Updated")],
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    let profile = fixture.browser.get("/account/profile").await;
    assert!(profile.html.contains("Alice Updated"));
    assert!(profile.html.contains("Profile saved"));
    let changed = fixture
        .browser
        .post(
            "/account/password",
            &profile.csrf(),
            &[
                ("current_password", "correct-password"),
                ("password", "new-password"),
                ("password_confirmation", "new-password"),
            ],
        )
        .await;
    assert_eq!(changed.location.as_deref(), Some("/account/login"));
    assert!(other.get("/who").await.html.contains("\"subject\":null"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn totp_setup_is_pending_until_confirmation_and_disable_revokes_authentication() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let before = fixture.viewer().await;
    let profile = fixture.browser.get("/account/profile").await;
    let setup = fixture
        .browser
        .post(
            "/account/totp-start",
            &profile.csrf(),
            &[("current_password", "correct-password")],
        )
        .await;
    assert!(setup.html.contains("test-secret"));
    assert!(setup.html.contains("recovery-code"));
    assert!(fixture.accounts.is_session_valid(&before).await.unwrap());
    let invalid = fixture
        .browser
        .post(
            "/account/totp-confirm",
            &setup.csrf(),
            &[("code", "000000")],
        )
        .await;
    assert_eq!(invalid.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        fixture
            .browser
            .post(
                "/account/totp-confirm",
                &invalid.csrf(),
                &[("code", "123456")]
            )
            .await
            .location
            .as_deref(),
        Some("/account/profile")
    );
    assert!(!fixture.accounts.is_session_valid(&before).await.unwrap());
    let viewer = fixture.viewer().await;
    let profile = fixture.browser.get("/account/profile").await;
    assert!(
        profile
            .html
            .contains("<li class=\"kxed-recovery-code\"><!--kx:t-->recovery-code<!--/kx:t--></li>"),
        "{}",
        profile.html
    );
    assert!(profile.html.contains("Disable two-factor authentication"));
    let refreshed = fixture.browser.get("/account/profile").await;
    assert!(
        !refreshed
            .html
            .contains("<li class=\"kxed-recovery-code\"><!--kx:t-->recovery-code<!--/kx:t--></li>"),
        "{}",
        refreshed.html
    );
    assert!(!refreshed.html.contains("data-kxed-recovery-codes-once"));
    fixture
        .browser
        .post(
            "/account/totp-disable",
            &refreshed.csrf(),
            &[("current_password", "correct-password"), ("code", "123456")],
        )
        .await;
    assert!(!fixture.accounts.is_session_valid(&viewer).await.unwrap());
    fixture.running.shutdown().await.unwrap();
}
