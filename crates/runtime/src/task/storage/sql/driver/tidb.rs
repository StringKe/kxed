use super::mysql::{MySql, lock_by_keys};
use super::{Dialect, Driver, Index};
use crate::task::TaskFuture;
use crate::task::storage::TaskStoreError;
use crate::task::storage::sql::SqlTaskStore;
use crate::task::storage::sql::claim::{ClaimCandidate, WindowKey};
use crate::task::storage::sql::group::{GroupCommit, GroupMode};
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Cond, LockBehavior, LockType, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, QueryResult,
    Statement,
};
use std::sync::Arc;

/// `wait_timeout` 只断开事务外的空闲连接，事务内空闲由 `tidb_idle_transaction_timeout` 终止。
pub(super) const SESSION_LIMITS: &str = "SET SESSION wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5, SESSION tidb_idle_transaction_timeout = 5";

const PESSIMISTIC_RULE: &str = "TiDB must run with tidb_txn_mode = 'pessimistic'";

const DIALECT: Dialect = Dialect {
    audit: SqlDialect::TiDb,
    ..super::mysql::DIALECT
};

/// TiDB 的 `SKIP LOCKED` 不跳过被持有的行而是等待，领取改用 `NOWAIT`：整批加锁失败后逐行重试并跳过失败的行。
pub(in crate::task::storage::sql) struct TiDb {
    releases: Arc<GroupCommit>,
}

impl TiDb {
    pub(in crate::task::storage::sql) fn new(max_connections: u32) -> Self {
        Self {
            releases: Arc::new(GroupCommit::new(GroupMode::server(max_connections))),
        }
    }
}

/// 乐观事务模式下 `FOR UPDATE` 不在读取时加锁，领取互斥不成立，连接时拒绝。
pub(super) async fn check(database: &DatabaseConnection) -> Result<(), TaskStoreError> {
    let row = database
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT CAST(@@tidb_txn_mode AS CHAR) AS mode",
        ))
        .await
        .map_err(crate::task::storage::backend::unavailable)?
        .ok_or(TaskStoreError::UnsupportedBackend)?;
    match row.try_get::<String>("", "mode") {
        Ok(mode) if mode == "pessimistic" => Ok(()),
        _ => Err(TaskStoreError::InvalidConfig(PESSIMISTIC_RULE)),
    }
}

/// 3572：`NOWAIT` 遇到其他事务持有的锁；TiDB 只回滚这一条语句，事务与已取得的锁保留。
fn lock_busy(error: &DbErr) -> bool {
    #[cfg(feature = "task-mysql")]
    if let DbErr::Query(sea_orm::RuntimeErr::SqlxError(error))
    | DbErr::Exec(sea_orm::RuntimeErr::SqlxError(error)) = error
    {
        return error
            .as_database_error()
            .and_then(|error| error.try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>())
            .is_some_and(|error| error.number() == 3572);
    }
    let _ = error;
    false
}

fn nowait(base: &SelectStatement, condition: Cond) -> SelectStatement {
    base.clone()
        .cond_where(condition)
        .lock_with_behavior(LockType::Update, LockBehavior::Nowait)
        .to_owned()
}

impl Driver for TiDb {
    fn release_group(&self) -> Option<&Arc<GroupCommit>> {
        Some(&self.releases)
    }

    fn dialect(&self) -> &'static Dialect {
        &DIALECT
    }

    /// TiDB 拒绝 `SET TRANSACTION READ ONLY`；REPEATABLE READ 已是只读一致快照。
    fn read_only_transactions(&self) -> bool {
        false
    }

    /// 聚簇主键 `(id, namespace)` 能保持 `ORDER BY id` 的顺序，`after` 之后的一页会被估成主键范围扫描加过滤。
    fn prefers_ordered_primary_key(&self) -> bool {
        true
    }

    fn session_limits(&self) -> Option<&'static str> {
        Some(SESSION_LIMITS)
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        MySql::PLAIN.limited(query, limit)
    }

    fn locks_whole_window(&self) -> bool {
        MySql::PLAIN.locks_whole_window()
    }

    fn inserts_plain(&self) -> bool {
        MySql::PLAIN.inserts_plain()
    }

    fn partial_indexes(&self) -> bool {
        MySql::PLAIN.partial_indexes()
    }

    fn indexes(&self, table: &str, indexes: &[Index]) -> (String, Vec<String>) {
        MySql::PLAIN.indexes(table, indexes)
    }

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        MySql::PLAIN.catalog(tables, indexes)
    }

    fn columns(&self, tables: &[&str], columns: &[&str]) -> String {
        MySql::PLAIN.columns(tables, columns)
    }

    fn lock_skipping<'a>(
        &'a self,
        transaction: &'a DatabaseTransaction,
        base: SelectStatement,
        whole: Cond,
        rows: Vec<Cond>,
    ) -> TaskFuture<'a, Result<Vec<QueryResult>, DbErr>> {
        Box::pin(async move {
            match transaction.query_all(&nowait(&base, whole)).await {
                Err(error) if lock_busy(&error) => {}
                other => return other,
            }
            let mut locked = Vec::new();
            for row in rows {
                match transaction.query_all(&nowait(&base, row)).await {
                    Ok(found) => locked.extend(found),
                    Err(error) if lock_busy(&error) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(locked)
        })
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

#[cfg(test)]
mod tests {
    use super::super::Driver;
    use super::super::mysql::MySql;
    use super::super::pgsql::Postgres;
    use sea_orm::IsolationLevel;

    #[test]
    fn mysql_and_tidb_drivers_never_set_transaction_isolation_level() {
        assert_eq!(MySql::PLAIN.locked_read_isolation(), None);
        assert_eq!(MySql::PLAIN.snapshot_read_isolation(), None);
        let tidb = super::TiDb::new(4);
        assert_eq!(tidb.locked_read_isolation(), None);
        assert_eq!(tidb.snapshot_read_isolation(), None);
        assert!(!tidb.read_only_transactions());
        assert_eq!(
            Postgres.snapshot_read_isolation(),
            Some(IsolationLevel::RepeatableRead)
        );
    }
}
