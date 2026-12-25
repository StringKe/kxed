use super::support::Fixture;
use kxed_core::http::StatusCode;
use kxed_livecell::Viewer;
use kxed_livecell::fly::{AUTHORIZE_CONCURRENCY, PanelAccess};

#[tokio::test]
async fn batched_panel_decisions_validate_the_session_once_with_bounded_concurrency() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let viewer = fixture.viewer().await;
    let paths: Vec<String> = (0..20)
        .map(|index| format!("/admin/page-{index}"))
        .collect();
    let before = fixture.directory.session_checks();
    let grants = fixture
        .accounts
        .allows_paths("admin", &viewer, &paths)
        .await
        .unwrap();
    assert_eq!(grants, vec![true; paths.len()]);
    assert_eq!(fixture.directory.session_checks() - before, 1);
    assert_eq!(fixture.directory.allows_peak(), AUTHORIZE_CONCURRENCY);
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/logout", &profile.csrf(), &[])
        .await;
    let revoked = fixture
        .accounts
        .allows_paths("admin", &viewer, &paths)
        .await
        .unwrap();
    assert_eq!(revoked, vec![false; paths.len()]);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_panel_profile_names_the_viewer_and_marks_the_current_tenant() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let viewer = fixture.viewer().await;
    let profile = fixture.accounts.profile(&viewer).await.unwrap();
    assert_eq!(profile.display_name.as_deref(), Some("Alice"));
    let current = profile.current_tenant().expect("current tenant");
    assert_eq!(
        (current.id.as_str(), current.name.as_str()),
        ("alpha", "Alpha team")
    );
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_browser_denied_by_the_panel_gets_a_result_page_with_the_account_page() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let denied = fixture.browser.open("/t/beta/work").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(
        denied.html.starts_with("<!DOCTYPE html>"),
        "{}",
        denied.html
    );
    assert!(
        denied.html.contains(r#"href="/account/profile""#),
        "{}",
        denied.html
    );
    assert!(
        denied.html.contains(r#"href="/t/alpha/work""#),
        "{}",
        denied.html
    );
    for styled in ["kxed-fly", "kxed-result", "kxed-button", "--kxed-"] {
        assert!(denied.html.contains(styled), "{styled}: {}", denied.html);
    }
    let script = fixture.browser.get("/t/beta/work").await;
    assert_eq!(script.status, StatusCode::FORBIDDEN);
    let body: serde_json::Value = serde_json::from_str(&script.html).unwrap();
    assert_eq!(body["error"], "component_forbidden");
    fixture.running.shutdown().await.unwrap();
}

/// 只有路径写的是别的租户时换租户才有用；同租户内的拒绝与租户段以外的路径不给账户页出口。
#[tokio::test]
async fn only_a_path_naming_another_tenant_suggests_switching_tenant() {
    let mut fixture = Fixture::boot().await;
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let other = |path: &str| fixture.accounts.is_other_tenant_path(path, &viewer);
    assert!(other("/t/beta/work"));
    assert!(other("/t/%62eta/work"));
    assert!(!other("/t/alpha/work"));
    assert!(!other("/t/%61lpha/work"));
    assert!(!other("/t"));
    assert!(!other("/reports/beta"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn app_launcher_url_propagates_through_panel_access_and_across_clones() {
    let dir = std::sync::Arc::new(super::service::Directory::default());
    let base_accounts =
        crate::livecell::FlyAccounts::new("/account", "/admin", dir.clone()).expect("accounts");
    assert_eq!(PanelAccess::app_launcher_url(&base_accounts), None);

    let configured = base_accounts
        .clone()
        .with_app_launcher("  https://hub.example.com/apps  ");
    assert_eq!(
        PanelAccess::app_launcher_url(&configured).as_deref(),
        Some("https://hub.example.com/apps")
    );

    let cleared = configured.with_app_launcher("   ");
    assert_eq!(PanelAccess::app_launcher_url(&cleared), None);

    // Configured via FlyAccountPlugin::with_app_launcher -> Installed shares across pre-existing clones.
    let shared_accounts = std::sync::Arc::new(
        crate::livecell::FlyAccounts::new("/account", "/admin", dir).expect("accounts"),
    );
    let cloned_handle = shared_accounts.clone();
    assert_eq!(PanelAccess::app_launcher_url(&*cloned_handle), None);

    let store = std::sync::Arc::new(crate::auth::MemoryAuthStore::new(64).unwrap());
    let auth = crate::auth::AuthPlugin::new()
        .with_store(store, shared_accounts.clone())
        .with_sessions();
    let fly = crate::livecell::FlyAccountPlugin::new(shared_accounts)
        .with_app_launcher("https://hub.example.com/launcher");
    let mut running = kxed_core::testing::PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(crate::session::SessionPlugin::new())
        .plugin(auth)
        .plugin(crate::livecell::LivecellPlugin::new())
        .plugin(fly)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot fly plugin with app launcher");

    assert_eq!(
        PanelAccess::app_launcher_url(&*cloned_handle).as_deref(),
        Some("https://hub.example.com/launcher")
    );
    running.shutdown().await.unwrap();
}

#[cfg(feature = "livecell-fly-seaorm")]
#[test]
fn database_account_plugin_exposes_with_app_launcher() {
    let dir = std::sync::Arc::new(super::service::Directory::default());
    let accounts = std::sync::Arc::new(
        crate::livecell::FlyAccounts::new("/account", "/admin", dir).expect("accounts"),
    );
    let plugin = crate::livecell::FlyAccountPlugin::database(accounts)
        .with_app_launcher("https://hub.example.com/apps");
    assert_eq!(
        PanelAccess::app_launcher_url(&*plugin.routes.accounts).as_deref(),
        Some("https://hub.example.com/apps")
    );
}

/// 真实 HTTP 登录进入后台后，首屏顶栏「退出登录」自带当前会话 CSRF 表单，一次 POST 直接退出无需经 GET 确认页。
#[tokio::test]
async fn panel_topbar_renders_one_click_post_logout_form_with_valid_session_csrf() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let admin = fixture.browser.open("/t/alpha/work").await;
    assert_eq!(admin.status, StatusCode::OK, "{}", admin.html);
    assert!(
        admin.html.contains("method=\"post\"") && admin.html.contains("action=\"/account/logout\""),
        "{}",
        admin.html
    );
    let csrf = admin.csrf();
    assert!(!csrf.is_empty());

    let signed_out = fixture.browser.post("/account/logout", &csrf, &[]).await;
    assert_eq!(signed_out.status, StatusCode::SEE_OTHER);
    let after = fixture.browser.open("/t/alpha/work").await;
    assert_eq!(after.status, StatusCode::SEE_OTHER);
    fixture.running.shutdown().await.unwrap();
}
