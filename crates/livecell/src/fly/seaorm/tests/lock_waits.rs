//! 外部事务持有的行锁：排在它后面的写入从数据库的锁视图读出，写入是否已排上锁不按本机时钟估计。

use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, Statement};
use std::time::Duration;

/// 只防挂死；本 crate 不依赖 kxed-core，拿不到 EVENT_LIMIT。
const QUEUE_GUARD: Duration = Duration::from_secs(45);

pub(super) struct LockWaiters {
    observer: DatabaseConnection,
    query: String,
}

impl LockWaiters {
    /// `holder` 已经取得行锁。等待者按阻塞链传递计数：排在另一个等待者后面的写入同样算排上了。
    pub(super) async fn of(holder: &DatabaseTransaction, observer: &DatabaseConnection) -> Self {
        let backend = observer.get_database_backend();
        let (id, query): (&str, fn(&str) -> String) = match backend {
            DbBackend::Postgres => ("SELECT pg_backend_pid()::text AS holder", |pid| {
                format!(
                    "WITH RECURSIVE blocked(pid) AS (SELECT pid FROM pg_stat_activity WHERE {pid} = ANY(pg_blocking_pids(pid)) UNION SELECT a.pid FROM pg_stat_activity a JOIN blocked b ON b.pid = ANY(pg_blocking_pids(a.pid))) SELECT COUNT(*) AS waiters FROM blocked"
                )
            }),
            _ if tidb(observer).await => {
                ("SELECT CAST(@@tidb_current_ts AS CHAR) AS holder", |ts| {
                    format!(
                        "WITH RECURSIVE blocked(trx) AS (SELECT TRX_ID FROM information_schema.DATA_LOCK_WAITS WHERE CURRENT_HOLDING_TRX_ID = {ts} UNION SELECT w.TRX_ID FROM information_schema.DATA_LOCK_WAITS w JOIN blocked b ON w.CURRENT_HOLDING_TRX_ID = b.trx) SELECT COUNT(*) AS waiters FROM blocked"
                    )
                })
            }
            DbBackend::MySql => ("SELECT CAST(CONNECTION_ID() AS CHAR) AS holder", |id| {
                format!(
                    "WITH RECURSIVE blocked(trx) AS (SELECT w.REQUESTING_ENGINE_TRANSACTION_ID FROM performance_schema.data_lock_waits w JOIN performance_schema.threads t ON t.THREAD_ID = w.BLOCKING_THREAD_ID WHERE t.PROCESSLIST_ID = {id} UNION SELECT w.REQUESTING_ENGINE_TRANSACTION_ID FROM performance_schema.data_lock_waits w JOIN blocked b ON w.BLOCKING_ENGINE_TRANSACTION_ID = b.trx) SELECT COUNT(*) AS waiters FROM blocked"
                )
            }),
            other => panic!("{other:?} has no row locks"),
        };
        let row = holder
            .query_one_raw(Statement::from_string(backend, id))
            .await
            .unwrap()
            .unwrap();
        let holder: String = row.try_get("", "holder").unwrap();
        Self {
            observer: observer.clone(),
            query: query(&holder),
        }
    }

    async fn count(&self) -> i64 {
        let statement = Statement::from_string(self.observer.get_database_backend(), &self.query);
        let row = self
            .observer
            .query_one_raw(statement)
            .await
            .unwrap()
            .unwrap();
        row.try_get("", "waiters").unwrap()
    }

    pub(super) async fn until(&self, count: i64) {
        tokio::time::timeout(QUEUE_GUARD, async {
            while self.count().await < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{count} writers never queued on the row lock"));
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
