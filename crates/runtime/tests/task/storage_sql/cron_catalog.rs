use crate::cron_catalog_scenario as scenario;
use crate::support::DatabaseFixture;
use std::sync::Arc;

#[tokio::test]
async fn pages_follow_one_id_order_across_declarations() {
    let fixture = DatabaseFixture::new().await;
    let store = Arc::new(fixture.reconnect().await);
    scenario::pages_follow_one_id_order_across_declarations(store).await;
}

#[tokio::test]
async fn schedules_of_a_removed_declaration_are_listed_as_undeclared() {
    let fixture = DatabaseFixture::new().await;
    let writer = Arc::new(fixture.reconnect().await);
    let reader = Arc::new(fixture.reconnect().await);
    scenario::schedules_of_a_removed_declaration(writer, reader).await;
}

#[tokio::test]
async fn schedules_stored_under_an_alias_belong_to_the_renamed_declaration() {
    let fixture = DatabaseFixture::new().await;
    let writer = Arc::new(fixture.reconnect().await);
    let reader = Arc::new(fixture.reconnect().await);
    crate::cron_catalog_alias::schedules_stored_under_an_alias_belong_to_the_renamed_declaration(
        writer, reader,
    )
    .await;
}

#[tokio::test]
async fn limits_and_cursors_outside_the_data_have_defined_outcomes() {
    let fixture = DatabaseFixture::new().await;
    let store = Arc::new(fixture.reconnect().await);
    scenario::limits_and_cursors_outside_the_data_have_defined_outcomes(store).await;
}
