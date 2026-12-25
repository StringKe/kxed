use super::{advance, occurrences, schedule};
use crate::service_support::until_async;
use crate::support::{DatabaseFixture, claim};
use bytes::Bytes;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{CronStore, TaskStore};
use std::time::Duration;

/// 存储侧最短的保留期，到期按数据库时钟判断后由用例轮询观察。
const EXPIRED: Duration = Duration::from_millis(1);

#[tokio::test]
async fn retained_occurrences_are_paginated_and_all_storage_cleanup_shares_one_bound() {
    let fixture = DatabaseFixture::new().await;
    let mut record = fixture.store.register_cron(schedule(0)).await.unwrap();
    for due in [0, 1_000] {
        record.next_due_unix_ms = Some(due);
        assert!(
            fixture
                .store
                .advance_cron(advance(&record, Some(due + 1_000)))
                .await
                .unwrap()
        );
    }
    let mut page = occurrences(&record);
    page.limit = 1;
    let first = fixture.store.cron_occurrences(page).await.unwrap();
    assert_eq!(first.len(), 1);
    page.after = Some(first[0].id);
    let second = fixture.store.cron_occurrences(page).await.unwrap();
    assert_eq!(second.len(), 1);
    assert!(second[0].id > first[0].id);
    let retention = EXPIRED;
    for task in fixture.store.claim(claim(1)).await.unwrap() {
        assert!(
            fixture
                .store
                .finish(
                    task.lease.unwrap(),
                    TaskStatus::Succeeded,
                    Bytes::from_static(b"done"),
                    retention
                )
                .await
                .unwrap()
        );
    }
    assert!(
        fixture
            .store
            .cancel_cron(
                record.admission.id,
                record.incarnation,
                retention,
                kxed_core::audit::Actor::system()
            )
            .await
            .unwrap()
    );
    until_async(async || {
        let cron = fixture.store.get_cron(record.admission.id).await.unwrap();
        cron.is_none()
    })
    .await;
    assert!(
        fixture
            .store
            .cron_occurrences(occurrences(&record))
            .await
            .unwrap()
            .is_empty()
    );
    let mut removed = 0;
    for _ in 0..6 {
        let count = fixture.store.prune(1, Duration::ZERO).await.unwrap();
        assert!(count <= 1);
        removed += count;
    }
    assert_eq!(removed, 5);
}

#[tokio::test]
async fn reusing_a_pruned_task_id_does_not_attach_a_new_task_to_an_old_occurrence() {
    let fixture = DatabaseFixture::new().await;
    let record = fixture.store.register_cron(schedule(0)).await.unwrap();
    let request = advance(&record, Some(1_000));
    fixture.store.advance_cron(request.clone()).await.unwrap();
    let task = fixture.store.claim(claim(1)).await.unwrap().pop().unwrap();
    fixture
        .store
        .finish(
            task.lease.unwrap(),
            TaskStatus::Succeeded,
            Bytes::from_static(b"done"),
            EXPIRED,
        )
        .await
        .unwrap();
    let id = task.admission.id;
    until_async(async || fixture.store.get(id).await.unwrap().is_none()).await;
    fixture.store.admit(request.task).await.unwrap();
    assert!(
        fixture
            .store
            .cron_occurrences(occurrences(&record))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(fixture.store.prune(1, Duration::ZERO).await.unwrap(), 1);
    assert!(
        fixture
            .store
            .get(task.admission.id)
            .await
            .unwrap()
            .is_some()
    );
}
