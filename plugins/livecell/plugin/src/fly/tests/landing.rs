//! 登录后的落点：未登录被拒的页面带 `return_to` 链到登录页，登录（含两步验证）后回到原地址，地址写的租户经账户 service 进入；
//! 没有原地址且只属于一个租户时直接进入它，否则停在账户页；站外与账户路由的地址不接受。

use super::support::{Fixture, Reply};
use axum::http::StatusCode;

async fn login_from(fixture: &mut Fixture, login_page: &str) -> Reply {
    let page = fixture.browser.get(login_page).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    fixture
        .browser
        .post(
            "/account/login",
            &page.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await
}

#[tokio::test]
async fn a_denied_visitor_signs_in_and_lands_on_the_page_in_its_tenant() {
    let mut fixture = Fixture::boot().await;
    let denied = fixture.browser.open("/t/alpha/work?tab=2").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{}", denied.html);
    let sign_in = "/account/login?return_to=%2Ft%2Falpha%2Fwork%3Ftab%3D2";
    assert!(
        denied.html.contains(&format!("href=\"{sign_in}\"")),
        "{}",
        denied.html
    );
    assert!(
        denied.html.contains("Sign in to continue"),
        "{}",
        denied.html
    );
    let signed_in = login_from(&mut fixture, sign_in).await;
    assert_eq!(signed_in.location.as_deref(), Some("/t/alpha/work?tab=2"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));
    assert_eq!(
        fixture.browser.get("/t/alpha/work").await.status,
        StatusCode::OK
    );

    // 原地址只用一次：退出后再登录回到账户页。
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/logout", &profile.csrf(), &[])
        .await;
    let again = login_from(&mut fixture, "/account/login").await;
    assert_eq!(again.location.as_deref(), Some("/account/profile"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_original_page_survives_the_two_factor_challenge() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.require_totp();
    let login = login_from(&mut fixture, "/account/login?return_to=%2Ft%2Fgamma%2Fwork").await;
    assert_eq!(login.location.as_deref(), Some("/account/challenge"));
    let page = fixture.browser.get("/account/challenge").await;
    let verified = fixture
        .browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(verified.location.as_deref(), Some("/t/gamma/work"));
    assert_eq!(fixture.viewer().await.tenant(), Some("gamma"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_sole_tenant_is_entered_and_several_stay_on_the_account_page() {
    let mut fixture = Fixture::boot().await;
    let several = login_from(&mut fixture, "/account/login").await;
    assert_eq!(several.location.as_deref(), Some("/account/profile"));
    assert_eq!(fixture.viewer().await.tenant(), None);
    fixture.running.shutdown().await.unwrap();

    let mut fixture = Fixture::boot().await;
    fixture.directory.leave_second_tenant();
    let sole = login_from(&mut fixture, "/account/login").await;
    assert_eq!(sole.location.as_deref(), Some("/t/alpha/work"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));
    fixture.running.shutdown().await.unwrap();
}

/// 再次打开登录页时不带或带不合格的 `return_to`，上一次留下的原地址随之删除，登录后不回到那里。
#[tokio::test]
async fn reopening_the_login_page_without_a_valid_return_to_drops_the_previous_one() {
    let mut fixture = Fixture::boot().await;
    for reopened in [
        "/account/login",
        "/account/login?return_to=%2Faccount%2Flogout",
    ] {
        let left = fixture
            .browser
            .get("/account/login?return_to=%2Ft%2Falpha%2Fwork")
            .await;
        assert_eq!(left.status, StatusCode::OK, "{}", left.html);
        let signed_in = login_from(&mut fixture, reopened).await;
        assert_eq!(
            signed_in.location.as_deref(),
            Some("/account/profile"),
            "{reopened}"
        );
        let profile = fixture.browser.get("/account/profile").await;
        fixture
            .browser
            .post("/account/logout", &profile.csrf(), &[])
            .await;
    }
    fixture.running.shutdown().await.unwrap();
}

/// 站外、协议相对、反斜杠、带 TAB 或换行与账户路由本身的地址不接受；写着非成员租户的站内地址照原样打开，由 Panel 给出 403。
#[tokio::test]
async fn foreign_or_account_addresses_are_ignored_and_other_tenants_are_not_entered() {
    let mut fixture = Fixture::boot().await;
    let account = ["%2Faccount%2Flogout"];
    for hostile in kxed_core::testing::HOSTILE_RETURN_PATHS
        .iter()
        .chain(&account)
    {
        let path = format!("/account/login?return_to={hostile}");
        let signed_in = login_from(&mut fixture, &path).await;
        assert_eq!(
            signed_in.location.as_deref(),
            Some("/account/profile"),
            "{hostile}"
        );
        let profile = fixture.browser.get("/account/profile").await;
        fixture
            .browser
            .post("/account/logout", &profile.csrf(), &[])
            .await;
    }
    let other = login_from(&mut fixture, "/account/login?return_to=%2Ft%2Fbeta%2Fwork").await;
    assert_eq!(other.location.as_deref(), Some("/t/beta/work"));
    assert_eq!(fixture.viewer().await.tenant(), None);
    fixture.running.shutdown().await.unwrap();
}
