use super::{SqlTaskStore, TaskStoreError};
use sea_orm::{ConnAcquireErr, DatabaseConnection, DbErr};
use std::fmt::Display;

impl SqlTaskStore {
    /// SQL 读写路径的统一错误映射，见 [`acquire_or_unavailable`]。
    pub(super) fn acquire_or_unavailable(&self, error: impl Display + 'static) -> TaskStoreError {
        acquire_or_unavailable(&self.database, error)
    }
}

/// 池里每条连接都在用时等连接超时是过载：语句没有发出，确定未写入，返回 `Overloaded`。
/// 池未满时的超时来自新建连接失败，与其他驱动错误一样是存储故障，返回 `Unavailable`。
pub(super) fn acquire_or_unavailable(
    database: &DatabaseConnection,
    error: impl Display + 'static,
) -> TaskStoreError {
    let acquire = (&error as &dyn std::any::Any)
        .downcast_ref::<DbErr>()
        .is_some_and(|error| matches!(error, DbErr::ConnectionAcquire(ConnAcquireErr::Timeout)));
    if acquire && saturated(database) {
        return overloaded(error);
    }
    crate::storage::backend::unavailable(error)
}

/// BEGIN 在本地期限内没有完成时，池已满说明还在排队等连接，按过载处理；否则是连接上的 BEGIN 没有回复。
pub(super) fn begin_timed_out(
    database: &DatabaseConnection,
    error: impl Display + 'static,
) -> TaskStoreError {
    if saturated(database) {
        return overloaded(error);
    }
    crate::storage::backend::unavailable(error)
}

fn overloaded(error: impl Display + 'static) -> TaskStoreError {
    match (&error as &dyn std::any::Any).downcast_ref::<DbErr>() {
        Some(error) => {
            let cause = kxed_core::database::ErrorCause::of(error);
            tracing::debug!(
                kind = cause.kind,
                code = cause.code.as_deref(),
                "Task storage connection pool is saturated"
            );
        }
        None => tracing::debug!(%error, "Task storage connection pool is saturated"),
    }
    TaskStoreError::Overloaded
}

/// 只认 kxed-task 自己启用的驱动；其他变体（feature 统一带入的驱动或已断开）判为未饱和。
fn saturated(database: &DatabaseConnection) -> bool {
    #[cfg(any(
        feature = "storage-postgres",
        feature = "storage-mysql",
        feature = "storage-sqlite"
    ))]
    use sea_orm::DatabaseConnectionType as Pool;
    match &database.inner {
        #[cfg(feature = "storage-postgres")]
        Pool::SqlxPostgresPoolConnection(_) => full(database.get_postgres_connection_pool()),
        #[cfg(feature = "storage-mysql")]
        Pool::SqlxMySqlPoolConnection(_) => full(database.get_mysql_connection_pool()),
        #[cfg(feature = "storage-sqlite")]
        Pool::SqlxSqlitePoolConnection(_) => full(database.get_sqlite_connection_pool()),
        _ => false,
    }
}

#[cfg(any(
    feature = "storage-postgres",
    feature = "storage-mysql",
    feature = "storage-sqlite"
))]
fn full<DB: sea_orm::sqlx::Database>(pool: &sea_orm::sqlx::Pool<DB>) -> bool {
    pool.size() >= pool.options().get_max_connections() && pool.num_idle() == 0
}

#[cfg(all(test, feature = "storage-sqlite"))]
mod tests {
    use super::*;
    use kxed_core::audit::ActorIdKind;
    use sea_orm::{ConnectOptions, Database, TransactionTrait};
    use std::time::Duration;

    async fn single_connection_pool(directory: &tempfile::TempDir) -> DatabaseConnection {
        let path = directory.path().join("tasks.sqlite");
        let mut options = ConnectOptions::new(format!("sqlite://{}?mode=rwc", path.display()));
        options
            .max_connections(1)
            .min_connections(1)
            .acquire_timeout(Duration::from_secs(30))
            .sqlx_logging(false);
        Database::connect(options).await.unwrap()
    }

    /// 归还连接由 sqlx 的后台任务完成，读池统计前要等它回到空闲队列。
    async fn idle(database: &DatabaseConnection) {
        let pool = database.get_sqlite_connection_pool();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while pool.num_idle() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the connection returns to the pool");
    }

    #[tokio::test]
    async fn an_acquire_timeout_is_overloaded_only_while_every_connection_is_in_use() {
        let directory = tempfile::tempdir().unwrap();
        let database = single_connection_pool(&directory).await;
        let timeout = || DbErr::ConnectionAcquire(ConnAcquireErr::Timeout);
        idle(&database).await;
        assert_eq!(
            acquire_or_unavailable(&database, timeout()),
            TaskStoreError::Unavailable
        );
        let held = database.begin().await.unwrap();
        assert_eq!(
            acquire_or_unavailable(&database, timeout()),
            TaskStoreError::Overloaded
        );
        let other = DbErr::Custom("connection reset".into());
        assert_eq!(
            acquire_or_unavailable(&database, other),
            TaskStoreError::Unavailable
        );
        held.rollback().await.unwrap();
        idle(&database).await;
        assert_eq!(
            begin_timed_out(&database, "BEGIN"),
            TaskStoreError::Unavailable
        );
    }

    /// 自建池的 BEGIN 期限先于 sqlx 的 acquire 超时到期，池被占满时这条路径同样报过载。
    #[tokio::test]
    async fn a_begin_that_waits_out_its_limit_on_a_full_pool_is_overloaded() {
        let directory = tempfile::tempdir().unwrap();
        let database = single_connection_pool(&directory).await;
        SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
            .await
            .unwrap();
        let mut store = SqlTaskStore::new(database.clone(), "kxed", ActorIdKind::BigInt)
            .await
            .unwrap();
        let begin_limit = Duration::from_millis(100);
        store.begin_limit = Some(begin_limit);
        let held = database.begin().await.unwrap();
        let bound = kxed_core::testing::geometric_midpoint(begin_limit, Duration::from_secs(30));
        let begun = tokio::time::timeout(bound, store.begin_transaction()).await;
        assert!(matches!(begun, Ok(Err(TaskStoreError::Overloaded))));
        held.rollback().await.unwrap();
        store.begin_limit = None;
        store
            .begin_transaction()
            .await
            .unwrap()
            .rollback()
            .await
            .unwrap();
    }
}
