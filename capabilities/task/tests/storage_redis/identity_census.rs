use crate::identity;
use crate::support::Fixture;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn an_old_identity_is_claimed_through_an_alias() {
    let fixture = Fixture::new().await;
    identity::an_old_identity_is_claimed_through_an_alias(Arc::new(fixture.store.clone())).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_backlog_beyond_one_page_outlasts_the_control_deadline() {
    let fixture = Fixture::new().await;
    identity::a_backlog_beyond_one_page_outlasts_the_control_deadline(Arc::new(
        fixture.store.clone(),
    ))
    .await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn unregistered_records_warn_and_set_the_gauge() {
    let fixture = Fixture::new().await;
    identity::unregistered_records_warn_and_set_the_gauge(Arc::new(fixture.store.clone())).await;
    fixture.close().await;
}
