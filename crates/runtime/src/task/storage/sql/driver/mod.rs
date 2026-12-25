use super::claim::{ClaimCandidate, WindowKey};
use super::group::GroupCommit;
use super::{SqlTaskStore, TaskStoreError};
use crate::task::TaskFuture;
use kxed_core::audit::SqlDialect;
use kxed_core::server_version::Server;
use sea_orm::sea_query::{Cond, LockBehavior, LockType, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, IsolationLevel,
    QueryResult, Statement,
};
use std::sync::Arc;
use tokio::sync::OwnedMutexGuard;

pub(in crate::task::storage::sql) mod mysql;
#[cfg(any(feature = "task-mysql", test))]
mod mysql_release;
pub(in crate::task::storage::sql) mod pgsql;
pub(in crate::task::storage::sql) mod read_only;
#[cfg(any(feature = "task-postgres", feature = "task-mysql"))]
mod release;
pub(in crate::task::storage::sql) mod sqlite;
pub(in crate::task::storage::sql) mod tidb;

/// 同一语义在各数据库中的写法。
pub(in crate::task::storage::sql) struct Dialect {
    /// 数据库时钟的毫秒值，写成无关联标量子查询，每条语句只求值一次。
    pub clock: &'static str,
    pub integer: &'static str,
    pub binary: &'static str,
    pub graph_key: &'static str,
    pub table_options: &'static str,
    /// 审计列的类型与时刻表达式；审计时刻是 SQL 时间类型，与毫秒 `clock` 分开。
    pub audit: SqlDialect,
}

/// `leave` 恢复会话级上限；为空时 `enter` 只作用于当前事务。
#[derive(Clone, Copy)]
pub(in crate::task::storage::sql) struct UnboundedDdl {
    pub enter: &'static str,
    pub leave: Option<&'static str>,
}

pub(in crate::task::storage::sql) struct Index {
    pub name: String,
    pub columns: &'static str,
    pub unique: bool,
    /// 部分索引只收录满足谓词的行，查询须带同一字面谓词才会选用；不支持部分索引的数据库建完整索引。
    pub only: Option<&'static str>,
    /// 不支持部分索引的数据库不建这个索引。
    pub partial_only: bool,
    /// MySQL / TiDB 索引级简体中文注释。
    pub comment: &'static str,
}

impl Index {
    pub fn new(name: String, columns: &'static str) -> Self {
        Self {
            name,
            columns,
            unique: false,
            only: None,
            partial_only: false,
            comment: "",
        }
    }
}

/// 领取、结算、图和 cron 的算法由各数据库共享；这里只列出必须按数据库区分的行为。
pub(in crate::task::storage::sql) trait Driver: Send + Sync {
    fn dialect(&self) -> &'static Dialect;

    /// 有行锁的数据库用 `FOR UPDATE` 互斥；没有行锁时由写事务串行化。
    fn row_locks(&self) -> bool {
        true
    }

    /// 领取、图写入与结算在取得行锁之后读取状态，这些事务用它开启。
    fn locked_read_isolation(&self) -> Option<IsolationLevel> {
        None
    }

    /// 一致性快照读事务的隔离级别；仅默认 READ COMMITTED 的 PostgreSQL 需要显式升至 REPEATABLE READ。
    fn snapshot_read_isolation(&self) -> Option<IsolationLevel> {
        None
    }

    /// 快照读事务能否声明 `READ ONLY`。
    fn read_only_transactions(&self) -> bool {
        true
    }

    /// 事务开始时执行的会话设置；`SqlTaskStore::connect` 已在建立连接时设置过的，事务开始时跳过。
    fn session_limits(&self) -> Option<&'static str> {
        None
    }

    /// 领取窗口各状态分段是否各自附带 `ORDER BY ... LIMIT`（PostgreSQL 与 MySQL 依赖该结构走索引有序扫描）。
    fn bounded_window_arms(&self) -> bool {
        true
    }

    /// `candidates` 是否用一条语句对整个窗口加锁；只有这样放大后续窗口才能一次越过被其他领取者锁住的队头。
    fn locks_whole_window(&self) -> bool {
        true
    }

    /// child 统计是否用一条按主键连接的聚合语句完成，省去把整图 child 读回进程并延长 root 锁。
    fn aggregates_child_stats(&self) -> bool {
        true
    }

    /// `query` 不能再带 LIMIT 或锁子句。
    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement;

    /// 按 `ORDER BY id LIMIT` 分页时优化器是否倾向走聚簇主键顺序扫描而非等值前缀更长的二级索引；为 `true` 时附加索引提示。
    fn prefers_ordered_primary_key(&self) -> bool {
        false
    }

    /// 接纳是否使用普通 `INSERT` 并凭唯一约束错误识别冲突（仅在撞键只回滚单条语句且不中止所在事务的后端启用）。
    fn inserts_plain(&self) -> bool {
        false
    }

    fn partial_indexes(&self) -> bool {
        true
    }

    /// 返回建表语句内联的索引片段和建表后单独执行的语句。
    fn indexes(&self, table: &str, indexes: &[Index]) -> (String, Vec<String>) {
        let statements = indexes
            .iter()
            .map(|index| create_index(table, index, false))
            .collect();
        (String::new(), statements)
    }

    /// 迁移取锁前解除等待上限：大表迁移与等待它的其他进程都会超过语句与锁等待上限，启动因此永远失败。
    fn unbounded_ddl(&self) -> Option<UnboundedDdl> {
        None
    }

    /// 按表名和（表名，索引名）对统计已存在的表与有效索引，列名为 `object_count`。
    fn catalog(&self, tables: &str, indexes: &str) -> String;

    /// 列出已存在表中指定列的 SQL，结果列为 `table_name`、`column_name` 与数据库报告的 `column_type`。
    fn columns(&self, tables: &[&str], columns: &[&str]) -> String;

    /// 并发首次建表前在同一事务中执行的互斥语句。
    fn migration_lock(&self) -> Option<&'static str> {
        None
    }

    fn group(&self) -> Option<&Arc<GroupCommit>> {
        None
    }

    fn release_group(&self) -> Option<&Arc<GroupCommit>> {
        self.group()
    }

    /// 对满足 `whole` 的候选行加 `FOR UPDATE` 并跳过其他事务持锁的行；`rows` 供不支持 `SKIP LOCKED` 的后端逐行尝试加锁。
    fn lock_skipping<'a>(
        &'a self,
        transaction: &'a DatabaseTransaction,
        base: SelectStatement,
        whole: Cond,
        _rows: Vec<Cond>,
    ) -> TaskFuture<'a, Result<Vec<QueryResult>, DbErr>> {
        Box::pin(async move {
            let query = base
                .to_owned()
                .cond_where(whole)
                .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)
                .to_owned();
            transaction.query_all(&query).await
        })
    }

    /// 在领取事务中按 `keys` 的顺序取回至多 `limit` 条可领取记录，已被其他事务持有的行不返回。
    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>>;
}

pub(in crate::task::storage::sql) fn create_index(
    table: &str,
    index: &Index,
    concurrent: bool,
) -> String {
    let concurrently = if concurrent { "CONCURRENTLY " } else { "" };
    let unique = if index.unique { "UNIQUE " } else { "" };
    let only = index
        .only
        .map(|predicate| format!(" WHERE {predicate}"))
        .unwrap_or_default();
    format!(
        "CREATE {unique}INDEX {concurrently}IF NOT EXISTS {} ON {table} ({}){only}",
        index.name, index.columns
    )
}

/// 仅用于已通过标识符校验的表名与框架常量列名。
pub(in crate::task::storage::sql) fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `max_connections` 是连接池容量，决定 group commit 的并发批次数。
pub(in crate::task::storage::sql) fn of(
    backend: DbBackend,
    max_connections: u32,
) -> Result<Arc<dyn Driver>, TaskStoreError> {
    match backend {
        DbBackend::Sqlite => Ok(Arc::new(sqlite::Sqlite::default())),
        DbBackend::Postgres => Ok(Arc::new(pgsql::Postgres)),
        DbBackend::MySql => Ok(Arc::new(mysql::MySql::new(max_connections))),
        _ => Err(TaskStoreError::UnsupportedBackend),
    }
}

/// TiDB 走 MySQL 协议，SeaORM 报告为 MySQL，只能从服务器版本区分。
pub(in crate::task::storage::sql) async fn detect(
    database: &DatabaseConnection,
    max_connections: u32,
) -> Result<Arc<dyn Driver>, TaskStoreError> {
    let backend = super::backend(database)?;
    if backend == DbBackend::Postgres {
        let row = database
            .query_one_raw(Statement::from_string(backend, "SHOW server_version_num"))
            .await
            .map_err(crate::task::storage::backend::unavailable)?;
        let number = row.and_then(|row| row.try_get::<String>("", "server_version_num").ok());
        server_floor(Server::Postgres, number.as_deref().unwrap_or_default())?;
    }
    if backend != DbBackend::MySql {
        return of(backend, max_connections);
    }
    let row = database
        .query_one_raw(Statement::from_string(
            backend,
            kxed_core::audit::MYSQL_VERSION_QUERY,
        ))
        .await
        .map_err(crate::task::storage::backend::unavailable)?
        .ok_or(TaskStoreError::UnsupportedBackend)?;
    let version: String = row
        .try_get("", "version")
        .map_err(|_| TaskStoreError::UnsupportedBackend)?;
    server_floor(Server::Mysql, &version)?;
    match SqlDialect::from_mysql_version(&version) {
        SqlDialect::TiDb => {
            tidb::check(database).await?;
            Ok(Arc::new(tidb::TiDb::new(max_connections)))
        }
        _ => of(backend, max_connections),
    }
}

/// 只拒绝确认低于下限的版本；版本串认不出来时放行，版本写进 error 日志，错误文本不带它。
fn server_floor(server: Server, raw: &str) -> Result<(), TaskStoreError> {
    server.ensure(raw).map_err(|message| {
        tracing::error!(%message, "task storage server version is below the supported floor");
        TaskStoreError::BackendMisconfigured("the database server is older than the supported floor: PostgreSQL 14, MySQL 8.0 or TiDB 8.1 (the error log names the version)")
    })
}

/// 应用传入的连接池也按它自己的容量计算；只有 MySQL 用到这个值。
pub(in crate::task::storage::sql) fn pool_size(database: &DatabaseConnection) -> u32 {
    #[cfg(feature = "task-mysql")]
    if let sea_orm::DatabaseConnectionType::SqlxMySqlPoolConnection(_) = database.inner {
        return database
            .get_mysql_connection_pool()
            .options()
            .get_max_connections();
    }
    let _ = database;
    1
}

impl SqlTaskStore {
    /// 没有行锁的数据库在进程内按 FIFO 排队后再向数据库要写锁。
    pub(in crate::task::storage::sql) async fn serial_writer(&self) -> Option<OwnedMutexGuard<()>> {
        match self.driver.group() {
            Some(group) => group.serial_writer().await,
            None => None,
        }
    }
}

#[cfg(test)]
mod floor_tests {
    use super::{Server, TaskStoreError, server_floor};

    #[test]
    fn a_version_below_the_floor_is_refused_and_an_unrecognized_one_passes() {
        for (server, raw) in [
            (Server::Postgres, "130021"),
            (Server::Mysql, "5.7.44"),
            (Server::Mysql, "8.0.11-TiDB-v7.5.5"),
        ] {
            let refused = server_floor(server, raw);
            assert!(
                matches!(refused, Err(TaskStoreError::BackendMisconfigured(_))),
                "{raw}: {refused:?}"
            );
        }
        for (server, raw) in [
            (Server::Postgres, "180006"),
            (Server::Mysql, "8.4.11"),
            (Server::Mysql, "8.0.11-TiDB-v8.5.8"),
            (Server::Mysql, "10.11.6-MariaDB"),
            (Server::Mysql, "8.0.mysql_aurora.3.04.0"),
            (Server::Postgres, ""),
        ] {
            assert!(server_floor(server, raw).is_ok(), "{raw}");
        }
    }
}
