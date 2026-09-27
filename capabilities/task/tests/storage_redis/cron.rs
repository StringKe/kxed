use super::support::{admission, declaration, Fixture};
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronOccurrenceQuery, CronScan, CronStore, StoredCronSchedule,
    TaskStore, TaskStoreError,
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
async fn cron_advance_creates_one_occurrence_and_one_task_atomically() {
    let fixture = Fixture::new().await;
    let other = fixture.reconnect().await;
    let record = fixture.store.register_cron(schedule()).await.unwrap();
    let scan = other
        .scan_cron(CronScan {
            declarations: vec![declaration()],
            limit: 1,
            excluded: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(scan.schedules.len(), 1);
    assert!(scan.now_unix_millis > 0);
    let first = advance(&record, Some(scan.now_unix_millis + 60_000));
    let second = advance(&record, first.next_due_unix_millis);
    let (left, right) = tokio::join!(
        fixture.store.advance_cron(first.clone()),
        other.advance_cron(second.clone())
    );
    assert_ne!(left.unwrap(), right.unwrap());
    let occurrences = other
        .cron_occurrences(CronOccurrenceQuery {
            id: record.admission.id,
            incarnation: record.incarnation,
            after: None,
            limit: 32,
        })
        .await
        .unwrap();
    assert_eq!(occurrences.len(), 1);
    let accepted = occurrences[0].task_id;
    let rejected = if accepted == first.task.id {
        second.task.id
    } else {
        first.task.id
    };
    assert!(other.get(accepted).await.unwrap().is_some());
    assert!(other.get(rejected).await.unwrap().is_none());
    assert!(!other.advance_cron(first).await.unwrap());
    assert!(other
        .scan_cron(CronScan {
            declarations: vec![declaration()],
            limit: 1,
            excluded: Vec::new(),
        })
        .await
        .unwrap()
        .schedules
        .is_empty());
    other.close().await.unwrap();
    fixture.close().await;
}

/// 被排除的代次不占扫描页，同 id 的其他代次不受影响。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_scan_skips_excluded_generations_without_shrinking_the_page() {
    let fixture = Fixture::new().await;
    let mut registered = Vec::new();
    for due in 0..3 {
        let input = CronAdmission {
            first_due_unix_millis: due,
            ..schedule()
        };
        registered.push(fixture.store.register_cron(input).await.unwrap());
    }
    let scan = |excluded: Vec<_>| {
        fixture.store.scan_cron(CronScan {
            declarations: vec![declaration()],
            limit: 1,
            excluded,
        })
    };
    let key = |record: &StoredCronSchedule| (record.admission.id, record.incarnation);
    let page = scan(vec![key(&registered[0]), key(&registered[1])])
        .await
        .unwrap();
    assert_eq!(page.schedules.len(), 1);
    assert_eq!(page.schedules[0].admission.id, registered[2].admission.id);
    let stale = (registered[0].admission.id, [0; 16]);
    let page = scan(vec![stale]).await.unwrap();
    assert_eq!(page.schedules[0].admission.id, registered[0].admission.id);
    fixture.close().await;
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

/// 以游标为条件的替换在 advance 推进游标之后落空，记录保持原代次；按当前游标替换直接开启新代次，不经过已取消状态。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_cursor_conditioned_replace_misses_after_an_advance() {
    let fixture = Fixture::new().await;
    let record = fixture.store.register_cron(schedule()).await.unwrap();
    let (id, incarnation) = (record.admission.id, record.incarnation);
    let advanced = fixture.store.advance_cron(advance(&record, Some(1_000)));
    assert!(advanced.await.unwrap());
    let replacement = CronAdmission {
        input: "replacement-input".into(),
        fingerprint: [4; 32],
        first_due_unix_millis: 1_000,
        ..record.admission.clone()
    };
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
    let stored = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert_eq!(stored.incarnation, current.incarnation);
    assert_eq!(stored.admission.input, replacement.input);
    let again = fixture
        .store
        .replace_cron(replacement, incarnation, Some(1_000));
    assert!(again.await.unwrap().is_none());
    let old = fixture.store.advance_cron(advance(&kept, Some(2_000)));
    assert!(!old.await.unwrap());
    fixture.close().await;
}

/// 已取消记录的重建开启新代次，可以换成新模板；活动记录的模板仍不可替换。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_rebuild_after_cancel_replaces_the_template() {
    let fixture = Fixture::new().await;
    let input = schedule();
    let first = fixture.store.register_cron(input.clone()).await.unwrap();
    assert!(fixture
        .store
        .cancel_cron(
            input.id,
            first.incarnation,
            Duration::from_secs(60),
            Actor::system()
        )
        .await
        .unwrap());
    let mut replaced = input.clone();
    replaced.input = "replacement-input".into();
    replaced.fingerprint = [4; 32];
    let rebuilt = fixture.store.register_cron(replaced.clone()).await.unwrap();
    assert_ne!(rebuilt.incarnation, first.incarnation);
    let stored = fixture.store.get_cron(input.id).await.unwrap().unwrap();
    assert!(!stored.cancelled);
    assert_eq!(stored.incarnation, rebuilt.incarnation);
    assert_eq!(stored.admission.input, replaced.input);
    assert_eq!(stored.admission.fingerprint, replaced.fingerprint);
    assert!(matches!(
        fixture.store.register_cron(input).await,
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
