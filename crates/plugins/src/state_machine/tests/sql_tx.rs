#[cfg(feature = "state-machine-sqlite")]
#[tokio::test]
async fn sql_external_transaction_rolls_back_and_commits_atomically() {
    use crate::state_machine::tests::core::{order_definition, OrderData, OrderEvent, OrderState};
    use crate::state_machine::{FireOptions, SqlStateMachineStore, StateMachineHandle};
    use sea_orm::{ConnectionTrait, TransactionTrait};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlStateMachineStore::migrate(&db).await.unwrap();
    db.execute_unprepared("CREATE TABLE demo_orders (id TEXT PRIMARY KEY, status TEXT NOT NULL)")
        .await
        .unwrap();

    let hits = Arc::new(AtomicUsize::new(0));
    let store = SqlStateMachineStore::new(db.clone()).unwrap();
    let handle = StateMachineHandle::with_sql(store, Duration::from_secs(5));
    let sm = handle.bind(order_definition(Arc::clone(&hits)));

    sm.create("tx-ord-1", OrderData { amount_cents: 800 })
        .await
        .unwrap();

    // 1. 在外部事务中流转并回滚：状态与业务表必须同时回滚，且回调未执行。
    let tx = db.begin().await.unwrap();
    tx.execute_unprepared("INSERT INTO demo_orders (id, status) VALUES ('tx-ord-1', 'pending')")
        .await
        .unwrap();
    let pending = sm
        .fire_in_tx(&tx, "tx-ord-1", OrderEvent::Submit, FireOptions::new())
        .await
        .unwrap();
    assert_eq!(pending.outcome().to, OrderState::PendingPayment);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    tx.rollback().await.unwrap();

    let after_rollback = sm.load("tx-ord-1").await.unwrap().unwrap();
    assert_eq!(after_rollback.state, OrderState::Draft);
    assert_eq!(after_rollback.version, 0);

    // 2. 重新开启事务提交，并在 commit 后触发异步回调。
    let tx = db.begin().await.unwrap();
    tx.execute_unprepared("INSERT INTO demo_orders (id, status) VALUES ('tx-ord-1', 'pending')")
        .await
        .unwrap();
    let pending = sm
        .fire_in_tx(&tx, "tx-ord-1", OrderEvent::Submit, FireOptions::new())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let outcome = pending.run_hooks().await.unwrap();
    assert_eq!(outcome.to, OrderState::PendingPayment);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let committed = sm.load("tx-ord-1").await.unwrap().unwrap();
    assert_eq!(committed.state, OrderState::PendingPayment);
    assert_eq!(committed.version, 1);
}
