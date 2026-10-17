//! Panel 顶栏的租户切换器链到 GET `{base}/tenant`：确认页只给 POST 表单，提交后经账户 service 进入所选租户。

use super::support::Fixture;
use axum::http::StatusCode;
use kxed_livecell::Viewer;
use kxed_livecell_fly::{AccountLinks, PanelAccess};

#[tokio::test]
async fn fly_accounts_point_the_panel_account_menu_at_their_own_routes() {
    let mut fixture = Fixture::boot().await;
    assert_eq!(
        fixture.accounts.account_links(),
        Some(AccountLinks {
            profile: "/account/profile".to_string(),
            sign_out: "/account/logout".to_string(),
            switch_tenant: "/account/tenant".to_string(),
        })
    );
    fixture.running.shutdown().await.unwrap();
}

/// 确认页本身不改身份；确认表单的 POST 才轮换 session 并进入所选租户。
#[tokio::test]
async fn the_switch_page_confirms_and_its_form_enters_the_tenant() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let confirm = fixture.browser.get("/account/tenant?tenant=alpha").await;
    assert_eq!(confirm.status, StatusCode::OK, "{}", confirm.html);
    assert!(
        confirm.html.contains("Switch to Alpha team"),
        "{}",
        confirm.html
    );
    assert!(
        confirm.html.contains("action=\"/account/tenant\""),
        "{}",
        confirm.html
    );
    assert!(confirm.html.contains("value=\"alpha\""), "{}", confirm.html);
    assert_eq!(fixture.viewer().await.tenant(), None);

    let switched = fixture
        .browser
        .post("/account/tenant", &confirm.csrf(), &[("tenant", "alpha")])
        .await;
    assert_eq!(switched.location.as_deref(), Some("/t/alpha/work"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));

    // 已在所选租户里时直接回到它的后台。
    let again = fixture.browser.get("/account/tenant?tenant=alpha").await;
    assert_eq!(again.location.as_deref(), Some("/t/alpha/work"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_switch_page_refuses_tenants_without_membership_and_anonymous_visitors() {
    let mut fixture = Fixture::boot().await;
    let anonymous = fixture.browser.get("/account/tenant?tenant=alpha").await;
    assert_eq!(anonymous.location.as_deref(), Some("/account/login"));

    fixture.browser.login().await;
    for path in ["/account/tenant?tenant=beta", "/account/tenant"] {
        let refused = fixture.browser.get(path).await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{path}");
        assert!(
            refused
                .html
                .contains("The account is not a member of this tenant"),
            "{}",
            refused.html
        );
        assert!(!refused.html.contains("<form"), "{}", refused.html);
    }
    let viewer: Viewer = fixture.viewer().await;
    assert_eq!(viewer.tenant(), None);
    fixture.running.shutdown().await.unwrap();
}
