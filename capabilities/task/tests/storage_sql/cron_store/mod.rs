use super::support::{admission, declaration, DatabaseFixture};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronOccurrenceQuery, CronStore, StoredCronSchedule, TaskStore,
    TaskStoreError,
};
use std::time::Duration;

mod retention;
mod validation;

fn schedule(first: i64) -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: Bytes::from_static(b"cron template"),
        fingerprint: *blake3::hash(b"cron template").as_bytes(),
        first_due_unix_millis: first,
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
        retention: Duration::from_secs(60),
    }
}

fn occurrences(record: &StoredCronSchedule) -> CronOccurrenceQuery {
    CronOccurrenceQuery {
        id: record.admission.id,
        incarnation: record.incarnation,
        after: None,
        limit: 32,
    }
}

#[tokio::test]
async fn concurrent_registrations_share_an_incarnation_without_resetting_the_cursor() {
    let fixture = DatabaseFixture::new().await;
    let left = fixture.reconnect().await;
    let right = fixture.reconnect().await;
    let input = schedule(0);
    let (a, b) = tokio::join!(
        left.register_cron(input.clone()),
        right.register_cron(input.clone())
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_eq!(a.incarnation, b.incarnation);
    assert_eq!(a.admission.input, input.input);
    assert!(left.advance_cron(advance(&a, Some(1_000))).await.unwrap());
    let mut repeated = input.clone();
    repeated.first_due_unix_millis = 50_000;
    let again = right.register_cron(repeated).await.unwrap();
    assert_eq!(again.incarnation, a.incarnation);
    assert_eq!(again.next_due_unix_millis, Some(1_000));
    let mut conflict = input;
    conflict.input = Bytes::from_static(b"different template");
    assert!(matches!(
        right.register_cron(conflict).await,
        Err(TaskStoreError::IdempotencyConflict)
    ));
}

#[tokio::test]
async fn concurrent_advancers_commit_exactly_one_occurrence_and_task() {
    let fixture = DatabaseFixture::new().await;
    let record = fixture.store.register_cron(schedule(0)).await.unwrap();
    let left = fixture.reconnect().await;
    let right = fixture.reconnect().await;
    let a = advance(&record, Some(1_000));
    let b = advance(&record, Some(1_000));
    let (won_a, won_b) = tokio::join!(left.advance_cron(a.clone()), right.advance_cron(b.clone()));
    let won_a = won_a.unwrap();
    let won_b = won_b.unwrap();
    assert_ne!(won_a, won_b);
    let (winner, loser) = if won_a {
        (&a.task, &b.task)
    } else {
        (&b.task, &a.task)
    };
    assert_eq!(
        fixture
            .store
            .get(winner.id)
            .await
            .unwrap()
            .unwrap()
            .admission
            .input,
        winner.input
    );
    assert!(fixture.store.get(loser.id).await.unwrap().is_none());
    let records = fixture
        .store
        .cron_occurrences(occurrences(&record))
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].task_id, winner.id);
    assert_eq!(records[0].id.scheduled_unix_millis(), 0);
    assert!(!fixture.store.advance_cron(a).await.unwrap());
    assert_eq!(
        fixture
            .store
            .get_cron(record.admission.id)
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_millis,
        Some(1_000)
    );
}

#[tokio::test]
async fn failed_task_insertion_rolls_back_the_cursor_and_occurrence() {
    let fixture = DatabaseFixture::new().await;
    let record = fixture.store.register_cron(schedule(0)).await.unwrap();
    let request = advance(&record, Some(1_000));
    fixture.store.admit(request.task.clone()).await.unwrap();
    assert_eq!(
        fixture.store.advance_cron(request).await,
        Err(TaskStoreError::Unavailable)
    );
    let reconnected = fixture.reconnect().await;
    assert_eq!(
        reconnected
            .get_cron(record.admission.id)
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_millis,
        Some(0)
    );
    assert!(reconnected
        .cron_occurrences(occurrences(&record))
        .await
        .unwrap()
        .is_empty());
    assert!(reconnected
        .advance_cron(advance(&record, Some(1_000)))
        .await
        .unwrap());
}

#[tokio::test]
async fn old_cancel_and_cursor_cannot_change_a_rebuilt_schedule() {
    let fixture = DatabaseFixture::new().await;
    let input = schedule(0);
    let old = fixture.store.register_cron(input.clone()).await.unwrap();
    assert!(fixture
        .store
        .cancel_cron(
            input.id,
            old.incarnation,
            Duration::from_secs(60),
            Actor::system()
        )
        .await
        .unwrap());
    let rebuilt = fixture
        .reconnect()
        .await
        .register_cron(input)
        .await
        .unwrap();
    assert_ne!(rebuilt.incarnation, old.incarnation);
    assert!(!fixture
        .store
        .advance_cron(advance(&old, Some(1_000)))
        .await
        .unwrap());
    assert!(!fixture
        .store
        .cancel_cron(
            old.admission.id,
            old.incarnation,
            Duration::from_secs(60),
            Actor::system()
        )
        .await
        .unwrap());
    assert!(fixture
        .store
        .advance_cron(advance(&rebuilt, Some(1_000)))
        .await
        .unwrap());
    assert!(fixture
        .store
        .cron_occurrences(occurrences(&old))
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        fixture
            .store
            .cron_occurrences(occurrences(&rebuilt))
            .await
            .unwrap()
            .len(),
        1
    );
}

/// 以游标为条件的替换在 advance 推进游标之后落空，记录保持原代次；按当前游标替换直接开启新代次，不经过已取消状态。
#[tokio::test]
async fn a_cursor_conditioned_replace_misses_after_an_advance() {
    let fixture = DatabaseFixture::new().await;
    let record = fixture.store.register_cron(schedule(0)).await.unwrap();
    let (id, incarnation) = (record.admission.id, record.incarnation);
    assert!(fixture
        .store
        .advance_cron(advance(&record, Some(1_000)))
        .await
        .unwrap());
    let mut replacement = schedule_with_id(&record.admission);
    replacement.input = Bytes::from_static(b"replacement template");
    replacement.fingerprint = *blake3::hash(b"replacement template").as_bytes();
    replacement.first_due_unix_millis = 1_000;
    let stale = fixture
        .store
        .replace_cron(replacement.clone(), incarnation, Some(0));
    assert!(stale.await.unwrap().is_none());
    let kept = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert_eq!(kept.incarnation, incarnation);
    assert_eq!(kept.admission.input, record.admission.input);
    let current = fixture
        .store
        .replace_cron(replacement.clone(), incarnation, Some(1_000))
        .await
        .unwrap()
        .unwrap();
    assert_ne!(current.incarnation, incarnation);
    assert!(!current.cancelled);
    assert_eq!(current.next_due_unix_millis, Some(1_000));
    let stored = fixture
        .reconnect()
        .await
        .get_cron(id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.incarnation, current.incarnation);
    assert_eq!(stored.admission.input, replacement.input);
    let again = fixture
        .store
        .replace_cron(replacement, incarnation, Some(1_000));
    assert!(again.await.unwrap().is_none());
    assert!(!fixture
        .store
        .advance_cron(advance(&kept, Some(2_000)))
        .await
        .unwrap());
}

/// 已取消记录的重建开启新代次，可以换成新模板；活动记录的模板仍不可替换。
#[tokio::test]
async fn rebuilding_a_cancelled_schedule_replaces_its_template() {
    let fixture = DatabaseFixture::new().await;
    let input = schedule(0);
    let old = fixture.store.register_cron(input.clone()).await.unwrap();
    assert!(fixture
        .store
        .cancel_cron(
            input.id,
            old.incarnation,
            Duration::from_secs(60),
            Actor::system()
        )
        .await
        .unwrap());
    let mut replaced = input;
    replaced.input = Bytes::from_static(b"replacement template");
    replaced.fingerprint = *blake3::hash(b"replacement template").as_bytes();
    let rebuilt = fixture.store.register_cron(replaced.clone()).await.unwrap();
    assert_ne!(rebuilt.incarnation, old.incarnation);
    assert!(!rebuilt.cancelled);
    let stored = fixture
        .reconnect()
        .await
        .get_cron(replaced.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.incarnation, rebuilt.incarnation);
    assert_eq!(stored.admission.input, replaced.input);
    assert_eq!(stored.admission.fingerprint, replaced.fingerprint);
    assert!(matches!(
        fixture
            .store
            .register_cron(schedule_with_id(&replaced))
            .await,
        Err(TaskStoreError::IdempotencyConflict)
    ));
}

fn schedule_with_id(existing: &CronAdmission) -> CronAdmission {
    CronAdmission {
        id: existing.id,
        ..schedule(0)
    }
}
