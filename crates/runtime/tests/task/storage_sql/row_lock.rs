use super::support::DatabaseFixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::TaskId;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, Statement,
    TransactionTrait,
};
use std::future::Future;
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use tokio::task::JoinHandle;

/// 外部事务对一条记录取的行锁。等待者从数据库的锁视图读出，写入是否已排上锁不按本机时钟估计。
pub struct RowLock {
    held: DatabaseTransaction,
    observer: DatabaseConnection,
    waiters: String,
}

impl RowLock {
    pub async fn hold(fixture: &DatabaseFixture, id: TaskId) -> Self {
        let held = fixture.database.begin().await.unwrap();
        let statement = format!(
            "SELECT id FROM kxed_task_records WHERE namespace = '{}' AND id = '{id}' FOR UPDATE",
            fixture.namespace
        );
        held.execute_unprepared(&statement).await.unwrap();
        let backend = fixture.database.get_database_backend();
        let (holder, waiters): (&str, fn(&str) -> String) = match backend {
            DbBackend::Postgres => ("SELECT pg_backend_pid()::text AS holder", |pid| {
                format!(
                    "SELECT COUNT(*) AS waiters FROM pg_stat_activity WHERE {pid} = ANY(pg_blocking_pids(pid))"
                )
            }),
            _ if tidb(&fixture.database).await => {
                ("SELECT CAST(@@tidb_current_ts AS CHAR) AS holder", |ts| {
                    format!(
                        "SELECT COUNT(*) AS waiters FROM information_schema.DATA_LOCK_WAITS WHERE CURRENT_HOLDING_TRX_ID = {ts}"
                    )
                })
            }
            DbBackend::MySql => ("SELECT CAST(CONNECTION_ID() AS CHAR) AS holder", |id| {
                format!(
                    "SELECT COUNT(*) AS waiters FROM performance_schema.data_lock_waits w JOIN performance_schema.threads t ON t.THREAD_ID = w.BLOCKING_THREAD_ID WHERE t.PROCESSLIST_ID = {id}"
                )
            }),
            other => panic!("{other:?} has no row locks"),
        };
        let row = held
            .query_one_raw(Statement::from_string(backend, holder))
            .await
            .unwrap()
            .unwrap();
        let holder: String = row.try_get("", "holder").unwrap();
        Self {
            held,
            observer: fixture.database.clone(),
            waiters: waiters(&holder),
        }
    }

    /// 锁视图在独立连接上读：PostgreSQL 在同一事务里缓存会话状态，持锁事务自己读不到新的等待者。
    async fn waiters(&self) -> i64 {
        let statement = Statement::from_string(self.observer.get_database_backend(), &self.waiters);
        let row = self
            .observer
            .query_one_raw(statement)
            .await
            .unwrap()
            .unwrap();
        row.try_get("", "waiters").unwrap()
    }

    pub async fn until_waiters(&self, count: i64) {
        tokio::time::timeout(EVENT_LIMIT, async {
            while self.waiters().await < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{count} writers never queued on the row lock"));
    }

    pub async fn release(self) {
        self.held.rollback().await.unwrap();
    }
}

async fn tidb(database: &DatabaseConnection) -> bool {
    let row = database
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT VERSION() AS version",
        ))
        .await
        .unwrap()
        .unwrap();
    row.try_get::<String>("", "version")
        .unwrap()
        .contains("TiDB")
}

/// 先在调用方里 poll 一次再交给 runtime：group commit 在第一次 poll 里同步入队，返回时写入已排在批次通道上。
pub fn enqueued<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
) -> JoinHandle<T> {
    let mut future = Box::pin(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => tokio::spawn(async move { value }),
        Poll::Pending => tokio::spawn(future),
    }
}
