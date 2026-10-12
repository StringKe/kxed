use crate::cron_catalog_scenario as scenario;
use crate::support::Fixture;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn pages_follow_one_id_order_across_declarations() {
    let fixture = Fixture::new().await;
    let store = Arc::new(fixture.reconnect().await);
    scenario::pages_follow_one_id_order_across_declarations(store, false).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn schedules_of_a_removed_declaration_are_not_listed_by_declaration_only_storage() {
    let fixture = Fixture::new().await;
    let writer = Arc::new(fixture.reconnect().await);
    let reader = Arc::new(fixture.reconnect().await);
    scenario::schedules_of_a_removed_declaration_are_listed_as_undeclared(writer, reader, false)
        .await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn limits_and_cursors_outside_the_data_have_defined_outcomes() {
    let fixture = Fixture::new().await;
    let store = Arc::new(fixture.reconnect().await);
    scenario::limits_and_cursors_outside_the_data_have_defined_outcomes(store).await;
    fixture.close().await;
}
