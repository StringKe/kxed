use crate::dead_letter_round;
use crate::support::Fixture;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn an_exactly_full_page_ends_the_round_without_an_empty_page() {
    let fixture = Fixture::new().await;
    dead_letter_round::an_exactly_full_page_ends_the_round_without_an_empty_page(Arc::new(
        fixture.store.clone(),
    ))
    .await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_broken_letter_fails_alone_and_refailures_wait_for_the_next_round() {
    let fixture = Fixture::new().await;
    dead_letter_round::a_broken_letter_fails_alone_and_refailures_wait_for_the_next_round(
        Arc::new(fixture.store.clone()),
    )
    .await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn an_interruption_inside_a_page_keeps_the_requeued_pairs() {
    let fixture = Fixture::new().await;
    dead_letter_round::an_interruption_inside_a_page_keeps_the_requeued_pairs(Arc::new(
        fixture.store.clone(),
    ))
    .await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn the_dead_census_counts_what_the_pages_list() {
    let fixture = Fixture::new().await;
    dead_letter_round::the_dead_census_counts_what_the_pages_list(Arc::new(fixture.store.clone()))
        .await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_round_follows_the_storage_clock_when_the_application_clock_runs_ahead() {
    let fixture = Fixture::new().await;
    dead_letter_round::a_round_follows_the_storage_clock_when_the_application_clock_runs_ahead(
        Arc::new(fixture.store.clone()),
    )
    .await;
    fixture.close().await;
}
