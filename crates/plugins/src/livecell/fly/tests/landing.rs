//! 登录后的落点：未登录被拒的页面带 `return_to` 链到登录页，登录（含两步验证）后回到原地址，地址写的租户经账户 service 进入；原地址不写租户且只属于一个租户时直接进入它，没有原地址时否则停在账户页；站外与账户路由的地址不接受。

use super::support::{Fixture, Reply};
use crate::livecell::LivecellPlugin;
use axum::http::StatusCode;
use kxed_livecell::{Html, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx};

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

#[tokio::test]
async fn the_login_page_shows_the_application_subheading_under_its_title() {
    let mut fixture = Fixture::with_login_subheading("Demo account: demo").await;
    let page = fixture.browser.get("/account/login").await;
    let heading = page.html.find("kxed-simple-page-heading").expect("heading");
    let note = page.html.find("Demo account: demo").expect("subheading");
    let form = page.html.find("<form").expect("form");
    assert!(heading < note && note < form, "{}", page.html);
    let mut plain = Fixture::boot().await;
    let bare = plain.browser.get("/account/login").await;
    let subheading = "<p class=\"kxed-simple-page-subheading\">";
    assert!(page.html.contains(subheading), "{}", page.html);
    assert!(!bare.html.contains(subheading), "{}", bare.html);
    plain.running.shutdown().await.unwrap();
    fixture.running.shutdown().await.unwrap();
}

/// 原地址不带租户段（单租户后台的 Panel 首页就是这样）时同样进入唯一的租户，回到原地址后 Panel 不因没有当前租户拒绝。
#[tokio::test]
async fn an_address_without_a_tenant_segment_still_enters_the_sole_tenant() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.leave_second_tenant();
    let signed_in = login_from(&mut fixture, "/account/login?return_to=%2Freports").await;
    assert_eq!(signed_in.location.as_deref(), Some("/reports"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));
    fixture.running.shutdown().await.unwrap();
}

struct Denied;

impl LiveComponent for Denied {
    async fn mount(&mut self, _: &mut MountCtx<'_>) -> LiveResult {
        Err(LiveError::forbidden("denied"))
    }

    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::default()
    }
}

/// 会话没有当前租户时，不写租户段的页面被拒同样给出去账户页选租户的出口。
#[tokio::test]
async fn a_denied_page_without_a_current_tenant_offers_the_account_page() {
    let livecell = LivecellPlugin::new().page("/plain", || Denied).unwrap();
    let mut fixture = Fixture::with_livecell(livecell).await;
    let signed_in = login_from(&mut fixture, "/account/login").await;
    assert_eq!(signed_in.location.as_deref(), Some("/account/profile"));
    let denied = fixture.browser.open("/plain").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{}", denied.html);
    assert!(
        denied.html.contains("href=\"/account/profile\""),
        "{}",
        denied.html
    );
    assert!(
        denied.html.contains("Go to your account to switch tenant"),
        "{}",
        denied.html
    );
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

#[tokio::test]
async fn custom_login_field_and_profile_identifiers_render_in_html() {
    use crate::auth::{AuthPlugin, MemoryAuthStore};
    use crate::livecell::fly::{
        AccountIdentifier, FlyAccountPlugin, FlyAccounts, LoginFieldConfig,
    };
    use crate::session::SessionPlugin;
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::fly::account::{
        AccountError, AccountLogin, AccountPrincipal, AccountProfile, AccountService,
    };
    use kxed_livecell::{Text, Viewer};
    use std::net::IpAddr;
    use std::sync::Arc;

    struct MultiIdService;
    impl AccountService for MultiIdService {
        async fn login(
            &self,
            identifier: &str,
            password: &str,
            _: Option<IpAddr>,
        ) -> Result<AccountLogin, AccountError> {
            if matches!(identifier, "alice@corp.io" | "13800138000" | "E-007")
                && password == "secret"
            {
                Ok(AccountLogin::Authenticated(AccountPrincipal {
                    subject: "7".to_owned(),
                    security_stamp: "s1".to_owned(),
                }))
            } else {
                Err(AccountError::InvalidCredentials)
            }
        }
        async fn is_session_valid(&self, _: &Viewer, stamp: &str) -> Result<bool, AccountError> {
            Ok(stamp == "s1")
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(true)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Ok(
                AccountProfile::with_identifier("alice@corp.io", "Alice", false).with_identifiers(
                    [
                        AccountIdentifier::new("email", "alice@corp.io"),
                        AccountIdentifier::new("phone", "13800138000"),
                        AccountIdentifier::new("employee_no", "E-007"),
                    ],
                ),
            )
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
    }

    let accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", MultiIdService)
            .unwrap()
            .with_login_field(
                LoginFieldConfig::new(Text::plain("Email / Phone / Employee No"))
                    .with_placeholder(Text::plain("Enter email, phone or employee no"))
                    .with_input_type("email")
                    .with_autocomplete("email"),
            ),
    );
    let store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let mut browser = super::support::Browser {
        router: running.http().unwrap(),
        cookie: None,
    };

    let login_page = browser.get("/account/login").await;
    assert!(
        login_page.html.contains("Email / Phone / Employee No"),
        "{}",
        login_page.html
    );
    assert!(
        login_page
            .html
            .contains("placeholder=\"Enter email, phone or employee no\""),
        "{}",
        login_page.html
    );
    assert!(
        login_page.html.contains("type=\"email\""),
        "{}",
        login_page.html
    );
    assert!(
        login_page.html.contains("autocomplete=\"email\""),
        "{}",
        login_page.html
    );

    let signed_in = browser
        .post(
            "/account/login",
            &login_page.csrf(),
            &[("username", "E-007"), ("password", "secret")],
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);

    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK);
    assert!(
        profile.html.contains("kxed-account-identifiers"),
        "{}",
        profile.html
    );
    assert!(profile.html.contains("alice@corp.io"), "{}", profile.html);
    assert!(profile.html.contains("13800138000"), "{}", profile.html);
    assert!(profile.html.contains("E-007"), "{}", profile.html);
    assert!(profile.html.contains("Employee ID"), "{}", profile.html);
    assert!(!profile.html.contains(">employee_no<"), "{}", profile.html);

    running.shutdown().await.unwrap();
}
