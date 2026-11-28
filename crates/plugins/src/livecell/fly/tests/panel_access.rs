use super::support::Fixture;
use axum::http::StatusCode;
use kxed_livecell::fly::{PanelAccess, AUTHORIZE_CONCURRENCY};
use kxed_livecell::Viewer;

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
        denied.html.starts_with("<!doctype html>"),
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
