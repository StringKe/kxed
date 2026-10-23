use super::claim::{ClaimCandidate, WindowKey};
use super::group::GroupCommit;
use super::{SqlTaskStore, TaskStoreError};
use crate::TaskFuture;
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Cond, LockBehavior, LockType, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, IsolationLevel,
    QueryResult, Statement,
};
use std::sync::Arc;
use tokio::sync::OwnedMutexGuard;

pub(in crate::storage::sql) mod mysql;
pub(in crate::storage::sql) mod pgsql;
pub(in crate::storage::sql) mod read_only;
#[cfg(any(feature = "storage-postgres", feature = "storage-mysql"))]
mod release;
pub(in crate::storage::sql) mod sqlite;
mod tidb;

/// 同一语义在各数据库中的写法。
pub(in crate::storage::sql) struct Dialect {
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
pub(in crate::storage::sql) struct UnboundedDdl {
    pub enter: &'static str,
    pub leave: Option<&'static str>,
}

pub(in crate::storage::sql) struct Index {
    pub name: &'static str,
    pub columns: &'static str,
    pub unique: bool,
    /// 部分索引只收录满足谓词的行，查询须带同一字面谓词才会选用；不支持部分索引的数据库建完整索引。
    pub only: Option<&'static str>,
    /// 不支持部分索引的数据库不建这个索引。
    pub partial_only: bool,
}

impl Index {
    pub const fn new(name: &'static str, columns: &'static str) -> Self {
        Self {
            name,
            columns,
            unique: false,
            only: None,
            partial_only: false,
        }
    }
}

/// 领取、结算、图和 cron 的算法由各数据库共享；这里只列出必须按数据库区分的行为。
pub(in crate::storage::sql) trait Driver: Send + Sync {
    fn dialect(&self) -> &'static Dialect;

    /// 有行锁的数据库用 `FOR UPDATE` 互斥；没有行锁时由写事务串行化。
    fn row_locks(&self) -> bool {
        true
    }

    /// 领取、图写入与结算在取得行锁之后读取状态，这些事务用它开启。
    fn locked_read_isolation(&self) -> Option<IsolationLevel> {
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

    /// 领取窗口的每个状态分段是否各自带 `ORDER BY ... LIMIT`；PostgreSQL 与 MySQL 只有这样才走索引有序扫描，
    /// 否则会读完整个状态分区再排序。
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

    /// 按 `ORDER BY id LIMIT` 读一页时，优化器是否会改走能保持顺序的聚簇主键、逐行过滤，而不用等值前缀更长的二级索引；
    /// 是的话这类查询要带注释形式的索引提示，索引不存在时提示只产生警告。
    fn prefers_ordered_primary_key(&self) -> bool {
        false
    }

    /// 接纳是否用不带冲突子句的 INSERT，按唯一约束错误判定冲突：`ON CONFLICT DO NOTHING` 冲突时受影响行数仍可能为 1，
    /// 且撞键只撤销这一条语句、不中止所在事务时才能这样写。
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
            .map(|index| self.add_index(table, index))
            .collect();
        (String::new(), statements)
    }

    /// 在已存在的表上补建一个索引；调用方已从目录确认它缺失。
    fn add_index(&self, table: &str, index: &Index) -> String {
        create_index(table, index, false)
    }

    /// 已有表上的补建是否在迁移事务外用 `CREATE INDEX CONCURRENTLY` 执行。
    #[cfg(feature = "storage-postgres")]
    fn concurrent_indexes(&self) -> bool {
        false
    }

    /// 迁移取锁前解除等待上限：大表补建索引与等待它的其他进程都会超过语句与锁等待上限，启动因此永远失败。
    fn unbounded_ddl(&self) -> Option<UnboundedDdl> {
        None
    }

    /// 统计已存在的表与有效索引个数的 SQL，列名为 `object_count`。
    fn catalog(&self, tables: &str, indexes: &str) -> String;

    /// 列出已存在表中指定列的 SQL，结果列为 `table_name`、`column_name` 与数据库报告的 `column_type`。
    fn columns(&self, tables: &[&str], columns: &[&str]) -> String;

    /// 并发首次建表前在同一事务中执行的互斥语句。
    fn migration_lock(&self) -> Option<&'static str> {
        None
    }

    /// 补建列或索引时的「同名对象已存在」错误；没有迁移锁时它可能来自另一进程尚未在目录可见的同名 DDL。
    fn duplicate_object(&self, _error: &sea_orm::DbErr) -> bool {
        false
    }

    fn group(&self) -> Option<&Arc<GroupCommit>> {
        None
    }

    /// 对 `base` 加 `whole` 条件的行取 `FOR UPDATE` 并读回，已被其他事务持有的行不返回；
    /// `rows` 逐行覆盖 `whole`，供不支持 `SKIP LOCKED` 的数据库逐行加锁。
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

pub(in crate::storage::sql) fn create_index(
    table: &str,
    index: &Index,
    concurrently: bool,
) -> String {
    let unique = if index.unique { "UNIQUE " } else { "" };
    let concurrently = if concurrently { "CONCURRENTLY " } else { "" };
    let only = index
        .only
        .map(|predicate| format!(" WHERE {predicate}"))
        .unwrap_or_default();
    format!(
        "CREATE {unique}INDEX {concurrently}IF NOT EXISTS {} ON {table} ({}){only}",
        index.name, index.columns
    )
}

/// 只用于框架常量名，调用方不传入外部输入。
fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `max_connections` 是连接池容量，决定 group commit 的并发批次数。
pub(in crate::storage::sql) fn of(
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
pub(in crate::storage::sql) async fn detect(
    database: &DatabaseConnection,
    max_connections: u32,
) -> Result<Arc<dyn Driver>, TaskStoreError> {
    let backend = super::backend(database)?;
    if backend != DbBackend::MySql {
        return of(backend, max_connections);
    }
    let row = database
        .query_one_raw(Statement::from_string(
            backend,
            kxed_core::audit::MYSQL_VERSION_QUERY,
        ))
        .await
        .map_err(crate::storage::backend::unavailable)?
        .ok_or(TaskStoreError::UnsupportedBackend)?;
    let version: String = row
        .try_get("", "version")
        .map_err(|_| TaskStoreError::UnsupportedBackend)?;
    match SqlDialect::from_mysql_version(&version) {
        SqlDialect::TiDb => {
            tidb::check(database).await?;
            Ok(Arc::new(tidb::TiDb))
        }
        _ => of(backend, max_connections),
    }
}

/// 应用传入的连接池也按它自己的容量计算；只有 MySQL 用到这个值。
pub(in crate::storage::sql) fn pool_size(database: &DatabaseConnection) -> u32 {
    #[cfg(feature = "storage-mysql")]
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
    pub(in crate::storage::sql) async fn serial_writer(&self) -> Option<OwnedMutexGuard<()>> {
        match self.driver.group() {
            Some(group) => group.serial_writer().await,
            None => None,
        }
    }
}
