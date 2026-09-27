use super::support::{admission, declaration, Fixture};
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronOccurrenceQuery, CronStore, StoredCronSchedule, TaskStore,
    TaskStoreError,
};
use std::time::Duration;

fn schedule() -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: "schedule-input".into(),
        fingerprint: [3; 32],
        first_due_unix_millis: 0,
        actor: Actor::system(),
    }
}

fn advance(record: &StoredCronSchedule, next: Option<i64>) -> CronAdvance {
    CronAdvance {
        id: record.admission.id,
        incarnation: record.incarnation,
        scheduled_unix_millis: record.next_due_unix_millis.unwrap(),
        next_due_unix_millis: next,
        task: admission(),
        retention: Duration::from_secs(2),
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_cancel_reregister_fences_old_generation_and_retains_history() {
    let fixture = Fixture::new().await;
    let input = schedule();
    let first = fixture.store.register_cron(input.clone()).await.unwrap();
    fixture
        .store
        .advance_cron(advance(&first, None))
        .await
        .unwrap();
    assert!(fixture
        .store
        .get_cron(input.id)
        .await
        .unwrap()
        .unwrap()
        .next_due_unix_millis
        .is_none());
    assert!(fixture
        .store
        .cancel_cron(
            input.id,
            first.incarnation,
            Duration::from_secs(1),
            Actor::system()
        )
        .await
        .unwrap());
    let second = fixture.store.register_cron(input.clone()).await.unwrap();
    assert_ne!(first.incarnation, second.incarnation);
    assert!(!fixture
        .store
        .advance_cron(advance(&first, None))
        .await
        .unwrap());
    assert!(!fixture
        .store
        .cancel_cron(
            input.id,
            first.incarnation,
            Duration::from_secs(1),
            Actor::system()
        )
        .await
        .unwrap());
    let history = fixture
        .store
        .cron_occurrences(CronOccurrenceQuery {
            id: input.id,
            incarnation: first.incarnation,
            after: None,
            limit: 32,
        })
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    assert!(fixture
        .store
        .advance_cron(advance(&second, None))
        .await
        .unwrap());
    let mut conflict = input;
    conflict.input = "different".into();
    assert!(matches!(
        fixture.store.register_cron(conflict).await,
        Err(TaskStoreError::IdempotencyConflict)
    ));
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_cursor_skips_expired_occurrences_without_scanning_unbounded_lua() {
    let fixture = Fixture::new().await;
    let mut record = fixture.store.register_cron(schedule()).await.unwrap();
    for ordinal in 0..160 {
        let request = advance(&record, Some(ordinal + 1));
        let id = request.task.id;
        assert!(fixture.store.advance_cron(request).await.unwrap());
        if ordinal < 140 {
            fixture
                .store
                .cancel(
                    id,
                    "cancelled".into(),
                    Duration::from_millis(1),
                    Actor::system(),
                )
                .await
                .unwrap();
        }
        record = fixture
            .store
            .get_cron(record.admission.id)
            .await
            .unwrap()
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(5)).await;
    let query = CronOccurrenceQuery {
        id: record.admission.id,
        incarnation: record.incarnation,
        after: None,
        limit: 7,
    };
    let first = fixture.store.cron_occurrences(query).await.unwrap();
    assert_eq!(
        first
            .iter()
            .map(|item| item.id.scheduled_unix_millis())
            .collect::<Vec<_>>(),
        (140..147).collect::<Vec<_>>()
    );
    let second = fixture
        .store
        .cron_occurrences(CronOccurrenceQuery {
            after: Some(first.last().unwrap().id),
            ..query
        })
        .await
        .unwrap();
    assert_eq!(second[0].id.scheduled_unix_millis(), 147);
    while fixture.store.prune(64).await.unwrap() != 0 {}
    assert_eq!(fixture.store.cron_occurrences(query).await.unwrap(), first);
    fixture.close().await;
}
