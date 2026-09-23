use super::support::{admission, claim, Fixture};
use fred::interfaces::LuaInterface;
use kxed_task::storage::{TaskStore, TaskStoreError};
use kxed_task::TaskStatus;
use std::time::Duration;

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
    assert!(!fixture
        .store
        .renew(lease, Duration::from_secs(1))
        .await
        .unwrap());
    assert!(fixture
        .store
        .renew(next, Duration::from_secs(1))
        .await
        .unwrap());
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
