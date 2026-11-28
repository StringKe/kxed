use super::{quoted, Dialect, Driver, UnboundedDdl};
use crate::task::storage::sql::claim::{decode_all, window_keys, ClaimCandidate, WindowKey};
use crate::task::storage::sql::{SqlTaskStore, TABLE};
use crate::task::storage::TaskStoreError;
use crate::task::TaskFuture;
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Cond, LockBehavior, LockType, Order, SelectStatement};
use sea_orm::{ConnectOptions, DatabaseTransaction, DbBackend, Statement};
use std::time::Duration;

const DIALECT: Dialect = Dialect {
    // clock_timestamp() 是 VOLATILE，直接比较会逐行求值且不能作为索引范围边界，到期与租约扫描会读完整个状态分区。
    clock: "(SELECT CAST(FLOOR(EXTRACT(EPOCH FROM clock_timestamp()) * 1000) AS BIGINT))",
    integer: "BIGINT",
    binary: "BYTEA",
    graph_key: "BYTEA",
    table_options: "",
    audit: SqlDialect::Postgres,
};

/// 自建连接池在连接建立时统一设置会话级语句超时、锁等待超时与空闲事务超时，覆盖事务内与事务外语句。
#[cfg_attr(not(feature = "task-postgres"), allow(dead_code))]
pub(in crate::task::storage::sql) const SESSION_LIMITS: &str = "SET statement_timeout = '5s'; SET lock_timeout = '5s'; SET idle_in_transaction_session_timeout = '5s'";

/// 简单查询协议下事务外语句的 `now()` 与 `statement_timestamp()` 相等；不相等说明存在被取消的 `BEGIN` 遗留事务，归还时直接关闭连接。
#[cfg_attr(not(feature = "task-postgres"), allow(unused_variables))]
pub(in crate::task::storage::sql) fn connect_options(
    options: &mut ConnectOptions,
    release: Duration,
) {
    // 回池探测已证明刚交还的连接可用，只对空闲过的连接在取出前再探活，热连接不为每次取出多付一次往返。
    options.test_before_acquire_if_idle_for(Duration::from_secs(1));
    #[cfg(feature = "task-postgres")]
    options.map_sqlx_postgres_pool_opts(move |pool| {
        pool.after_release(move |connection, meta| {
            let stale = super::read_only::predates_report(meta.age);
            Box::pin(super::release::bounded(release, async move {
                use sea_orm::sqlx::Row;
                if stale {
                    return Ok(false);
                }
                sea_orm::sqlx::raw_sql("SELECT now() = statement_timestamp()")
                    .fetch_one(connection)
                    .await?
                    .try_get::<bool, _>(0)
            }))
        })
        .after_connect(|connection, _| {
            Box::pin(async move {
                sea_orm::sqlx::raw_sql(SESSION_LIMITS)
                    .execute(connection)
                    .await
                    .map(drop)
            })
        })
    });
}

/// 与 `migration_lock` 是同一把锁的会话级写法，事务外的 `CONCURRENTLY` 补建持有它直到显式释放。
#[cfg_attr(not(feature = "task-postgres"), allow(dead_code))]
pub(in crate::task::storage::sql) const SESSION_MIGRATION_LOCK: &str =
    "SELECT pg_try_advisory_lock(1803052388, 1952543595)";
#[cfg_attr(not(feature = "task-postgres"), allow(dead_code))]
pub(in crate::task::storage::sql) const SESSION_MIGRATION_UNLOCK: &str =
    "SELECT pg_advisory_unlock(1803052388, 1952543595)";

pub(in crate::task::storage::sql) struct Postgres;

impl Driver for Postgres {
    fn dialect(&self) -> &'static Dialect {
        &DIALECT
    }

    /// 租约无法释放被暂停进程持有的行锁，必须由数据库终止空闲事务。
    fn session_limits(&self) -> Option<&'static str> {
        Some("SET LOCAL statement_timeout = '5s'; SET LOCAL lock_timeout = '5s'; SET LOCAL idle_in_transaction_session_timeout = '5s'")
    }

    fn unbounded_ddl(&self) -> Option<UnboundedDdl> {
        Some(UnboundedDdl {
            enter: "SET LOCAL statement_timeout = 0; SET LOCAL lock_timeout = 0",
            leave: None,
        })
    }

    /// 新 namespace 的过期统计会让连接选中只带 namespace 条件的唯一索引，每个 child 扫描整个 namespace。
    fn aggregates_child_stats(&self) -> bool {
        false
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        let mut query = query.clone();
        query.limit(limit);
        DbBackend::Postgres.build(&query)
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        format!(
            "SELECT COUNT(*) FROM pg_catalog.pg_class c WHERE pg_catalog.pg_table_is_visible(c.oid) AND ((c.relkind IN ('r', 'p') AND c.relname IN ({tables})) OR (c.relkind = 'i' AND c.relname IN ({indexes}) AND EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indexrelid = c.oid AND i.indisvalid AND i.indisready)))"
        )
    }

    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        let (tables, columns) = (quoted(tables), quoted(columns));
        format!(
            "SELECT c.relname::text AS table_name, a.attname::text AS column_name, pg_catalog.format_type(a.atttypid, a.atttypmod) AS column_type FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relkind IN ('r', 'p') AND a.attnum > 0 AND NOT a.attisdropped AND c.relname IN ({tables}) AND a.attname IN ({columns})"
        )
    }

    /// PostgreSQL 的 IF NOT EXISTS 不排除并发首次创建时的系统目录冲突。
    fn migration_lock(&self) -> Option<&'static str> {
        Some("SELECT pg_advisory_xact_lock(1803052388, 1952543595)")
    }

    #[cfg(feature = "task-postgres")]
    fn concurrent_indexes(&self) -> bool {
        true
    }

    /// PostgreSQL 的 `LIMIT` 位于 `LockRows` 之上，有序扫描可以跳过被持有的行继续取候选。
    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        Box::pin(async move {
            let query = store
                .select()
                .cond_where(eligible)
                .cond_where(window_keys(keys))
                .order_by((TABLE, "priority"), Order::Asc)
                .order_by((TABLE, "due_unix_ms"), Order::Asc)
                .order_by((TABLE, "id"), Order::Asc)
                .limit(limit as u64)
                .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)
                .to_owned();
            decode_all(transaction, &query, store).await
        })
    }
}
