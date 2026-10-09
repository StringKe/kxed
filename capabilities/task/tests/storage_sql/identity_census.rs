use crate::identity;
use crate::support::DatabaseFixture;
use std::sync::Arc;

#[tokio::test]
async fn an_old_identity_is_claimed_through_an_alias() {
    let fixture = DatabaseFixture::new().await;
    identity::an_old_identity_is_claimed_through_an_alias(Arc::new(fixture.store.clone())).await;
}

#[tokio::test]
async fn a_backlog_beyond_one_page_outlasts_the_control_deadline() {
    let fixture = DatabaseFixture::new().await;
    identity::a_backlog_beyond_one_page_outlasts_the_control_deadline(Arc::new(
        fixture.store.clone(),
    ))
    .await;
}

#[tokio::test]
async fn unregistered_records_warn_and_set_the_gauge() {
    let fixture = DatabaseFixture::new().await;
    identity::unregistered_records_warn_and_set_the_gauge(Arc::new(fixture.store.clone())).await;
}
