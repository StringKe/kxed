#[cfg(feature = "state-machine-sqlite")]
#[tokio::test]
async fn sql_external_transaction_rolls_back_and_commits_atomically() {
    use crate::state_machine::tests::core::{OrderData, OrderEvent, OrderState, order_definition};
    use crate::state_machine::{FireOptions, SqlStateMachineStore, StateMachineHandle};
    use sea_orm::{ConnectionTrait, TransactionTrait};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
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

#[cfg(all(feature = "state-machine-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn custom_table_prefix_and_override_tables_work_with_plugin_and_tx() {
    use crate::seaorm::SeaOrmPlugin;
    use crate::state_machine::tests::core::{OrderData, OrderEvent, OrderState, order_definition};
    use crate::state_machine::{
        FireOptions, StateMachineHandle, StateMachinePlugin, StateMachineTables,
    };
    use kxed_core::testing::PluginHarness;
    use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut running = PluginHarness::new()
        .config_override("state_machine.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(StateMachinePlugin::new().with_table_prefix("acme"))
        .boot()
        .await
        .unwrap();

    let db = running.require_state::<DatabaseConnection>().unwrap();
    let handle = running.require_state::<StateMachineHandle>().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let sm = handle.bind(order_definition(Arc::clone(&hits)));

    sm.create("ord-prefix-1", OrderData { amount_cents: 500 })
        .await
        .unwrap();
    let tx = db.begin().await.unwrap();
    let pending = sm
        .fire_in_tx(&tx, "ord-prefix-1", OrderEvent::Submit, FireOptions::new())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    pending.run_hooks().await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let loaded = sm.load("ord-prefix-1").await.unwrap().unwrap();
    assert_eq!(loaded.state, OrderState::PendingPayment);
    assert_eq!(loaded.version, 1);

    db.execute_unprepared("SELECT COUNT(*) FROM acme_sm_instances")
        .await
        .unwrap();
    db.execute_unprepared("SELECT COUNT(*) FROM acme_sm_transitions")
        .await
        .unwrap();
    assert!(
        db.execute_unprepared("SELECT COUNT(*) FROM kxed_sm_instances")
            .await
            .is_err(),
        "default table must not be created when prefix is overridden"
    );
    running.shutdown().await.unwrap();

    let custom = StateMachineTables::new("my_sm_inst", "my_sm_hist").unwrap();
    let mut custom_run = PluginHarness::new()
        .config_override("state_machine.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(StateMachinePlugin::new().with_tables(custom))
        .boot()
        .await
        .unwrap();
    let custom_db = custom_run.require_state::<DatabaseConnection>().unwrap();
    custom_db
        .execute_unprepared("SELECT COUNT(*) FROM my_sm_inst")
        .await
        .unwrap();
    custom_db
        .execute_unprepared("SELECT COUNT(*) FROM my_sm_hist")
        .await
        .unwrap();
    custom_run.shutdown().await.unwrap();

    assert!(StateMachineTables::new("dup", "DUP").is_err());
    let err = PluginHarness::new()
        .config_override("state_machine.backend", "database")
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(StateMachinePlugin::new().with_table_prefix("1invalid"))
        .boot()
        .await
        .err()
        .expect("must reject invalid prefix");
    assert!(err.is_configuration(), "{err}");
}

#[cfg(all(feature = "state-machine-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn non_sql_handle_rejects_sql_tx_apis_before_writing() {
    use crate::state_machine::tests::core::{OrderData, OrderEvent, order_definition};
    use crate::state_machine::{
        FireOptions, MemoryStateMachineStore, SqlStateMachineStore, StateMachineError,
        StateMachineHandle,
    };
    use sea_orm::TransactionTrait;
    use std::sync::{Arc, atomic::AtomicUsize};
    use std::time::Duration;

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlStateMachineStore::migrate(&db).await.unwrap();

    // 内存存储句柄传入 SQL 事务时，必须在写前返回 Unsupported 且不落入 SQL 表。
    let mem_handle = StateMachineHandle::new(
        Arc::new(MemoryStateMachineStore::default()),
        Duration::from_secs(5),
    );
    let mem_sm = mem_handle.bind(order_definition(Arc::new(AtomicUsize::new(0))));
    let tx = db.begin().await.unwrap();
    assert!(matches!(
        mem_sm
            .create_in_tx(&tx, "order-1", OrderData { amount_cents: 50 })
            .await
            .unwrap_err(),
        StateMachineError::Unsupported(_)
    ));
    assert!(matches!(
        mem_sm.load_in_tx(&tx, "order-1").await.unwrap_err(),
        StateMachineError::Unsupported(_)
    ));
    assert!(matches!(
        mem_sm
            .fire_in_tx(&tx, "order-1", OrderEvent::Pay, FireOptions::default())
            .await,
        Err(StateMachineError::Unsupported(_))
    ));
    tx.commit().await.unwrap();

    // SQL 句柄对照组：事务内写入与普通 load 读写同一套 SQL 存储。
    let sql_handle = StateMachineHandle::with_sql(
        SqlStateMachineStore::new(db.clone()).unwrap(),
        Duration::from_secs(5),
    );
    let sql_sm = sql_handle.bind(order_definition(Arc::new(AtomicUsize::new(0))));
    assert!(sql_sm.load("order-1").await.unwrap().is_none());
    let tx = db.begin().await.unwrap();
    sql_sm
        .create_in_tx(&tx, "order-1", OrderData { amount_cents: 50 })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(sql_sm.load("order-1").await.unwrap().is_some());
}
