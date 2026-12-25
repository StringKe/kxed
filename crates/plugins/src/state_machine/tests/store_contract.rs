use crate::state_machine::tests::core::{OrderData, OrderEvent, OrderState, order_definition};
use crate::state_machine::{
    FireOptions, MemoryStateMachineStore, StateMachineError, StateMachineHandle, StateMachineStore,
};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 所有存储适配器共享的行为契约测试：创建、CAS 冲突、幂等重放、非法转移拦截与历史分页。
async fn assert_store_contract(store: Arc<dyn StateMachineStore>) {
    let handle = StateMachineHandle::new(store, Duration::from_secs(5));
    let sm = handle.bind(order_definition(Arc::new(AtomicUsize::new(0))));

    assert!(sm.load("e-1").await.unwrap().is_none());

    let created = sm
        .create("e-1", OrderData { amount_cents: 100 })
        .await
        .unwrap();
    assert_eq!(created.state, OrderState::Draft);
    assert_eq!(created.version, 0);

    let dup = sm
        .create("e-1", OrderData { amount_cents: 200 })
        .await
        .unwrap_err();
    assert!(matches!(dup, StateMachineError::AlreadyExists { .. }));

    let same = sm
        .create_if_absent("e-1", OrderData { amount_cents: 200 })
        .await
        .unwrap();
    assert_eq!(same.data.amount_cents, 100);

    // 非法转移不会推进版本。
    let invalid = sm
        .fire("e-1", OrderEvent::Pay, FireOptions::new())
        .await
        .unwrap_err();
    assert!(matches!(
        invalid,
        StateMachineError::InvalidTransition { .. }
    ));

    // 正常流转 Draft -> PendingPayment (v1)。
    let t1 = sm
        .fire(
            "e-1",
            OrderEvent::Submit,
            FireOptions::new().with_actor("alice").with_key("k-submit"),
        )
        .await
        .unwrap();
    assert_eq!(t1.version, 1);
    assert_eq!(t1.to, OrderState::PendingPayment);

    // 过期版本号触发乐观锁冲突。
    let conflict = sm
        .fire(
            "e-1",
            OrderEvent::Pay,
            FireOptions::new().with_expected_version(0),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        conflict,
        StateMachineError::VersionConflict {
            expected: 0,
            actual: 1,
            ..
        }
    ));

    // PendingPayment -> Paid (v2) 并更新上下文数据。
    let t2 = sm
        .fire(
            "e-1",
            OrderEvent::Pay,
            FireOptions::new()
                .with_actor("bob")
                .with_key("k-pay")
                .with_next_data(OrderData { amount_cents: 150 }),
        )
        .await
        .unwrap();
    assert_eq!(t2.version, 2);
    assert_eq!(t2.to, OrderState::Paid);
    assert_eq!(t2.data.amount_cents, 150);

    // 幂等重放命中并返回原版本结果。
    let replay = sm
        .fire("e-1", OrderEvent::Pay, FireOptions::new().with_key("k-pay"))
        .await
        .unwrap();
    assert!(replay.idempotent_replay);
    assert_eq!(replay.version, 2);
    assert_eq!(replay.data.amount_cents, 150);

    // 历史按版本号倒序返回并支持游标分页。
    let page1 = sm.history("e-1", 1, None).await.unwrap();
    assert_eq!(page1.len(), 1);
    assert_eq!(page1[0].version, 2);
    assert_eq!(page1[0].actor.as_deref(), Some("bob"));

    let page2 = sm.history("e-1", 10, Some(page1[0].version)).await.unwrap();
    assert_eq!(page2.len(), 1);
    assert_eq!(page2[0].version, 1);
    assert_eq!(page2[0].actor.as_deref(), Some("alice"));
}

#[tokio::test]
async fn memory_store_satisfies_contract() {
    assert_store_contract(Arc::new(MemoryStateMachineStore::default())).await;
}

#[cfg(feature = "state-machine-sqlite")]
#[tokio::test]
async fn sqlite_store_satisfies_contract() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    crate::state_machine::SqlStateMachineStore::migrate(&db)
        .await
        .unwrap();
    let store = crate::state_machine::SqlStateMachineStore::new(db).unwrap();
    assert_store_contract(Arc::new(store)).await;
}

#[cfg(feature = "state-machine-redis")]
#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL pointing to a Redis Cluster"]
async fn redis_cluster_store_satisfies_contract_with_braces_in_prefix() {
    use crate::redis::fred::prelude::{ClientLike, Config, Pool};

    let url = std::env::var("KXED_TEST_REDIS_CLUSTER_URL")
        .expect("set KXED_TEST_REDIS_CLUSTER_URL to a Redis Cluster");
    let config = Config::from_url(&url).expect("valid cluster url");
    let pool = Pool::new(config, None, None, None, 2).expect("build cluster pool");
    let conn = pool.connect();
    pool.wait_for_connect().await.expect("connect cluster");

    let prefix = format!("kxed:{{sm}}:{}", std::process::id());
    let store = crate::state_machine::RedisStateMachineStore::new(pool.clone(), prefix, 16);
    assert_store_contract(Arc::new(store)).await;

    let _ = pool.quit().await;
    conn.abort();
}
