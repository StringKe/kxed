use super::support::Fixture;
use kxed_core::audit::Actor;
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;

#[tokio::test]
async fn query_method_rejects_commands_that_are_not_queries_on_a_single_process() {
    let mut fixture = Fixture::boot(PluginHarness::new()).await;
    fixture.browser.login("user", "7").await;
    let desk = fixture.browser.open("/desk").await;
    for kind in ["event", "drop"] {
        let (status, body) = fixture
            .browser
            .command_with("QUERY", &desk, Some("user"), kind, "go", None)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{kind}: {body}");
    }
    assert!(fixture.actors().is_empty());
    let (status, body) = fixture
        .browser
        .command(&desk, Some("user"), "event", "go", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(fixture.actors(), [Actor::new("user", "7").unwrap()]);
    fixture.running.shutdown().await.unwrap();
}
