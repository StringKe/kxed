use super::{quoted, Dialect, Driver, Index, UnboundedDdl};
use crate::task::storage::sql::claim::{
    decode_rows, window_keys, ClaimCandidate, WindowKey, WINDOW,
};
use crate::task::storage::sql::group::{GroupCommit, GroupMode};
use crate::task::storage::sql::{SqlTaskStore, TABLE};
use crate::task::storage::TaskStoreError;
use crate::task::TaskFuture;
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Cond, Query, SelectStatement};
use sea_orm::{
    ConnectOptions, ConnectionTrait, DatabaseTransaction, DbBackend, IsolationLevel, Statement,
};
use std::sync::Arc;
use std::time::Duration;

/// `lock_wait_timeout` 管元数据锁：并发 DDL 期间行锁上限不生效，语句会一直排在 MDL 之后。
const SESSION_LIMITS: &str = "SET SESSION wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5, SESSION lock_wait_timeout = 5";

/// 迁移的 DDL 语句都在同一条连接上执行，结束后恢复上限，连接才能回池给普通语句用。
const UNBOUNDED_DDL: UnboundedDdl = UnboundedDdl {
    enter: "SET SESSION lock_wait_timeout = 31536000",
    leave: Some(SESSION_LIMITS),
};

/// 1060 是重复列名，1061 是重复索引名；TiDB 在另一会话的同名作业仍在后台推进时就报它们。
#[cfg_attr(not(feature = "task-mysql"), allow(unused_variables))]
pub(super) fn duplicate_object(error: &sea_orm::DbErr) -> bool {
    #[cfg(feature = "task-mysql")]
    if let sea_orm::DbErr::Exec(sea_orm::RuntimeErr::SqlxError(error))
    | sea_orm::DbErr::Query(sea_orm::RuntimeErr::SqlxError(error)) = error
    {
        return error
            .as_database_error()
            .and_then(|error| error.try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>())
            .is_some_and(|error| matches!(error.number(), 1060 | 1061));
    }
    false
}

/// 自建连接池在连接建立时一次性设置会话级超时上限，并仅对空闲满 1 秒的连接执行取用前探活；归还连接时经 `release_mysql` 回滚残留事务并校验回包序号。
#[cfg_attr(not(feature = "task-mysql"), allow(unused_variables))]
pub(in crate::task::storage::sql) fn connect_options(
    options: &mut ConnectOptions,
    release: Duration,
) {
    options.test_before_acquire_if_idle_for(Duration::from_secs(1));
    #[cfg(feature = "task-mysql")]
    options.map_sqlx_mysql_pool_opts(move |pool| {
        pool.after_release(move |connection, meta| {
            let stale = super::read_only::predates_report(meta.age);
            Box::pin(super::release::bounded(release, async move {
                if stale {
                    return Ok(false);
                }
                release_mysql(connection).await.map(|()| true)
            }))
        })
        .after_connect(|connection, _| {
            Box::pin(async move {
                let version: String =
                    sea_orm::sqlx::query_scalar(kxed_core::audit::MYSQL_VERSION_QUERY)
                        .fetch_one(&mut *connection)
                        .await?;
                let limits = match SqlDialect::from_mysql_version(&version) {
                    SqlDialect::TiDb => super::tidb::SESSION_LIMITS,
                    _ => SESSION_LIMITS,
                };
                sea_orm::sqlx::raw_sql(limits)
                    .execute(connection)
                    .await
                    .map(drop)
            })
        })
    });
}

/// 执行 `ROLLBACK` 清理被取消的 `BEGIN` 遗留的未计数事务，并通过递增序号查询校验连接回包未因预处理或探活取消而错位。
#[cfg(feature = "task-mysql")]
async fn release_mysql(
    connection: &mut sea_orm::sqlx::MySqlConnection,
) -> Result<(), sea_orm::SqlxError> {
    use sea_orm::sqlx::Row;
    use std::sync::atomic::{AtomicI64, Ordering};
    static SEQUENCE: AtomicI64 = AtomicI64::new(1);
    sea_orm::sqlx::raw_sql("ROLLBACK")
        .execute(&mut *connection)
        .await?;
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let check = format!("SELECT CAST({sequence} AS SIGNED)");
    let row = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(check))
        .fetch_one(connection)
        .await?;
    if row.try_get::<i64, _>(0)? != sequence {
        return Err(sea_orm::SqlxError::Protocol(
            "connection replies are out of sync".to_owned(),
        ));
    }
    Ok(())
}

pub(super) const DIALECT: Dialect = Dialect {
    clock: "(SELECT CAST(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000 AS SIGNED))",
    integer: "SIGNED",
    binary: "LONGBLOB",
    graph_key: "VARBINARY(256)",
    table_options: " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin",
    audit: SqlDialect::MySql,
};

pub(in crate::task::storage::sql) struct MySql {
    group: Option<Arc<GroupCommit>>,
}

impl MySql {
    /// TiDB 复用 MySQL 的方言与加锁写法，不带 group commit。
    pub(super) const PLAIN: MySql = MySql { group: None };

    /// 默认 `innodb_flush_log_at_trx_commit=1` 下每次提交一次 redo fsync，接纳、检查点与结算合批后每批只付一次。
    pub(super) fn new(max_connections: u32) -> Self {
        let mode = GroupMode::server(max_connections);
        Self {
            group: Some(Arc::new(GroupCommit::new(mode))),
        }
    }
}

impl Driver for MySql {
    fn dialect(&self) -> &'static Dialect {
        &DIALECT
    }

    fn group(&self) -> Option<&Arc<GroupCommit>> {
        self.group.as_ref()
    }

    /// MySQL 默认 REPEATABLE READ 会沿用首次读取的快照（TiDB 是事务开始时的快照），加锁之后的读必须看到最新提交。
    fn locked_read_isolation(&self) -> Option<IsolationLevel> {
        Some(IsolationLevel::ReadCommitted)
    }

    /// 租约无法释放被暂停进程持有的行锁，必须由数据库终止空闲事务。
    fn session_limits(&self) -> Option<&'static str> {
        Some(SESSION_LIMITS)
    }

    fn unbounded_ddl(&self) -> Option<UnboundedDdl> {
        Some(UNBOUNDED_DDL)
    }

    fn duplicate_object(&self, error: &sea_orm::DbErr) -> bool {
        duplicate_object(error)
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        let mut query = query.clone();
        query.limit(limit);
        DbBackend::MySql.build(&query)
    }

    /// 每页至多逐批加锁 `WINDOW` 轮，窗口放大后下一页会越过从未尝试加锁的键。
    fn locks_whole_window(&self) -> bool {
        false
    }

    /// `ON DUPLICATE KEY UPDATE` 在 `FOUND_ROWS` 模式下冲突仍计受影响行数为 1，因此改用普通 `INSERT`（InnoDB 与 TiDB 悲观事务撞键仅回滚当前语句）。
    fn inserts_plain(&self) -> bool {
        true
    }

    fn partial_indexes(&self) -> bool {
        false
    }

    /// MySQL 没有 CREATE INDEX IF NOT EXISTS，索引随建表声明。
    fn indexes(&self, _table: &str, indexes: &[Index]) -> (String, Vec<String>) {
        let inline = indexes
            .iter()
            .map(|index| {
                let unique = if index.unique { "UNIQUE " } else { "" };
                format!(", {unique}INDEX {} ({})", index.name, index.columns)
            })
            .collect::<String>();
        (inline, Vec::new())
    }

    fn add_index(&self, table: &str, index: &Index) -> String {
        let unique = if index.unique { "UNIQUE " } else { "" };
        format!(
            "CREATE {unique}INDEX {} ON {table} ({})",
            index.name, index.columns
        )
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        format!(
            "SELECT CAST((SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' AND TABLE_NAME IN ({tables})) + (SELECT COUNT(DISTINCT INDEX_NAME) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ('kxed_task_records', 'kxed_cron_schedules') AND INDEX_NAME IN ({indexes})) AS SIGNED)"
        )
    }

    /// 由 `DATA_TYPE` 拼接字符长度或时间精度构造规范列类型名，消除不同版本 `COLUMN_TYPE` 整数显示宽度的差异。
    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        let (tables, columns) = (quoted(tables), quoted(columns));
        format!(
            "SELECT CAST(TABLE_NAME AS CHAR) AS table_name, CAST(COLUMN_NAME AS CHAR) AS column_name, CAST(CASE WHEN DATETIME_PRECISION IS NOT NULL THEN CONCAT(DATA_TYPE, '(', DATETIME_PRECISION, ')') WHEN CHARACTER_MAXIMUM_LENGTH IS NOT NULL THEN CONCAT(DATA_TYPE, '(', CHARACTER_MAXIMUM_LENGTH, ')') ELSE DATA_TYPE END AS CHAR) AS column_type FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ({tables}) AND COLUMN_NAME IN ({columns})"
        )
    }

    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        Box::pin(lock_by_keys(
            self,
            store,
            transaction,
            eligible,
            keys,
            limit,
        ))
    }
}

/// MySQL 的排序加锁会锁住 filesort 读到的全部行，只能按候选主键逐批加锁。
pub(super) async fn lock_by_keys(
    driver: &dyn Driver,
    store: &SqlTaskStore,
    transaction: &DatabaseTransaction,
    eligible: Cond,
    keys: &[WindowKey],
    limit: usize,
) -> Result<Vec<ClaimCandidate>, TaskStoreError> {
    let mut locked = Vec::with_capacity(limit);
    let mut remaining = keys;
    for _ in 0..WINDOW {
        let wanted = (limit - locked.len()).min(remaining.len());
        if wanted == 0 {
            break;
        }
        let (chunk, rest) = remaining.split_at(wanted);
        remaining = rest;
        let chunk = still_claimable(store, transaction, &eligible, chunk).await?;
        if chunk.is_empty() {
            continue;
        }
        let chunk = chunk.as_slice();
        let base = store.select().cond_where(eligible.clone()).to_owned();
        let rows = chunk
            .iter()
            .map(|key| window_keys(std::slice::from_ref(key)))
            .collect();
        let found = driver
            .lock_skipping(transaction, base, window_keys(chunk), rows)
            .await;
        locked.extend(decode_rows(found, store)?);
    }
    Ok(locked)
}

/// `READ COMMITTED` 下 `FOR UPDATE` 命中已不满足领取条件的行仍会持锁至事务提交，因此加锁前先无锁复核仅保留仍可领取的主键。
async fn still_claimable(
    store: &SqlTaskStore,
    transaction: &DatabaseTransaction,
    eligible: &Cond,
    chunk: &[WindowKey],
) -> Result<Vec<WindowKey>, TaskStoreError> {
    let query = Query::select()
        .column((TABLE, "id"))
        .from(TABLE)
        .cond_where(store.scope())
        .cond_where(eligible.clone())
        .cond_where(window_keys(chunk))
        .to_owned();
    let rows = transaction
        .query_all(&query)
        .await
        .map_err(|error| store.acquire_or_unavailable(error))?;
    let ids = rows
        .iter()
        .map(|row| row.try_get::<String>("", "id"))
        .collect::<Result<std::collections::HashSet<_>, _>>()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    Ok(chunk
        .iter()
        .filter(|key| ids.contains(&key.id))
        .cloned()
        .collect())
}
