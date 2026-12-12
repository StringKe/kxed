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
        Some("/account/profile?required=totp"),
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
        Some("/account/profile?required=totp"),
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

    let profile_reply = fixture.browser.get("/account/profile?required=totp").await;
    assert_eq!(profile_reply.status, StatusCode::OK);
    fixture.running.shutdown().await.unwrap();
}
