use super::support::{Fixture, admission, claim, until_async};
use fred::interfaces::LuaInterface;
use kxed_core::audit::Actor;
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{RedisTaskStore, TaskStore, TaskStoreError};
use std::time::Duration;

async fn quarantined(fixture: &Fixture) -> Vec<String> {
    let mut entries: Vec<String> = fixture
        .client
        .eval(
            "return redis.call('ZRANGE', KEYS[1], 0, -1)",
            vec![format!("{}:quarantine", fixture.base())],
            Vec::<String>::new(),
        )
        .await
        .unwrap();
    entries.sort();
    entries
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn undecodable_claimed_records_are_quarantined_without_dropping_the_batch() {
    let fixture = Fixture::new().await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        let task = admission();
        fixture.store.admit(task.clone()).await.unwrap();
        ids.push(task.id);
    }
    let key = |id| format!("{}:task:{id}", fixture.base());
    // 第一条只有 Rust 解码会拒绝，脚本照常写入租约；第二条的审计字段损坏，脚本在写入前拒绝。
    let _: i64 = fixture.client.eval("local m = cjson.decode(redis.call('HGET', KEYS[1], 'm')); m.fingerprint = 'not-hex'; redis.call('HSET', KEYS[1], 'm', cjson.encode(m)); return redis.call('HSET', KEYS[2], 'a', '{')", vec![key(ids[0]), key(ids[1])], Vec::<String>::new()).await.unwrap();
    let claimed = fixture.store.claim(claim(1)).await.unwrap();
    let claimed: Vec<_> = claimed.iter().map(|task| task.admission.id).collect();
    assert_eq!(claimed, vec![ids[2]]);
    let mut expected = vec![format!("task:{}", ids[0]), format!("task:{}", ids[1])];
    expected.sort();
    assert_eq!(quarantined(&fixture).await, expected);
    assert!(fixture.store.claim(claim(2)).await.unwrap().is_empty());
    let kept = fixture.store.get(ids[1]).await.unwrap().unwrap();
    assert_eq!(kept.status, TaskStatus::Queued);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn corrupt_retention_entries_are_quarantined_and_do_not_block_pruning() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let retention = Duration::from_millis(1);
    let cancelled = fixture
        .store
        .cancel(task.id, "cancelled".into(), retention, Actor::system())
        .await
        .unwrap();
    assert_eq!(cancelled, Some(TaskStatus::Cancelled));
    let missing = format!("task:{}", "f".repeat(32));
    let _: i64 = fixture
        .client
        .eval(
            "return redis.call('ZADD', KEYS[1], 0, ARGV[1], 0, ARGV[2])",
            vec![format!("{}:expires", fixture.base())],
            vec![missing.clone(), "unknown".to_owned()],
        )
        .await
        .unwrap();
    // 损坏条目的分数为 0，第一次清理就隔离它们；取消记录按存储时钟到期后才被清掉。
    until_async(async || fixture.store.prune(64, Duration::ZERO).await.unwrap() == 1).await;
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
    assert_eq!(
        quarantined(&fixture).await,
        vec![missing, "unknown".to_owned()]
    );
    assert_eq!(fixture.store.prune(64, Duration::ZERO).await.unwrap(), 0);
    fixture.close().await;
}

/// 字段类型不符让清理脚本出 Lua 运行时错误：同样归于这一条并隔离，不让它停在队首挡住后续清理。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_mistyped_retention_entry_is_quarantined_instead_of_failing_the_prune() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let retention = Duration::from_millis(1);
    let cancelled = fixture
        .store
        .cancel(task.id, "cancelled".into(), retention, Actor::system())
        .await
        .unwrap();
    assert_eq!(cancelled, Some(TaskStatus::Cancelled));
    let key = format!("{}:task:{}", fixture.base(), task.id);
    let _: i64 = fixture.client.eval("local m = cjson.decode(redis.call('HGET', KEYS[1], 'm')); m.parent = {depth = 1}; return redis.call('HSET', KEYS[1], 'm', cjson.encode(m))", vec![key], Vec::<String>::new()).await.unwrap();
    let expected = vec![format!("task:{}", task.id)];
    until_async(async || {
        assert_eq!(fixture.store.prune(64, Duration::ZERO).await.unwrap(), 0);
        quarantined(&fixture).await == expected
    })
    .await;
    assert_eq!(fixture.store.prune(64, Duration::ZERO).await.unwrap(), 0);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_missing_format_marker_beside_existing_data_fails_closed() {
    let fixture = Fixture::new().await;
    fixture.store.admit(admission()).await.unwrap();
    let marker = vec![format!("{}:format", fixture.base())];
    let _: i64 = fixture
        .client
        .eval(
            "return redis.call('DEL', KEYS[1])",
            marker.clone(),
            Vec::<String>::new(),
        )
        .await
        .unwrap();
    assert!(matches!(
        RedisTaskStore::connect(fixture.config.clone()).await,
        Err(TaskStoreError::CorruptRecord)
    ));
    let present: i64 = fixture
        .client
        .eval(
            "return redis.call('EXISTS', KEYS[1])",
            marker,
            Vec::<String>::new(),
        )
        .await
        .unwrap();
    assert_eq!(present, 0);
    assert_eq!(
        fixture.store.health().await,
        Err(TaskStoreError::CorruptRecord)
    );
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn integer_fencing_above_lua_float_precision_remains_exact() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let key = format!("{}:task:{}", fixture.base(), task.id);
    let _: i64 = fixture.client.eval("local m = cjson.decode(redis.call('HGET', KEYS[1], 'm')); m.generation = '9007199254740992'; return redis.call('HSET', KEYS[1], 'm', cjson.encode(m))", vec![key], Vec::<String>::new()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_eq!(lease.generation, 9_007_199_254_740_993);
    assert!(fixture.store.release(lease).await.unwrap());
    let next = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_eq!(next.generation, lease.generation + 1);
    assert!(
        !fixture
            .store
            .renew(lease, Duration::from_secs(1))
            .await
            .unwrap()
    );
    assert!(
        fixture
            .store
            .renew(next, Duration::from_secs(1))
            .await
            .unwrap()
    );
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn overflowing_retention_fails_before_any_terminal_write() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_eq!(
        fixture
            .store
            .finish(
                lease,
                TaskStatus::Succeeded,
                "result".into(),
                Duration::from_millis(i64::MAX as u64)
            )
            .await,
        Err(TaskStoreError::InvalidRecord)
    );
    let record = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Running);
    assert_eq!(record.lease, Some(lease));
    assert!(record.result.is_none());
    fixture.close().await;
}
