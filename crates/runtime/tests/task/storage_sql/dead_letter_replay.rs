use super::dead_letter_round::{self, doom, host, replay_round};
use super::faults::FaultStore;
use super::support::DatabaseFixture;
use kxed_runtime::task::storage::TaskStoreError;
use kxed_runtime::task::{DeadLetterQuery, MAX_DEAD_LETTER_PAGE, TaskControlError, TaskId};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn an_exactly_full_page_ends_the_round_without_an_empty_page() {
    let fixture = DatabaseFixture::new().await;
    dead_letter_round::an_exactly_full_page_ends_the_round_without_an_empty_page(Arc::new(
        fixture.store.clone(),
    ))
    .await;
}

#[tokio::test]
async fn a_broken_letter_fails_alone_and_refailures_wait_for_the_next_round() {
    let fixture = DatabaseFixture::new().await;
    dead_letter_round::a_broken_letter_fails_alone_and_refailures_wait_for_the_next_round(
        Arc::new(fixture.store.clone()),
    )
    .await;
}

#[tokio::test]
async fn a_round_follows_the_storage_clock_when_the_application_clock_runs_ahead() {
    let fixture = DatabaseFixture::new().await;
    dead_letter_round::a_round_follows_the_storage_clock_when_the_application_clock_runs_ahead(
        Arc::new(fixture.store.clone()),
    )
    .await;
}

#[tokio::test]
async fn the_dead_census_counts_what_the_pages_list() {
    let fixture = DatabaseFixture::new().await;
    dead_letter_round::the_dead_census_counts_what_the_pages_list(Arc::new(fixture.store.clone()))
        .await;
}

#[tokio::test]
async fn an_interruption_inside_a_page_keeps_the_requeued_pairs() {
    let fixture = DatabaseFixture::new().await;
    dead_letter_round::an_interruption_inside_a_page_keeps_the_requeued_pairs(Arc::new(
        fixture.store.clone(),
    ))
    .await;
}

/// 处理第一条之前存储就不可用时整次调用返回错误，不当成单条失败接着推进；同一个 `query` 重来重放全部死信。
#[tokio::test]
async fn a_storage_outage_before_the_first_letter_fails_the_call_and_the_retry_resumes() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let (service, cure, _manager) = host(store.clone()).await;
    let dead = [
        doom(&service, &fixture.store, 1).await,
        doom(&service, &fixture.store, 2).await,
    ];
    cure.0.store(true, Ordering::Release);
    let query = DeadLetterQuery::default();
    store.requeues_before_failure.store(0, Ordering::Release);
    assert_eq!(
        service.requeue_dead_letters(query.clone()).await,
        Err(TaskControlError::Storage(TaskStoreError::Unavailable))
    );
    store
        .requeues_before_failure
        .store(usize::MAX, Ordering::Release);
    let (replay, _) = replay_round(&service, query).await;
    let replayed: Vec<TaskId> = replay.replayed.iter().map(|(old, _)| *old).collect();
    assert_eq!(replayed, dead);
    assert!(replay.failed.is_empty());
    service.shutdown().await.unwrap();
}

/// 页大小与清理的 id 数越界是调用方错误，不是存储损坏。
#[tokio::test]
async fn out_of_range_pages_are_caller_errors() {
    let fixture = DatabaseFixture::new().await;
    let (service, _cure, _manager) = host(Arc::new(fixture.store.clone())).await;
    for limit in [0, MAX_DEAD_LETTER_PAGE + 1] {
        let query = DeadLetterQuery {
            limit,
            ..DeadLetterQuery::default()
        };
        assert_eq!(
            service.dead_letters(query.clone()).await,
            Err(TaskControlError::InvalidLimit)
        );
        assert_eq!(
            service.requeue_dead_letters(query).await,
            Err(TaskControlError::InvalidLimit)
        );
    }
    let widest = DeadLetterQuery {
        limit: MAX_DEAD_LETTER_PAGE,
        ..DeadLetterQuery::default()
    };
    assert!(
        service
            .dead_letters(widest)
            .await
            .unwrap()
            .letters
            .is_empty()
    );
    let ids = (0..=MAX_DEAD_LETTER_PAGE)
        .map(|_| TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()))
        .collect::<Vec<_>>();
    assert_eq!(service.purge_dead(ids[1..].to_vec()).await, Ok(0));
    assert_eq!(
        service.purge_dead(ids).await,
        Err(TaskControlError::InvalidLimit)
    );
    service.shutdown().await.unwrap();
}
