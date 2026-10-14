use super::super::SqlTaskStore;
use crate::storage::{StoredTaskType, TaskAdmission, TaskStore, TaskStoreError};
use crate::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement, TransactionTrait};
use std::time::Duration;

/// 这些用例标了 `#[ignore]`，只在真实库轮次里运行；变量缺失或指向 SQLite 都是轮次配置错误，直接失败而不是静默通过。
pub(super) fn database_url() -> String {
    let url = std::env::var("KXED_TEST_TASK_DATABASE_URL")
        .expect("KXED_TEST_TASK_DATABASE_URL must name the PostgreSQL or MySQL test database");
    assert!(
        url.starts_with("postgres") || url.starts_with("mysql"),
        "KXED_TEST_TASK_DATABASE_URL must name a PostgreSQL or MySQL test database, not SQLite"
    );
    url
}

pub(super) fn admission(input: &'static [u8]) -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: StoredTaskType {
            kind: 100,
            name: "transaction_test".into(),
            version: 1,
        },
        input: Bytes::from_static(input),
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(input).as_bytes(),
        actor: Actor::system(),
        priority: crate::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

/// 调用方放弃后，自建池里排队的 BEGIN 必须在调用方期限结束，否则续租与结算排在这些占位后面等满 `connect_timeout`。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn abandoned_admissions_leave_no_begin_queued_on_the_pool() {
    let url = database_url();
    let config = super::super::SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let held = store.database.begin().await.unwrap();
    let runtime = tokio::runtime::Handle::current().metrics();
    let baseline = runtime.num_alive_tasks();
    let caller_limit = Duration::from_millis(100);
    for _ in 0..8 {
        let deadline = tokio::time::Instant::now() + caller_limit;
        let admitted = store.admit_within(admission(b"abandoned"), deadline).await;
        assert_eq!(admitted, Err(TaskStoreError::Overloaded));
    }
    let bound = kxed_core::testing::geometric_midpoint(caller_limit, config.connect_timeout);
    let drained = tokio::time::timeout(bound, async {
        while runtime.num_alive_tasks() > baseline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    assert!(
        drained.await.is_ok(),
        "abandoned BEGIN tasks must end at the caller deadline, not after connect_timeout"
    );
    held.rollback().await.unwrap();
    store.close().await.unwrap();
}

/// 外部写锁拖住续租语句时调用方放弃：sqlx worker 仍会把语句跑完，写闸必须等它跑完才交还。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn an_abandoned_lease_write_keeps_the_writer_until_sqlite_finishes_it() {
    use crate::storage::TaskLease;
    use sea_orm::{SqliteTransactionMode, TransactionOptions};
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("tasks.sqlite");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let config = super::super::SqlTaskStoreConfig {
        url: url.clone().into(),
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    let other = Database::connect(options).await.unwrap();
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let locked = other.begin_with_options(immediate).await.unwrap();
    let lease = TaskLease {
        id: TaskId::from_bytes([3; 16]),
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 1,
    };
    let renew = store.renew(lease, Duration::from_secs(1));
    assert!(tokio::time::timeout(Duration::from_millis(100), renew)
        .await
        .is_err());
    let group = store.driver.group().unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), group.serial_writer())
            .await
            .is_err(),
        "the writer must stay held while SQLite still runs the abandoned statement"
    );
    locked.rollback().await.unwrap();
    let writer = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, group.serial_writer()).await;
    assert!(writer.is_ok());
    drop(writer);
    other.close().await.unwrap();
    store.close().await.unwrap();
}

/// 外部写锁拖住 Cron 推进的事务语句时调用方放弃：写闸要等独立任务里的回滚跑完才交还。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn an_abandoned_cron_advance_keeps_the_writer_until_sqlite_rolls_it_back() {
    use crate::storage::{CronAdvance, CronStore};
    use sea_orm::{SqliteTransactionMode, TransactionOptions};
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let config = super::super::SqlTaskStoreConfig {
        url: url.clone().into(),
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    let other = Database::connect(options).await.unwrap();
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let locked = other.begin_with_options(immediate).await.unwrap();
    let advance = CronAdvance {
        id: crate::CronScheduleId::from_bytes([4; 16]),
        incarnation: [1; 16],
        scheduled_unix_millis: 0,
        next_due_unix_millis: Some(1),
        task: admission(b"cron"),
        retention: Duration::from_secs(1),
        admit: true,
    };
    let advanced = store.advance_cron(advance);
    assert!(tokio::time::timeout(Duration::from_millis(100), advanced)
        .await
        .is_err());
    let group = store.driver.group().unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), group.serial_writer())
            .await
            .is_err(),
        "the writer must stay held until the abandoned transaction is rolled back"
    );
    locked.rollback().await.unwrap();
    let writer = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, group.serial_writer()).await;
    assert!(writer.is_ok());
    drop(writer);
    other.close().await.unwrap();
    store.close().await.unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn database_releases_idle_transaction_locks_without_client_cleanup() {
    let mut options = ConnectOptions::new(database_url());
    options.max_connections(2).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store = SqlTaskStore::new(
        database.clone(),
        uuid::Uuid::new_v4().to_string(),
        ActorIdKind::BigInt,
    )
    .await
    .unwrap();
    let id = TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes());
    store
        .admit(TaskAdmission {
            id,
            task_type: StoredTaskType {
                kind: 100,
                name: "idle_transaction_test".into(),
                version: 1,
            },
            input: Bytes::from_static(b"original"),
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: *blake3::hash(b"original").as_bytes(),
            actor: Actor::system(),
            priority: crate::TaskPriority::Normal,
            trace: None,
            exclusive: None,
            unique: None,
        })
        .await
        .unwrap();
    let transaction = store.begin_transaction().await.unwrap();
    let statement = Query::update()
        .table(super::super::TABLE)
        .value("input", b"uncommitted".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    transaction.execute(&statement).await.unwrap();
    // 取消可能在锁后面等到服务器回收事务；保留期不在被测范围，取长值免得记录在读回前过期。
    let deadline = tokio::time::Instant::now() + kxed_core::testing::STORAGE_SETTLE;
    loop {
        let retention = kxed_core::testing::UNTESTED_LEASE;
        let cancel = store.cancel(id, Bytes::new(), retention, Actor::system());
        let cancelled = tokio::time::timeout_at(deadline, cancel)
            .await
            .expect("cancel stayed blocked behind the idle transaction lock");
        if matches!(cancelled, Ok(Some(TaskStatus::Cancelled))) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the server never reclaimed the idle transaction lock: {cancelled:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(
        store.get(id).await.unwrap().unwrap().admission.input,
        Bytes::from_static(b"original")
    );
    assert!(transaction.commit().await.is_err());
    let cleanup = Query::delete()
        .from_table(super::super::TABLE)
        .cond_where(store.by_id(id))
        .to_owned();
    database.execute(&cleanup).await.unwrap();
    database.close().await.unwrap();
}

/// 事务外的续租、释放与观察同样受会话级等待上限约束，迁移用过的唯一连接也不例外。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL or MySQL)"]
async fn statements_outside_transactions_carry_session_wait_limits() {
    let url = database_url();
    let (backend, query, expected): (_, _, &[&str]) = if url.starts_with("postgres") {
        (
            DbBackend::Postgres,
            "SELECT current_setting('statement_timeout') AS a, current_setting('lock_timeout') AS b",
            &["5s", "5s"],
        )
    } else {
        (
            DbBackend::MySql,
            "SELECT CAST(@@SESSION.lock_wait_timeout AS CHAR) AS a, CAST(@@SESSION.innodb_lock_wait_timeout AS CHAR) AS b",
            &["5", "5"],
        )
    };
    let config = super::super::SqlTaskStoreConfig {
        url: url.into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    assert_ne!(
        store.driver.dialect().audit,
        kxed_core::audit::SqlDialect::TiDb,
        "TiDB bounds waits with its own session variables; services rounds leaves this case out of the tidb round"
    );
    let row = store
        .database
        .query_one_raw(Statement::from_string(backend, query))
        .await
        .unwrap()
        .unwrap();
    let limits = [
        row.try_get::<String>("", "a").unwrap(),
        row.try_get::<String>("", "b").unwrap(),
    ];
    assert_eq!(limits.as_slice(), expected);
    store.close().await.unwrap();
}

/// 绕过 sqlx 的 BEGIN 与回复前被取消的 BEGIN 一样不计深度：回池探测必须结束它（PostgreSQL 关闭连接，MySQL 与 TiDB 回滚），
/// 否则唯一连接上随后的事务外写入落在永不提交的事务里，其他连接读不到。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn released_connection_never_carries_an_uncounted_transaction() {
    let url = database_url();
    let postgres = url.starts_with("postgres");
    let config = super::super::SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: format!("t{}", uuid::Uuid::new_v4().simple()),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let task = admission(b"original");
    let id = task.id;
    store.admit(task).await.unwrap();
    let connection = || async {
        let query = if postgres {
            "SELECT CAST(pg_backend_pid() AS BIGINT) AS id"
        } else {
            "SELECT CAST(CONNECTION_ID() AS SIGNED) AS id"
        };
        let query = Statement::from_string(store.database.get_database_backend(), query);
        let row = store.database.query_one_raw(query).await.unwrap().unwrap();
        row.try_get::<i64>("", "id").unwrap()
    };
    let clean = connection().await;
    assert_eq!(
        connection().await,
        clean,
        "a clean connection must return to the pool"
    );
    store.database.execute_unprepared("BEGIN").await.unwrap();
    if postgres {
        assert_ne!(connection().await, clean);
    }
    let write = Query::update()
        .table(super::super::TABLE)
        .value("input", b"carried".to_vec())
        .cond_where(store.by_id(id))
        .to_owned();
    store.database.execute(&write).await.unwrap();
    let observer = Database::connect(ConnectOptions::new(url)).await.unwrap();
    let read = Query::select()
        .column("input")
        .from(super::super::TABLE)
        .cond_where(store.by_id(id))
        .to_owned();
    let row = observer.query_one(&read).await.unwrap().unwrap();
    assert_eq!(
        row.try_get::<Vec<u8>>("", "input").unwrap(),
        b"carried".to_vec(),
        "a write after the released BEGIN must be committed, not held in an uncounted transaction"
    );
    observer.close().await.unwrap();
    store.close().await.unwrap();
}
