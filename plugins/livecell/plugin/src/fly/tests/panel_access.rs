use super::support::Fixture;
use axum::http::StatusCode;
use kxed_livecell_fly::{PanelAccess, AUTHORIZE_CONCURRENCY};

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
    let script = fixture.browser.get("/t/beta/work").await;
    assert_eq!(script.status, StatusCode::FORBIDDEN);
    let body: serde_json::Value = serde_json::from_str(&script.html).unwrap();
    assert_eq!(body["code"], "component_forbidden");
    fixture.running.shutdown().await.unwrap();
}
