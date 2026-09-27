use super::support::Fixture;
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
