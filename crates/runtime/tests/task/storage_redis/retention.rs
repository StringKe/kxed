use super::support::{admission, claim, Fixture};
use fred::interfaces::LuaInterface;
use kxed_runtime::task::storage::{Inspection, TaskStore};
use kxed_runtime::task::TaskStatus;
use std::time::Duration;

/// 将记录的 `expires` 设到服务器时钟之前，等价于服务器墙钟前跳越过保留期：读取返回 `Expired` 与到期时刻，宽限期内的回收不删除记录。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_forward_clock_jump_past_retention_reads_as_expired_not_absent() {
    let fixture = Fixture::new().await;
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let lease = fixture.store.claim(claim(1)).await.unwrap()[0]
        .lease
        .unwrap();
    let retention = Duration::from_secs(300);
    let finish = fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "done".into(), retention);
    assert!(finish.await.unwrap());
    let past = fixture.store.clock().await.unwrap() - 1_000;
    let key = format!("{}:task:{}", fixture.base(), task.id);
    let script = "local m = cjson.decode(redis.call('HGET', KEYS[1], 'm')); m.expires = ARGV[1]; return redis.call('HSET', KEYS[1], 'm', cjson.encode(m))";
    let _: i64 = fixture
        .client
        .eval(script, vec![key], vec![past.to_string()])
        .await
        .unwrap();
    let inspection = fixture.store.inspect(task.id).await.unwrap();
    assert!(matches!(
        inspection,
        Inspection::Expired { expired_at_unix_ms } if expired_at_unix_ms == past
    ));
    assert!(fixture.store.get(task.id).await.unwrap().is_none());
    assert_eq!(
        fixture
            .store
            .prune(64, Duration::from_secs(60))
            .await
            .unwrap(),
        0
    );
    let inspection = fixture.store.inspect(task.id).await.unwrap();
    assert!(matches!(inspection, Inspection::Expired { .. }));
    fixture.close().await;
}
