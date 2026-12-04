use super::{quoted, Dialect, Driver};
use crate::task::storage::sql::claim::{decode_rows, ClaimCandidate, WindowKey};
use crate::task::storage::sql::group::{GroupCommit, GroupMode};
use crate::task::storage::sql::{SqlTaskStore, TaskStoreError, TABLE};
use crate::task::TaskFuture;
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, SelectStatement};
use sea_orm::{ConnectOptions, ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, Statement};
use std::sync::Arc;

const DIALECT: Dialect = Dialect {
    clock: "(SELECT CAST(unixepoch('subsec') * 1000 AS INTEGER))",
    integer: "BIGINT",
    binary: "BLOB",
    graph_key: "BLOB",
    table_options: "",
    audit: SqlDialect::Sqlite,
};

pub(in crate::task::storage::sql) struct Sqlite {
    group: Arc<GroupCommit>,
}

/// SQLite 同一时刻只有一个写者，领取也并入同一写事务。
impl Default for Sqlite {
    fn default() -> Self {
        Self {
            group: Arc::new(GroupCommit::new(GroupMode::Serial)),
        }
    }
}

impl Driver for Sqlite {
    fn dialect(&self) -> &'static Dialect {
        &DIALECT
    }

    fn row_locks(&self) -> bool {
        false
    }

    /// SQLite 按顶层 ORDER BY 把各分段编成有序协程归并，读满 LIMIT 即停。
    fn bounded_window_arms(&self) -> bool {
        false
    }

    /// SQLite 把绑定的 LIMIT 视为可能改变计划的参数，每次重新绑定都会让预编译语句失效并在执行时重新编译；上限写成字面量后缓存的语句才能复用。
    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        let mut statement = DbBackend::Sqlite.build(query);
        statement.sql.push_str(&format!(" LIMIT {limit}"));
        statement
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        format!("SELECT COUNT(*) FROM sqlite_schema WHERE (type = 'table' AND name IN ({tables})) OR (type = 'index' AND name IN ({indexes}))")
    }

    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        let columns = quoted(columns);
        tables
            .iter()
            .map(|table| format!("SELECT '{table}' AS table_name, name AS column_name, type AS column_type FROM pragma_table_info('{table}') WHERE name IN ({columns})"))
            .collect::<Vec<_>>()
            .join(" UNION ALL ")
    }

    fn group(&self) -> Option<&Arc<GroupCommit>> {
        Some(&self.group)
    }

    /// SQLite 无行锁，领取并入 group commit 的 `IMMEDIATE` 写事务内读取候选并写入租约。
    /// 窗口键已在同一写事务内按可领取条件筛出，此处仅按主键取回整行，避免附带状态与时间谓词导致优化器改走状态索引扫描全量积压。
    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        _eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        Box::pin(async move {
            let query = store
                .select()
                .and_where(Expr::col((TABLE, "id")).is_in(keys.iter().map(|key| key.id.clone())))
                .order_by((TABLE, "priority"), Order::Asc)
                .order_by((TABLE, "due_unix_ms"), Order::Asc)
                .order_by((TABLE, "id"), Order::Asc)
                .to_owned();
            decode_rows(
                transaction
                    .query_all_raw(store.limited(&query, limit as u64))
                    .await,
                store,
            )
        })
    }
}

/// SQLite 连接对应进程内 worker 线程，禁用取用前探活以省去线程往返，并将 `busy_timeout` 与连接获取超时对齐。
#[cfg(feature = "task-sqlite")]
pub(in crate::task::storage::sql) fn connect_options(
    options: &mut ConnectOptions,
    busy_timeout: std::time::Duration,
) {
    options.test_before_acquire(false);
    options.map_sqlx_sqlite_opts(move |options| {
        options
            .journal_mode(sea_orm::sqlx::sqlite::SqliteJournalMode::Wal)
            .synchronous(sea_orm::sqlx::sqlite::SqliteSynchronous::Full)
            .busy_timeout(busy_timeout)
    });
}

#[cfg(not(feature = "task-sqlite"))]
pub(in crate::task::storage::sql) fn connect_options(
    _: &mut ConnectOptions,
    _: std::time::Duration,
) {
}

/// 共享内存库在最后一条连接关闭时即被销毁；在连接池外额外持有一条保活连接，使内存库生命周期与 `SqlTaskStore` 一致。
#[cfg(feature = "task-sqlite")]
pub(in crate::task::storage::sql) type Keepalive = sea_orm::sqlx::SqliteConnection;
#[cfg(not(feature = "task-sqlite"))]
pub(in crate::task::storage::sql) type Keepalive = std::convert::Infallible;

/// 与 sqlx 解析规则一致：库名为 `:memory:` / `file::memory:` 或带 `mode=memory` 参数。
pub(in crate::task::storage::sql) fn is_memory(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("sqlite:") else {
        return false;
    };
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (database, params) = rest.split_once('?').unwrap_or((rest, ""));
    database == ":memory:"
        || database == "file::memory:"
        || params.split('&').any(|pair| pair == "mode=memory")
}

/// 用池自己的连接参数打开，连到同一个共享缓存内存库。
#[cfg(feature = "task-sqlite")]
pub(in crate::task::storage::sql) async fn hold(
    database: &sea_orm::DatabaseConnection,
) -> Result<Keepalive, TaskStoreError> {
    use sea_orm::sqlx::Connection;
    let options = database.get_sqlite_connection_pool().connect_options();
    Keepalive::connect_with(&options)
        .await
        .map_err(crate::task::storage::backend::unavailable)
}

#[cfg(not(feature = "task-sqlite"))]
pub(in crate::task::storage::sql) async fn hold(
    _: &sea_orm::DatabaseConnection,
) -> Result<Keepalive, TaskStoreError> {
    Err(TaskStoreError::UnsupportedBackend)
}

#[cfg(not(feature = "task-sqlite"))]
pub(in crate::task::storage::sql) fn busy(_: &DbErr) -> bool {
    false
}

#[cfg(feature = "task-sqlite")]
pub(in crate::task::storage::sql) fn busy(error: &DbErr) -> bool {
    match error {
        DbErr::Conn(sea_orm::RuntimeErr::SqlxError(error)) => error
            .as_database_error()
            .and_then(|error| error.code())
            .and_then(|code| code.parse::<u32>().ok())
            .is_some_and(|code| matches!(code & 0xff, 5 | 6)),
        _ => false,
    }
}
