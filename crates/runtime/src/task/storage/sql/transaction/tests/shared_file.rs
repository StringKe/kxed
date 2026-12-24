use super::super::super::{SqlTaskStore, SqlTaskStoreConfig};
use crate::task::storage::{CronAdmission, CronStore};
use bytes::Bytes;
use kxed_core::audit::Actor;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 两侧写者在提交之间都留出空闲：写锁长期满占时任何等锁方都会饿死，那不是本用例要守的行为。
const WRITE_IDLE: Duration = Duration::from_millis(10);
const BUSINESS_WRITERS: usize = 2;
const BUSINESS_COMMITS: u32 = 300;

async fn business_write(database: &DatabaseConnection) -> Result<(), DbErr> {
    let options = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let transaction = database.begin_with_options(options).await?;
    transaction
        .execute_unprepared("INSERT INTO business_rows (n) VALUES (1)")
        .await?;
    tokio::time::sleep(Duration::from_millis(2)).await;
    transaction.commit().await
}

fn schedule(index: u32) -> CronAdmission {
    let mut id = [0; 16];
    id[..4].copy_from_slice(&index.to_be_bytes());
    CronAdmission {
        id: crate::task::CronScheduleId::from_bytes(id),
        task_type: super::admission(b"cron").task_type,
        input: Bytes::from_static(b"cron"),
        fingerprint: *blake3::hash(&id).as_bytes(),
        first_due_unix_ms: 1,
        actor: Actor::system(),
    }
}

/// 业务连接与 Task 存储共用一个 SQLite 文件并持续提交时，Task 的读后写事务在写锁上排队，不因快照过期或锁升级得到 BUSY。
#[tokio::test]
async fn task_writes_queue_behind_business_writes_on_a_shared_file() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("shared.sqlite");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let config = SqlTaskStoreConfig::default().with_url(url.clone());
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let (mut options, busy) = (ConnectOptions::new(url), config.connect_timeout);
    options
        .max_connections(BUSINESS_WRITERS as u32)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(move |sqlite| sqlite.busy_timeout(busy));
    let business = Database::connect(options).await.unwrap();
    business
        .execute_unprepared("CREATE TABLE business_rows (id INTEGER PRIMARY KEY, n INTEGER)")
        .await
        .unwrap();
    let committed = Arc::new(AtomicU32::new(0));
    let writers: Vec<_> = (0..BUSINESS_WRITERS)
        .map(|_| {
            let (business, committed) = (business.clone(), committed.clone());
            tokio::spawn(async move {
                while committed.load(Ordering::Relaxed) < BUSINESS_COMMITS {
                    business_write(&business).await?;
                    committed.fetch_add(1, Ordering::Relaxed);
                    tokio::time::sleep(WRITE_IDLE).await;
                }
                Ok::<_, DbErr>(())
            })
        })
        .collect();
    let registrations = async {
        let mut index = 0;
        while !writers.iter().any(tokio::task::JoinHandle::is_finished) {
            store
                .register_cron(schedule(index))
                .await
                .unwrap_or_else(|error| {
                    panic!("registration {index} failed beside business writes: {error:?}")
                });
            index += 1;
            tokio::time::sleep(WRITE_IDLE).await;
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, registrations)
        .await
        .expect("registrations keep committing while business writers commit");
    for writer in writers {
        writer
            .await
            .unwrap()
            .expect("business writes never see BUSY");
    }
    business.close().await.unwrap();
    store.close().await.unwrap();
}
