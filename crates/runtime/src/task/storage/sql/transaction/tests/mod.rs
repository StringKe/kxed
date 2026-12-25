use super::super::SqlTaskStore;
use crate::task::TaskId;
use crate::task::storage::{StoredTaskType, TaskAdmission, TaskStore, TaskStoreError};
use bytes::Bytes;
use kxed_core::audit::Actor;
use sea_orm::TransactionTrait;
use std::time::Duration;

mod admission;
mod cancel;
#[cfg(feature = "task-sqlite")]
mod gate;
mod session;
mod settlement;
#[cfg(feature = "task-sqlite")]
mod shared_file;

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
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(input).as_bytes(),
        actor: Actor::system(),
        priority: crate::task::TaskPriority::Normal,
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
        let admitted = store.admit_by(admission(b"abandoned"), deadline).await;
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
#[cfg(feature = "task-sqlite")]
#[tokio::test]
async fn an_abandoned_lease_write_keeps_the_writer_until_sqlite_finishes_it() {
    use crate::task::storage::TaskLease;
    use sea_orm::{ConnectOptions, Database, SqliteTransactionMode, TransactionOptions};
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
    assert!(
        tokio::time::timeout(Duration::from_millis(100), renew)
            .await
            .is_err()
    );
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
#[cfg(feature = "task-sqlite")]
#[tokio::test]
async fn an_abandoned_cron_advance_keeps_the_writer_until_sqlite_rolls_it_back() {
    use crate::task::storage::{CronAdvance, CronStore};
    use sea_orm::{ConnectOptions, Database, SqliteTransactionMode, TransactionOptions};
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
        id: crate::task::CronScheduleId::from_bytes([4; 16]),
        incarnation: [1; 16],
        scheduled_unix_ms: 0,
        next_due_unix_ms: Some(1),
        task: admission(b"cron"),
        retention: Duration::from_secs(1),
        admit: true,
    };
    let advanced = store.advance_cron(advance);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), advanced)
            .await
            .is_err()
    );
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
