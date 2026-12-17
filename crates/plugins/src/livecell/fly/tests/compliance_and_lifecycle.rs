use crate::livecell::{FlyAccountConfig, RequireTotpPolicy};
use kxed_core::{ConfigLoader, ConfigSection};

#[test]
fn fly_account_config_parses_compliance_policies_and_validates() {
    let off: FlyAccountConfig = serde_json::from_value(FlyAccountConfig::defaults()).unwrap();
    assert!(!off.force_password_change_on_reset);
    assert_eq!(off.require_totp, RequireTotpPolicy::Off);
    assert!(off.protected_usernames.is_empty());
    off.validate().unwrap();

    let mut cfg_all = FlyAccountConfig::defaults();
    cfg_all["force_password_change_on_reset"] = serde_json::json!(true);
    cfg_all["require_totp"] = serde_json::json!(true);
    cfg_all["protected_usernames"] = serde_json::json!(["root", "superadmin"]);
    let all: FlyAccountConfig = serde_json::from_value(cfg_all).unwrap();
    assert!(all.force_password_change_on_reset);
    assert_eq!(all.require_totp, RequireTotpPolicy::All);
    assert_eq!(all.protected_usernames, vec!["root", "superadmin"]);
    all.validate().unwrap();

    let mut cfg_roles = FlyAccountConfig::defaults();
    cfg_roles["require_totp"] = serde_json::json!(["admin", "owner"]);
    let roles: FlyAccountConfig = serde_json::from_value(cfg_roles).unwrap();
    assert_eq!(
        roles.require_totp,
        RequireTotpPolicy::Roles(vec!["admin".into(), "owner".into()])
    );
    roles.validate().unwrap();

    let mut bad = FlyAccountConfig::defaults();
    bad["protected_usernames"] = serde_json::json!([""]);
    let bad_cfg: FlyAccountConfig = serde_json::from_value(bad).unwrap();
    assert!(bad_cfg.validate().is_err());

    let _ = ConfigLoader::new().load().unwrap();
}

#[tokio::test]
async fn role_scoped_require_totp_redirects_on_login_and_panel_get_without_clearing_cookie() {
    use super::support::Fixture;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    let mut fixture = Fixture::single_tenant_with_require_totp(serde_json::json!(true)).await;
    let login_reply = fixture.browser.login().await;
    assert_eq!(login_reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        login_reply.location.as_deref(),
        Some("/account/totp/setup"),
        "login landing must bind tenant before checking role-scoped require_totp"
    );

    let cookie = fixture.browser.cookie.clone().expect("session cookie");
    let panel_req = Request::builder()
        .method("GET")
        .uri("/t/alpha/work")
        .header(header::ACCEPT, "text/html,application/xhtml+xml")
        .header("sec-fetch-mode", "navigate")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let panel_resp = fixture
        .browser
        .router
        .clone()
        .oneshot(panel_req)
        .await
        .unwrap();
    assert_eq!(panel_resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        panel_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/totp/setup"),
        "panel GET blocked by pending compliance must 303 redirect instead of silent 403"
    );
    let cleared = panel_resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.contains("Max-Age=0"));
    assert!(
        !cleared,
        "compliance redirect must keep the authenticated session cookie intact"
    );

    let setup_reply = fixture.browser.get("/account/totp/setup").await;
    assert_eq!(setup_reply.status, StatusCode::OK);
    assert!(
        setup_reply.html.contains(r#"action="/account/totp/setup""#),
        "{}",
        setup_reply.html
    );
    assert!(
        !setup_reply.html.contains(r#"action="/account/profile""#),
        "standalone TOTP setup must not render profile cards"
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn first_login_flow_changes_password_keeps_current_session_revokes_others_then_binds_totp_and_returns_to_target(
) {
    use super::support::{Browser, Fixture};
    use axum::http::StatusCode;

    let mut fixture = Fixture::single_tenant_with_require_totp(serde_json::json!(true)).await;
    fixture.directory.require_password_change();

    // 另一台设备先建立一个会话，用于验证首次改密后其余会话立即失效
    let mut other_device = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    let other_login = other_device.login().await;
    assert_eq!(other_login.status, StatusCode::SEE_OTHER);
    let other_who_before = other_device.get("/who").await;
    assert!(other_who_before.html.contains("\"alice\""));

    // 新员工访问受保护页面触发登录（带 return_to）
    let login_page = fixture
        .browser
        .get("/account/login?return_to=%2Ft%2Falpha%2Fwork")
        .await;
    assert_eq!(login_page.status, StatusCode::OK);
    let login_reply = fixture
        .browser
        .post(
            "/account/login",
            &login_page.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(login_reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        login_reply.location.as_deref(),
        Some("/account/password/setup")
    );

    // 必须改密期间尝试直接访问个人资料页会被导向独立首次改密页
    let profile_redirect = fixture.browser.get("/account/profile").await;
    assert_eq!(profile_redirect.status, StatusCode::SEE_OTHER);
    assert_eq!(
        profile_redirect.location.as_deref(),
        Some("/account/password/setup")
    );

    // 独立首次改密页：只有新密码与确认新密码两个框和一个主按钮，不含当前密码、个人资料卡片
    let setup_zh = fixture
        .browser
        .get_in("/account/password/setup", "zh-CN")
        .await;
    assert_eq!(setup_zh.status, StatusCode::OK);
    assert!(setup_zh.html.contains("name=\"password\""));
    assert!(setup_zh.html.contains("name=\"password_confirmation\""));
    assert!(!setup_zh.html.contains("name=\"current_password\""));
    assert!(!setup_zh.html.contains("action=\"/account/profile\""));
    assert!(!setup_zh.html.contains("action=\"/account/totp-start\""));
    assert!(setup_zh.html.contains("kxed-button kxed-color-primary"));

    // 密码太短时原地报错（422）
    let short_reply = fixture
        .browser
        .post(
            "/account/password/setup",
            &setup_zh.csrf(),
            &[
                ("password", "short"),
                ("password_confirmation", "short"),
                ("next", "/t/alpha/work"),
            ],
        )
        .await;
    assert_eq!(short_reply.status, StatusCode::UNPROCESSABLE_ENTITY);

    // 提交合规新密码：当前会话保持登录、其余会话失效、直接进入独立两步验证绑定页
    let changed = fixture
        .browser
        .post(
            "/account/password/setup",
            &short_reply.csrf(),
            &[
                ("password", "New-Strong-Password-2026!"),
                ("password_confirmation", "New-Strong-Password-2026!"),
                ("next", "/t/alpha/work"),
            ],
        )
        .await;
    assert_eq!(changed.status, StatusCode::SEE_OTHER);
    assert_eq!(changed.location.as_deref(), Some("/account/totp/setup"));
    assert_eq!(
        fixture.directory.current_password(),
        "New-Strong-Password-2026!"
    );

    // 当前会话仍处于有效登录态，无需重新登录
    let who_after = fixture.browser.get("/who").await;
    assert!(
        who_after.html.contains("\"alice\""),
        "current session must stay signed in after first-login password setup: {}",
        who_after.html
    );

    // 另一台设备的旧会话必须已经失效
    let other_who_after = other_device.get("/who").await;
    assert!(
        other_who_after.html.contains("\"subject\":null"),
        "other sessions must be revoked after password setup: {}",
        other_who_after.html
    );

    // 独立两步验证绑定页：不回个人资料页，展示密钥与恢复码
    let totp_page = fixture.browser.get("/account/totp/setup").await;
    assert_eq!(totp_page.status, StatusCode::OK);
    assert!(totp_page.html.contains("test-secret"));
    assert!(totp_page.html.contains("recovery-code"));
    assert!(!totp_page.html.contains("action=\"/account/profile\""));

    // 恶意外部 next 必须被开放跳转防护丢弃；合法站内路径保留并自动跳转
    let evil_attempt = fixture
        .browser
        .post(
            "/account/totp/setup",
            &totp_page.csrf(),
            &[("code", "000000"), ("next", "https://evil.example/steal")],
        )
        .await;
    assert_eq!(evil_attempt.status, StatusCode::UNAUTHORIZED);
    assert!(evil_attempt.html.contains("test-secret"));

    // 输入正确验证码：绑定成功并自动进入原本要去的 /t/alpha/work
    let bound = fixture
        .browser
        .post(
            "/account/totp/setup",
            &evil_attempt.csrf(),
            &[("code", "123456")],
        )
        .await;
    assert_eq!(bound.status, StatusCode::SEE_OTHER);
    assert_eq!(bound.location.as_deref(), Some("/t/alpha/work"));

    // 已完成全部合规项，进入个人资料页检查卡片按钮统一为同级样式（无某张卡片独享 primary）
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        !profile.html.contains("kxed-button kxed-color-primary"),
        "profile cards must share peer-level button styling without a lone primary button"
    );
    assert!(profile.html.contains("kxed-button kxed-button-default"));

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn password_setup_without_current_password_rejects_non_forced_account_and_invalid_session() {
    use super::support::{Browser, Fixture};
    use axum::http::StatusCode;

    let mut fixture = Fixture::single_tenant().await;

    // 1. 普通已登录账号（must_change_password = false）直接 POST /account/password/setup 必须被拒绝
    let login = fixture.browser.login().await;
    assert_eq!(login.status, StatusCode::SEE_OTHER);
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    let denied = fixture
        .browser
        .post(
            "/account/password/setup",
            &profile.csrf(),
            &[
                ("password", "Attempted-Hijack-Password-2026!"),
                ("password_confirmation", "Attempted-Hijack-Password-2026!"),
            ],
        )
        .await;
    assert_eq!(
        denied.status,
        StatusCode::FORBIDDEN,
        "account not in must_change_password must be rejected"
    );
    assert_eq!(fixture.directory.current_password(), "correct-password");

    // 2. 未登录/会话失效时直接 POST /account/password/setup 必须被拒绝
    fixture.directory.require_password_change();
    let mut anon = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    let login_page = anon.get("/account/login").await;
    let unauth = anon
        .post(
            "/account/password/setup",
            &login_page.csrf(),
            &[
                ("password", "Attempted-Anon-Password-2026!"),
                ("password_confirmation", "Attempted-Anon-Password-2026!"),
            ],
        )
        .await;
    assert_eq!(
        unauth.status,
        StatusCode::UNAUTHORIZED,
        "unauthenticated session must be rejected"
    );
    assert_eq!(fixture.directory.current_password(), "correct-password");

    // 3. 安全戳已失效的旧会话提交 POST /account/password/setup 必须被拒绝
    let setup_page = fixture.browser.get("/account/password/setup").await;
    assert_eq!(setup_page.status, StatusCode::OK);
    let csrf = setup_page.csrf();
    fixture.directory.revoke();
    let revoked = fixture
        .browser
        .post(
            "/account/password/setup",
            &csrf,
            &[
                ("password", "Attempted-Revoked-Password-2026!"),
                ("password_confirmation", "Attempted-Revoked-Password-2026!"),
            ],
        )
        .await;
    assert_eq!(
        revoked.status,
        StatusCode::UNAUTHORIZED,
        "revoked session must be rejected"
    );
    assert_eq!(fixture.directory.current_password(), "correct-password");

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_totp_role_enters_original_target_directly_after_forced_password_setup() {
    use super::support::Fixture;
    use axum::http::StatusCode;

    let mut fixture = Fixture::single_tenant().await;
    fixture.directory.require_password_change();

    let login_page = fixture
        .browser
        .get("/account/login?return_to=%2Ft%2Falpha%2Fwork")
        .await;
    let login = fixture
        .browser
        .post(
            "/account/login",
            &login_page.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(login.status, StatusCode::SEE_OTHER);
    assert_eq!(login.location.as_deref(), Some("/account/password/setup"));

    let setup = fixture.browser.get("/account/password/setup").await;
    let done = fixture
        .browser
        .post(
            "/account/password/setup",
            &setup.csrf(),
            &[
                ("password", "Regular-User-New-Password-2026!"),
                ("password_confirmation", "Regular-User-New-Password-2026!"),
            ],
        )
        .await;
    assert_eq!(done.status, StatusCode::SEE_OTHER);
    assert_eq!(done.location.as_deref(), Some("/t/alpha/work"));

    fixture.running.shutdown().await.unwrap();
}
