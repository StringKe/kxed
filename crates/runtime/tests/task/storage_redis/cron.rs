use super::support::{Fixture, admission, declaration};
use fred::interfaces::LuaInterface;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronAdvance, CronList, CronOccurrenceQuery, CronScan, CronStore,
    StoredCronSchedule, TaskStore, TaskStoreError,
};
use std::time::Duration;

fn schedule() -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: "schedule-input".into(),
        fingerprint: [3; 32],
        first_due_unix_ms: 0,
        actor: Actor::system(),
    }
}

fn advance(record: &StoredCronSchedule, next: Option<i64>) -> CronAdvance {
    CronAdvance {
        id: record.admission.id,
        incarnation: record.incarnation,
        scheduled_unix_ms: record.next_due_unix_ms.unwrap(),
        next_due_unix_ms: next,
        task: admission(),
        retention: Duration::from_secs(2),
        admit: true,
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cron_cancel_reregister_fences_prior_generation_and_retains_occurrences() {
    let fixture = Fixture::new().await;
    let input = schedule();
    let first = fixture.store.register_cron(input.clone()).await.unwrap();
    fixture
        .store
        .advance_cron(advance(&first, None))
        .await
        .unwrap();
    assert!(
        fixture
            .store
            .get_cron(input.id)
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_ms
            .is_none()
    );
    assert!(
        fixture
            .store
            .cancel_cron(
                input.id,
                first.incarnation,
                Duration::from_secs(1),
                Actor::system()
            )
            .await
            .unwrap()
    );
    let second = fixture.store.register_cron(input.clone()).await.unwrap();
    assert_ne!(first.incarnation, second.incarnation);
    assert!(
        !fixture
            .store
            .advance_cron(advance(&first, None))
            .await
            .unwrap()
    );
    assert!(
        !fixture
            .store
            .cancel_cron(
                input.id,
                first.incarnation,
                Duration::from_secs(1),
                Actor::system()
            )
            .await
            .unwrap()
    );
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
    assert!(
        fixture
            .store
            .advance_cron(advance(&second, None))
            .await
            .unwrap()
    );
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
async fn cron_list_pages_active_schedules_of_one_declaration_by_id() {
    let fixture = Fixture::new().await;
    let mut active = Vec::new();
    for _ in 0..3 {
        active.push(fixture.store.register_cron(schedule()).await.unwrap());
    }
    let cancelled = fixture.store.register_cron(schedule()).await.unwrap();
    assert!(
        fixture
            .store
            .cancel_cron(
                cancelled.admission.id,
                cancelled.incarnation,
                Duration::from_secs(1),
                Actor::system()
            )
            .await
            .unwrap()
    );
    let mut expected: Vec<_> = active.iter().map(|record| record.admission.id).collect();
    expected.sort();
    let list = |after, limit| CronList {
        task_type: declaration(),
        after,
        limit,
    };
    let first = fixture.store.list_cron(list(None, 2)).await.unwrap();
    let rest = fixture
        .store
        .list_cron(list(Some(first[1].admission.id), 2))
        .await
        .unwrap();
    let ids: Vec<_> = first
        .iter()
        .chain(&rest)
        .map(|record| record.admission.id)
        .collect();
    assert_eq!(ids, expected);
    assert!(fixture.store.list_cron(list(None, 0)).await.is_err());
    fixture.close().await;
}

async fn set_field(fixture: &Fixture, key: &str, field: &str, value: &str) {
    let _: i64 = fixture
        .client
        .eval(
            "return redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])",
            vec![key.to_owned()],
            vec![field.to_owned(), value.to_owned()],
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_corrupt_due_schedule_is_reported_by_key_and_leaves_the_rest_of_the_scan_intact() {
    let fixture = Fixture::new().await;
    let healthy = fixture.store.register_cron(schedule()).await.unwrap();
    let victim = fixture.store.register_cron(schedule()).await.unwrap();
    let key = format!("{}:cron:{}", fixture.base(), victim.admission.id);
    let (record, audit): (String, String) = fixture
        .client
        .eval(
            "return {redis.call('HGET', KEYS[1], 'm'), redis.call('HGET', KEYS[1], 'a')}",
            vec![key.clone()],
            Vec::<String>::new(),
        )
        .await
        .unwrap();
    let victim_key = (victim.admission.id, victim.incarnation);
    let scan = |excluded| CronScan {
        declarations: vec![declaration()],
        limit: 8,
        excluded,
    };
    // 注册者审计损坏由 Rust 解码发现，索引与状态不一致由扫描脚本发现，两条路径都按行上报。
    let mut inconsistent: serde_json::Value = serde_json::from_str(&record).unwrap();
    inconsistent["state"] = 2.into();
    for (field, value) in [("a", "{".to_owned()), ("m", inconsistent.to_string())] {
        set_field(&fixture, &key, field, &value).await;
        let due = fixture.store.scan_cron(scan(Vec::new())).await.unwrap();
        let ids: Vec<_> = due.schedules.iter().map(|due| due.admission.id).collect();
        assert_eq!(ids, vec![healthy.admission.id], "{field}");
        assert_eq!(due.corrupt, vec![victim_key], "{field}");
        let due = fixture
            .store
            .scan_cron(scan(vec![victim_key]))
            .await
            .unwrap();
        assert_eq!(due.schedules.len(), 1, "{field}");
        assert!(due.corrupt.is_empty(), "{field}");
        set_field(&fixture, &key, "a", &audit).await;
    }
    set_field(&fixture, &key, "m", "{").await;
    assert_eq!(
        fixture.store.scan_cron(scan(Vec::new())).await.err(),
        Some(TaskStoreError::CorruptRecord)
    );
    set_field(&fixture, &key, "m", &record).await;
    let due = fixture.store.scan_cron(scan(Vec::new())).await.unwrap();
    assert_eq!(due.schedules.len(), 2);
    assert!(due.corrupt.is_empty());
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
            .map(|item| item.id.scheduled_unix_ms())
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
    assert_eq!(second[0].id.scheduled_unix_ms(), 147);
    while fixture.store.prune(64, Duration::ZERO).await.unwrap() != 0 {}
    assert_eq!(fixture.store.cron_occurrences(query).await.unwrap(), first);
    fixture.close().await;
}
