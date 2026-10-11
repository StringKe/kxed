use crate::names;
use crate::support::DatabaseFixture;
use std::sync::Arc;

#[tokio::test]
async fn an_old_name_is_claimed_through_an_alias() {
    let fixture = DatabaseFixture::new().await;
    names::an_old_name_is_claimed_through_an_alias(Arc::new(fixture.store.clone())).await;
}

#[tokio::test]
async fn a_backlog_beyond_one_page_outlasts_the_control_deadline() {
    let fixture = DatabaseFixture::new().await;
    names::a_backlog_beyond_one_page_outlasts_the_control_deadline(Arc::new(fixture.store.clone()))
        .await;
}

#[tokio::test]
async fn unregistered_records_warn_and_set_the_gauge() {
    let fixture = DatabaseFixture::new().await;
    names::unregistered_records_warn_and_set_the_gauge(Arc::new(fixture.store.clone())).await;
}
