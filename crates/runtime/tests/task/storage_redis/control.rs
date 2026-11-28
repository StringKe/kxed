//! Redis 专有的控制面落点：互斥占用随结算从 `:exclusive` 删除，到期的控制行在读取时从 `:control` 与 `:control:until` 一并清掉。
//! 与 SQL 共用的行为在 `storage_contract::{exclusive, control}` 里证明。

use crate::storage_contract::RETENTION;
use crate::support::{admission, claim, until_async, Fixture};
use fred::interfaces::LuaInterface;
use kxed_runtime::task::storage::{
    ControlKind, ControlRow, Exclusive, ExclusivePolicy, TaskAdmission, TaskStore,
};
use kxed_runtime::task::TaskStatus;
use std::time::Duration;

fn keyed(mode: ExclusivePolicy) -> TaskAdmission {
    TaskAdmission {
        exclusive: Some(Exclusive::new("account:9", mode).unwrap()),
        ..admission()
    }
}

/// 测试客户端仅启用脚本接口，经 `EVAL` 读取哈希或有序集合基数。
async fn size(fixture: &Fixture, command: &str, key: String) -> i64 {
    let script = format!("return redis.call('{command}', KEYS[1])");
    let keys = vec![key];
    fixture
        .client
        .eval(script, keys, Vec::<String>::new())
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_settled_holder_leaves_no_exclusive_entry_behind() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let holds = || format!("{}:exclusive", fixture.base());
    store.admit(keyed(ExclusivePolicy::Queue)).await.unwrap();
    let holder = store.claim_rounds(claim(1)).await.unwrap();
    assert_eq!((holder.tasks.len(), holder.skipped.len()), (1, 0));
    store.admit(keyed(ExclusivePolicy::Skip)).await.unwrap();
    let latecomer = store.claim_rounds(claim(2)).await.unwrap();
    assert_eq!((latecomer.tasks.len(), latecomer.skipped.len()), (0, 1));
    assert_eq!(size(&fixture, "HLEN", holds()).await, 1);
    let skipped = latecomer.skipped[0].lease.unwrap();
    let cancelled = store.finish(skipped, TaskStatus::Cancelled, "skip".into(), RETENTION);
    assert!(cancelled.await.unwrap());
    let kept = size(&fixture, "HLEN", holds()).await;
    assert_eq!(kept, 1, "settling the skipped task kept the holder's entry");
    let held = holder.tasks[0].lease.unwrap();
    let finished = store.finish(held, TaskStatus::Succeeded, "done".into(), RETENTION);
    assert!(finished.await.unwrap());
    assert_eq!(size(&fixture, "HLEN", holds()).await, 0);
    fixture.close().await;
}

/// 持有者停止续租且后续无同键记录被认领时，占用条目在读取控制行时随到期删除，不随键的基数累积。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn an_abandoned_exclusive_entry_is_removed_once_it_expires() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let holds = || format!("{}:exclusive", fixture.base());
    let index = || format!("{}:exclusive:until", fixture.base());
    store.admit(keyed(ExclusivePolicy::Queue)).await.unwrap();
    let holder = store.claim_rounds(claim(1)).await.unwrap();
    assert_eq!(holder.tasks.len(), 1);
    assert_eq!(size(&fixture, "HLEN", holds()).await, 1);
    assert_eq!(size(&fixture, "ZCARD", index()).await, 1);
    let lease = holder.tasks[0].lease.unwrap();
    assert!(store.renew(lease, Duration::from_millis(1)).await.unwrap());
    until_async(async || {
        store.control_rows().await.unwrap();
        size(&fixture, "HLEN", holds()).await == 0
    })
    .await;
    assert_eq!(size(&fixture, "ZCARD", index()).await, 0);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn expired_control_rows_are_removed_when_read() {
    let fixture = Fixture::new().await;
    let store = &fixture.store;
    let pause = |queue: &str| ControlRow::new(ControlKind::QueuePause, queue).with_state(1);
    store.put_control(pause("mail"), None).await.unwrap();
    let shortest = Some(Duration::from_millis(1));
    store.put_control(pause("reports"), shortest).await.unwrap();
    until_async(async || store.control_rows().await.unwrap().len() == 1).await;
    assert_eq!(store.control_rows().await.unwrap()[0].name, "mail");
    let rows = format!("{}:control", fixture.base());
    assert_eq!(size(&fixture, "HLEN", rows).await, 1);
    let expiring = format!("{}:control:until", fixture.base());
    assert_eq!(size(&fixture, "ZCARD", expiring).await, 0);
    fixture.close().await;
}
