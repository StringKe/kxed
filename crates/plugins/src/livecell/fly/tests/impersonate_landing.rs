//! 模拟登录的落点：运维所在租户的 home 常是他无权的业务页，确认页的「返回后台」（没有 `return_to` 时）、进入模拟与退出模拟都落到不带租户的后台首页；模拟期间那里带着与 Panel 页首相同的横幅。

use super::impersonate::Fixture;
use kxed_core::http::StatusCode;

const PROFILE: &str = "/account/profile";

#[tokio::test]
async fn impersonation_lands_on_the_tenantless_home_with_the_banner() {
    let mut fixture = Fixture::boot().await;
    let accounts = fixture
        .running
        .require_state::<crate::livecell::FlyAccounts>()
        .unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("ops", "Ops").await.unwrap();
    admin
        .add_member_in_tenant(fixture.root, "ops", "operator")
        .await
        .unwrap();
    let mut browser = fixture.signed_in("root").await;
    let alice = fixture.alice.to_string();
    let before = browser.get(PROFILE).await;
    assert!(
        before.html.contains("href=\"/t/ops/admin\""),
        "the operator signs in to the ops tenant: {}",
        before.html
    );

    let confirm = browser
        .get(&format!("/account/impersonate?user={alice}"))
        .await;
    assert_eq!(confirm.status, StatusCode::OK, "{}", confirm.html);
    assert!(
        confirm.html.contains(&format!("href=\"{PROFILE}\"")),
        "the back link leaves the operator tenant's home: {}",
        confirm.html
    );
    assert!(!confirm.html.contains("/t/ops/admin"), "{}", confirm.html);
    let returned = browser
        .get(&format!(
            "/account/impersonate?user={alice}&return_to=%2Ft%2Fops%2Fusers"
        ))
        .await;
    assert!(
        returned.html.contains("href=\"/t/ops/users\""),
        "{}",
        returned.html
    );

    let entered = browser
        .post("/account/impersonate", &confirm.csrf(), &[("user", &alice)])
        .await;
    assert_eq!(
        entered.location.as_deref(),
        Some(PROFILE),
        "{}",
        entered.html
    );
    let profile = browser.get(PROFILE).await;
    assert!(
        profile.html.contains("You are acting as alice"),
        "{}",
        profile.html
    );
    assert!(
        profile
            .html
            .contains("href=\"/account/stop-impersonating\""),
        "{}",
        profile.html
    );

    let stop = browser.get("/account/stop-impersonating").await;
    let back = browser
        .post("/account/stop-impersonating", &stop.csrf(), &[])
        .await;
    assert_eq!(back.location.as_deref(), Some(PROFILE), "{}", back.html);
    let profile = browser.get(PROFILE).await;
    assert!(
        !profile.html.contains("You are acting as"),
        "{}",
        profile.html
    );
    fixture.running.shutdown().await.unwrap();
}
