//! Panel 顶栏的租户切换器链到 GET `{base}/tenant`：确认页只给 POST 表单，提交后经账户 service 进入所选租户；确认页写出当前租户，「返回」回到菜单带来的站内地址。

use super::support::{Fixture, Reply};
use axum::http::StatusCode;
use kxed_livecell::fly::{AccountLinks, PanelAccess};
use kxed_livecell::Viewer;

#[tokio::test]
async fn fly_accounts_point_the_panel_account_menu_at_their_own_routes() {
    let mut fixture = Fixture::boot().await;
    assert_eq!(
        fixture.accounts.account_links(),
        Some(AccountLinks {
            profile: "/account/profile".to_string(),
            sessions: "/account/sessions".to_string(),
            logout: "/account/logout".to_string(),
            tenant: "/account/tenant".to_string(),
            stop_impersonating: "/account/stop-impersonating".to_string(),
        })
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_sole_remaining_tenant_is_selectable_until_the_session_selects_it() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    fixture.directory.leave_second_tenant();
    assert_eq!(fixture.viewer().await.tenant(), None);
    for url in ["/account/profile", "/account/profile?search=alpha"] {
        let profile = fixture.browser.get(url).await;
        assert_eq!(profile.status, StatusCode::OK);
        assert!(profile.html.contains("Switch to Alpha team"), "{url}");
        assert!(profile.html.contains("action=\"/account/tenant\""));
    }
    let form = fixture.browser.get("/account/profile").await;
    let switched = fixture
        .browser
        .post("/account/tenant", &form.csrf(), &[("tenant", "alpha")])
        .await;
    assert_eq!(switched.location.as_deref(), Some("/t/alpha/work"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));
    let profile = fixture.browser.get("/account/profile").await;
    assert!(!profile.html.contains("Switch to Alpha team"));
    fixture.running.shutdown().await.unwrap();
}

/// 确认页本身不改身份；确认表单的 POST 才轮换 session 并进入所选租户。
#[tokio::test]
async fn the_switch_page_confirms_and_its_form_enters_the_tenant() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let confirm = fixture.browser.get("/account/tenant?tenant=alpha").await;
    assert_eq!(confirm.status, StatusCode::OK, "{}", confirm.html);
    for expected in [
        "Switch to Alpha team",
        "action=\"/account/tenant\"",
        "value=\"alpha\"",
    ] {
        assert!(confirm.html.contains(expected), "{}", confirm.html);
    }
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

fn back_href(reply: &Reply) -> &str {
    // 确认页的返回链接在正文末尾，账户页有合法 return_to 时在顶栏，否则由品牌位链接回到租户首页。
    if let Some(href) = [
        "<a class=\"kxed-link\" href=\"",
        "kxed-account-back\" href=\"",
    ]
    .iter()
    .find_map(|marker| reply.html.rsplit_once(marker))
    .and_then(|(_, rest)| rest.split_once('"'))
    .map(|(href, _)| href)
    {
        return href;
    }
    if let Some((_, brand_tag)) = reply.html.split_once("class=\"kxed-brand\"") {
        let tag = brand_tag.split_once('>').map_or(brand_tag, |(t, _)| t);
        if let Some((_, rest)) = tag.split_once("href=\"") {
            if let Some((href, _)) = rest.split_once('"') {
                return href;
            }
        }
    }
    panic!("back link: {}", reply.html)
}

/// 从租户 alpha 的某一页打开切换 gamma 与退出的确认页：页面写出当前租户，「返回」回到那一页；站外地址回落到租户首页。
#[tokio::test]
async fn confirmation_pages_name_the_current_tenant_and_return_to_the_page() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let back = "%2Ft%2Falpha%2Fwork%3Fpage%3D2";
    let confirm = fixture
        .browser
        .get(&format!("/account/tenant?tenant=gamma&return_to={back}"))
        .await;
    assert_eq!(confirm.status, StatusCode::OK, "{}", confirm.html);
    assert!(
        confirm.html.contains("Current tenant: Alpha team"),
        "{}",
        confirm.html
    );
    assert!(
        confirm.html.contains("Switch to Gamma team"),
        "{}",
        confirm.html
    );
    assert_eq!(back_href(&confirm), "/t/alpha/work?page=2");
    let logout = fixture
        .browser
        .get(&format!("/account/logout?return_to={back}"))
        .await;
    assert_eq!(back_href(&logout), "/t/alpha/work?page=2");
    let profile = fixture
        .browser
        .get(&format!("/account/profile?return_to={back}"))
        .await;
    assert_eq!(back_href(&profile), "/t/alpha/work?page=2");

    let account = ["%2Faccount%2Flogout"];
    for hostile in kxed_core::testing::HOSTILE_RETURN_PATHS
        .iter()
        .chain(&account)
    {
        for page in ["tenant?tenant=gamma&", "logout?", "profile?"] {
            let path = format!("/account/{page}return_to={hostile}");
            let confirm = fixture.browser.get(&path).await;
            assert_eq!(back_href(&confirm), "/t/alpha/work", "{page}{hostile}");
        }
    }
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_switch_page_refuses_tenants_without_membership_and_anonymous_visitors() {
    let mut fixture = Fixture::boot().await;
    let anonymous = fixture.browser.get("/account/tenant?tenant=alpha").await;
    assert_eq!(anonymous.location.as_deref(), Some("/account/login"));
    // 会话过期后从顶栏打开的确认页与账户页把原页地址交给登录页，登录后回到那里；站外地址不转交。
    for page in ["tenant?tenant=alpha&", "logout?", "profile?"] {
        let path = format!("/account/{page}return_to=%2Ft%2Falpha%2Fwork%3Fpage%3D2");
        let expired = fixture.browser.get(&path).await;
        assert_eq!(
            expired.location.as_deref(),
            Some("/account/login?return_to=%2Ft%2Falpha%2Fwork%3Fpage%3D2"),
            "{page}"
        );
        let account = ["%2Faccount%2Flogout"];
        for hostile in kxed_core::testing::HOSTILE_RETURN_PATHS
            .iter()
            .chain(&account)
        {
            let path = format!("/account/{page}return_to={hostile}");
            let refused = fixture.browser.get(&path).await;
            assert_eq!(
                refused.location.as_deref(),
                Some("/account/login"),
                "{page}{hostile}"
            );
        }
    }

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

/// 租户不多时账户页不给搜索框；带 `search` 时只列名称或 id 匹配的租户，没有匹配时说明原因，搜索表单保留原页地址。
#[tokio::test]
async fn the_account_page_searches_the_tenant_group() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let plain = fixture.browser.get("/account/profile").await;
    assert!(!plain.html.contains("role=\"search\""), "{}", plain.html);
    let back = "return_to=%2Ft%2Falpha%2Fwork";
    let found = fixture
        .browser
        .get(&format!("/account/profile?search=GAM&{back}"))
        .await;
    assert!(
        found.html.contains("Switch to Gamma team"),
        "{}",
        found.html
    );
    assert!(
        !found.html.contains("Switch to Alpha team"),
        "{}",
        found.html
    );
    let search = found.html.find("role=\"search\"").expect("search form");
    let gamma = found.html.find("Switch to Gamma team").unwrap();
    assert!(search < gamma, "the search box heads the tenant group");
    assert!(
        found.html.contains("value=\"/t/alpha/work\""),
        "{}",
        found.html
    );
    assert!(
        found
            .html
            .contains("href=\"/account/profile?return_to=%2Ft%2Falpha%2Fwork\""),
        "clear search keeps the return address: {}",
        found.html
    );
    // 没有匹配时组标题、搜索框、空态说明与「清除搜索」仍在，不落进会话组。
    let none = fixture.browser.get("/account/profile?search=zzz").await;
    for expected in [
        "<h2 id=\"kxed-account-tenants-heading\"><!--kx:t-->Tenants<!--/kx:t--></h2>",
        "No tenant matches this search.",
        "href=\"/account/profile\"",
        "Clear search",
    ] {
        assert!(none.html.contains(expected), "{expected}: {}", none.html);
    }
    let heading = none.html.find("kxed-account-tenants-heading").unwrap();
    let session = none
        .html
        .find("><!--kx:t-->Session<!--/kx:t--></h2>")
        .unwrap();
    assert!(heading < session, "{}", none.html);
    fixture.running.shutdown().await.unwrap();
}
