//! 单租户/单组织模式测试：覆盖 `Tenancy` 配置默认 `Single`、唯一租户自动隐藏、`Tenancy::Single` 隐藏（顶栏、账户页、403 无权页、登录/两步挑战/切换页与无状态 SSO Cookie 签发顺序）、启动自动初始化默认组织与 `TenantsResource` 解耦。

use super::support::Fixture;
use crate::livecell::{FlyAccountConfig, Tenancy};
use kxed_core::ConfigSection;
use kxed_core::http::StatusCode;
use kxed_livecell::fly::PanelAccess;

#[test]
fn tenancy_config_defaults_single_and_accepts_multi() {
    let default: FlyAccountConfig = serde_json::from_value(FlyAccountConfig::defaults()).unwrap();
    assert_eq!(default.tenancy, Tenancy::Single);
    default.validate().unwrap();

    let mut multi_json = FlyAccountConfig::defaults();
    multi_json["tenancy"] = serde_json::json!("multi");
    let multi: FlyAccountConfig = serde_json::from_value(multi_json).unwrap();
    assert_eq!(multi.tenancy, Tenancy::Multi);
    multi.validate().unwrap();
}

#[tokio::test]
async fn sole_tenant_auto_hides_switcher_and_profile_tenants_card() {
    let mut fixture = Fixture::boot().await;
    fixture.directory.leave_second_tenant();

    // 登录自动静默绑定唯一租户并直达后台，不落到 /account/profile 选择租户。
    let login = fixture.browser.get("/account/login").await;
    let signed_in = fixture
        .browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);
    assert_eq!(signed_in.location.as_deref(), Some("/t/alpha/work"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));

    // 顶栏自动隐藏租户切换下拉框。
    let panel = fixture.browser.get("/t/alpha/work").await;
    assert_eq!(panel.status, StatusCode::OK, "{}", panel.html);
    assert!(
        !panel.html.contains("kxed-tenant-switcher"),
        "{}",
        panel.html
    );

    // 个人账户页（含带 search 参数）自动隐藏 Tenants 卡片与 Current tenant 提示。
    for url in ["/account/profile", "/account/profile?search=alpha"] {
        let profile = fixture.browser.get(url).await;
        assert_eq!(profile.status, StatusCode::OK, "{url}: {}", profile.html);
        assert!(
            !profile.html.contains("kxed-account-tenants-heading"),
            "{url}: {}",
            profile.html
        );
        assert!(
            !profile
                .html
                .contains("><!--kx:t-->Tenants<!--/kx:t--></h2>"),
            "{url}: {}",
            profile.html
        );
        assert!(
            !profile.html.contains("Switch to "),
            "{url}: {}",
            profile.html
        );
        assert!(
            !profile.html.contains("Current tenant:"),
            "{url}: {}",
            profile.html
        );
    }
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_single_tenant_hides_tenant_ui_even_with_multiple_tenants() {
    let mut fixture = Fixture::single_tenant().await;

    // 即使账户有两个成员租户，登录也静默绑定首个租户，绝不落到账户页选租户。
    let login = fixture.browser.get("/account/login").await;
    let signed_in = fixture
        .browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);
    assert_eq!(signed_in.location.as_deref(), Some("/t/alpha/work"));
    let viewer = fixture.viewer().await;
    assert_eq!(viewer.tenant(), Some("alpha"));

    // PanelAccess::profile 清空 menu_tenants，顶栏既无切换器也不暴露租户名。
    let profile_data = fixture.accounts.profile(&viewer).await.unwrap();
    assert!(profile_data.menu_tenants.is_empty());
    let panel = fixture.browser.get("/t/alpha/work").await;
    assert_eq!(panel.status, StatusCode::OK, "{}", panel.html);
    assert!(
        !panel.html.contains("kxed-tenant-switcher"),
        "{}",
        panel.html
    );
    assert!(!panel.html.contains("Alpha team"), "{}", panel.html);

    // 个人账户页（含带 search 参数）隐藏 Tenants 卡片与切换表单。
    for url in ["/account/profile", "/account/profile?search=gam"] {
        let profile = fixture.browser.get(url).await;
        assert_eq!(profile.status, StatusCode::OK, "{url}: {}", profile.html);
        assert!(
            !profile.html.contains("kxed-account-tenants-heading"),
            "{url}: {}",
            profile.html
        );
        assert!(
            !profile
                .html
                .contains("><!--kx:t-->Tenants<!--/kx:t--></h2>"),
            "{url}: {}",
            profile.html
        );
        assert!(
            !profile.html.contains("Switch to "),
            "{url}: {}",
            profile.html
        );
        assert!(
            !profile.html.contains("Current tenant:"),
            "{url}: {}",
            profile.html
        );
    }

    // 直接访问租户切换确认页不弹出确认表单，直接重定向回后台；手造 POST /account/tenant 被拒绝（403）。
    let switch = fixture.browser.get("/account/tenant?tenant=gamma").await;
    assert_eq!(switch.status, StatusCode::SEE_OTHER);
    assert_eq!(switch.location.as_deref(), Some("/t/alpha/work"));
    let profile = fixture.browser.get("/account/profile").await;
    let post_switch = fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "gamma")])
        .await;
    assert_eq!(post_switch.status, StatusCode::FORBIDDEN);

    // 403 无权页在 Tenancy::Single 模式下彻底隐藏「切换租户」出口按钮。
    let forbidden = fixture.browser.open("/t/gamma/work").await;
    assert_eq!(
        forbidden.status,
        StatusCode::FORBIDDEN,
        "{}",
        forbidden.html
    );
    assert!(
        !forbidden.html.contains("switch tenant") && !forbidden.html.contains("/account/profile"),
        "{}",
        forbidden.html
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_single_tenant_binds_tenant_after_two_factor_challenge() {
    let mut fixture = Fixture::single_tenant().await;
    fixture.directory.require_totp();

    let login = fixture.browser.get("/account/login").await;
    let first = fixture
        .browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    assert_eq!(first.location.as_deref(), Some("/account/challenge"));

    let challenge = fixture.browser.get("/account/challenge").await;
    let done = fixture
        .browser
        .post(
            "/account/challenge",
            &challenge.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(done.status, StatusCode::SEE_OTHER);
    assert_eq!(done.location.as_deref(), Some("/t/alpha/work"));
    assert_eq!(fixture.viewer().await.tenant(), Some("alpha"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn multi_tenant_still_shows_topbar_switcher_and_profile_tenants_card() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;

    // 个人账户页正常显示 Tenants 卡片与切换表单。
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    assert!(
        profile
            .html
            .contains("><!--kx:t-->Tenants<!--/kx:t--></h2>"),
        "{}",
        profile.html
    );
    assert!(
        profile.html.contains("Switch to Alpha team"),
        "{}",
        profile.html
    );
    assert!(
        profile.html.contains("Switch to Gamma team"),
        "{}",
        profile.html
    );

    // 切入 alpha 后顶栏正常渲染租户切换下拉框。
    let switched = fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    assert_eq!(switched.location.as_deref(), Some("/t/alpha/work"));
    let panel = fixture.browser.get("/t/alpha/work").await;
    assert_eq!(panel.status, StatusCode::OK, "{}", panel.html);
    assert!(
        panel.html.contains("kxed-tenant-switcher-trigger"),
        "{}",
        panel.html
    );
    fixture.running.shutdown().await.unwrap();
}

#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn single_tenant_mode_issues_stateless_sso_cookie_with_default_tenant() {
    use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
    use super::sso::{b64_key, cookie_pair, csrf_of, send};
    use crate::livecell::fly::sso_stateless::StatelessSsoRuntime;
    use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
    use crate::seaorm::{MigrationLock, SeaOrmPlugin};
    use kxed_core::http::Router;
    use kxed_core::http::{HeaderMap, HeaderValue, header};
    use kxed_core::testing::PluginHarness;
    use kxed_core::{GuardName, SecretString};
    use kxed_livecell::fly::Panel;
    use kxed_livecell::fly::account::NewAccount;
    use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr};
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    use std::time::Duration;
    use tempfile::NamedTempFile;

    struct Work;
    impl LiveComponent for Work {
        fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
            "ok"
        }
    }

    let db = NamedTempFile::new().unwrap();
    let cookie_key = SecretString::from(b64_key(77));
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(cookie_key)
        .with_allowed_redirect_hosts(["spoke.example.com"]);
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let fly = FlyAccountPlugin::seaorm("/account", "/admin/work", super::seaorm::tables())
        .unwrap()
        .with_sso(sso.clone())
        .with_panels(move |panels| {
            Panel::new("admin", "/admin", panels.accounts())
                .page("work", "Workbench", || Work)
                .register(&runtime)?;
            Ok(())
        });
    let db_url = format!("sqlite://{}?mode=rwc", db.path().display());
    let app_key = b64_key(78);
    let mut running = PluginHarness::new()
        .config_override("app.slug", "hub_single")
        .config_override("app.key", app_key.as_str())
        .config_override("database.url", db_url.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("session.cookie.secure", false)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("sso.single")))
        .bundle(fly)
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let accounts = running.state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let user = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin.create_tenant("alpha", "Alpha").await.unwrap();
    // Tenancy::Single 启动已自动确保 "default" 组织存在，无需手写 create_tenant("default", ...)。
    assert!(admin.find_tenant("default").await.unwrap().is_some());
    admin
        .add_member_in_tenant(user, "alpha", "viewer")
        .await
        .unwrap();
    admin.add_member(user, "admin").await.unwrap();

    let next = utf8_percent_encode("https://spoke.example.com/admin/work", NON_ALPHANUMERIC);
    let (s, cookies, _, html) = send(
        &router,
        "GET",
        &format!("/account/login?next={next}"),
        None,
        &[],
        String::new(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let sess = cookie_pair(&cookies, "hub_single_session").unwrap();
    let body = format!(
        "csrf={}&username=alice&password={}",
        utf8_percent_encode(&csrf_of(&html), NON_ALPHANUMERIC),
        utf8_percent_encode(PASSWORD, NON_ALPHANUMERIC),
    );
    let (s, cookies, loc, html) =
        send(&router, "POST", "/account/login", Some(&sess), &[], body).await;
    assert_eq!(
        s,
        StatusCode::OK,
        "cross-origin post-login uses 200 meta-refresh"
    );
    assert!(loc.is_none());
    assert!(
        html.contains("http-equiv=\"refresh\"")
            && html.contains("https://spoke.example.com/admin/work"),
        "{html}"
    );

    let sso_cookie = cookie_pair(&cookies, "kxed_sso").expect("stateless sso cookie");
    let rt = StatelessSsoRuntime::from_config(
        &sso,
        GuardName::new("user").unwrap(),
        false,
        Duration::from_secs(3600),
    )
    .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(&sso_cookie).unwrap());
    let claims = rt.verify_headers(&headers).await.expect("valid claims");
    assert_eq!(claims.tenant.as_deref(), Some("default"));
    assert_eq!(claims.roles, vec!["admin".to_string()]);

    running.shutdown().await.unwrap();
}

#[cfg(feature = "livecell-fly-seaorm")]
#[tokio::test]
async fn tenants_resource_is_multi_only_and_users_resource_has_no_provision_tenant() {
    use super::seaorm::{Migrator, PASSWORD, TOTP_KEY};
    use super::sso::b64_key;
    use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin, Tenancy};
    use crate::seaorm::{MigrationLock, SeaOrmPlugin};
    use kxed_core::auth::{
        Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, FilterPlan, FilterRequest,
        PrincipalUid,
    };
    use kxed_core::http::Router;
    use kxed_core::testing::PluginHarness;
    use kxed_livecell::Viewer;
    use kxed_livecell::fly::account::NewAccount;
    use kxed_livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
    use serde_json::json;
    use std::sync::Arc;
    use tempfile::NamedTempFile;

    struct AllowAllOps;
    impl Authorizer for AllowAllOps {
        fn inspect<'a>(
            &'a self,
            _request: &'a AuthzRequest,
        ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
            Box::pin(async { Ok(AuthzDecision::allow(vec!["ops".to_owned()], 0)) })
        }
        fn plan_filter<'a>(
            &'a self,
            _request: &'a FilterRequest,
        ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
            Box::pin(async { Ok(FilterPlan::AllowAll) })
        }
    }

    async fn boot_app(tenancy: Tenancy) -> (kxed_core::testing::RunningPluginHarness, i64) {
        let db = NamedTempFile::new().unwrap();
        let db_url = format!("sqlite://{}?mode=rwc", db.path().display());
        let app_key = b64_key(if tenancy.is_single() { 81 } else { 82 });
        let fly = FlyAccountPlugin::seaorm("/account", "/admin", super::seaorm::tables())
            .unwrap()
            .with_tenancy(tenancy);
        let running = PluginHarness::new()
            .config_override("app.slug", "users_single_test")
            .config_override("app.key", app_key.as_str())
            .config_override("database.url", db_url.as_str())
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("users.single")))
            .bundle(fly)
            .plugin(LivecellPlugin::new())
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        let accounts = running.state::<FlyAccounts>().unwrap();
        let admin = accounts.admin().unwrap();
        let ops = admin
            .create_user(NewAccount {
                username: "ops",
                display_name: "Ops",
                password: PASSWORD,
            })
            .await
            .unwrap();
        if tenancy.is_multi() {
            admin.ensure_default_tenant().await.unwrap();
        } else {
            assert!(admin.find_tenant("default").await.unwrap().is_some());
        }
        admin.add_member(ops, "operator").await.unwrap();
        std::mem::forget(db);
        (running, ops)
    }

    // 1. Tenancy::Single：UsersResource 无 provision_tenant，TenantsResource 自动隐藏并拒绝。
    let (mut run_single, ops_single) = boot_app(Tenancy::Single).await;
    let accounts_single = run_single.state::<FlyAccounts>().unwrap();
    let users_single = accounts_single.users_resource().unwrap();
    let tenants_single = accounts_single
        .tenants_resource()
        .unwrap()
        .with_initial_role("dispatch_lead");
    let data = json!({"id": "newco", "name": "NewCo", "username": "ops"});
    let authorizer: Arc<dyn Authorizer> = Arc::new(AllowAllOps);
    let viewer_single = Viewer::authenticated(ops_single.to_string())
        .with_guard("user")
        .with_tenant("default")
        .with_principal(PrincipalUid::new("user", ops_single.to_string()).unwrap())
        .with_authorizer(authorizer.clone());
    assert!(
        !users_single
            .authorize_action(&viewer_single, "provision_tenant", None)
            .await
            .unwrap()
    );
    let access_single = tenants_single.access(&viewer_single, None).await.unwrap();
    assert!(!access_single.allows(ResourceOperation::List));
    assert!(!access_single.allows(ResourceOperation::Create));
    let err = tenants_single
        .create(&viewer_single, &data)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ResourceErrorKind::Denied);
    run_single.shutdown().await.unwrap();

    // 2. Tenancy::Multi：应用指定首位成员角色后才能开通租户。
    let (mut run_multi, ops_multi) = boot_app(Tenancy::Multi).await;
    let accounts_multi = run_multi.state::<FlyAccounts>().unwrap();
    let tenants_multi = accounts_multi.tenants_resource().unwrap();
    let viewer_multi = Viewer::authenticated(ops_multi.to_string())
        .with_guard("user")
        .with_tenant("default")
        .with_principal(PrincipalUid::new("user", ops_multi.to_string()).unwrap())
        .with_authorizer(authorizer);
    let access_multi = tenants_multi.access(&viewer_multi, None).await.unwrap();
    assert!(access_multi.allows(ResourceOperation::List));
    assert!(!access_multi.allows(ResourceOperation::Create));
    let err = tenants_multi
        .create(&viewer_multi, &data)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ResourceErrorKind::Denied);
    let admin = accounts_multi.admin().unwrap();
    assert!(admin.find_tenant("newco").await.unwrap().is_none());

    let tenants_multi = tenants_multi.with_initial_role("dispatch_lead");
    let id = tenants_multi.create(&viewer_multi, &data).await.unwrap();
    assert_eq!(id, "newco");
    let role = admin.find_role_in_tenant(ops_multi, &id).await.unwrap();
    assert_eq!(role.as_deref(), Some("dispatch_lead"));
    run_multi.shutdown().await.unwrap();
}
