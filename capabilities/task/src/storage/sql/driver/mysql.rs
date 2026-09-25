use super::{Dialect, Driver, Index};
use crate::storage::sql::claim::{decode_all, window_keys, ClaimCandidate, WindowKey, WINDOW};
use crate::storage::sql::SqlTaskStore;
use crate::storage::TaskStoreError;
use crate::TaskFuture;
use sea_orm::sea_query::{Cond, LockBehavior, LockType, SelectStatement};
use sea_orm::{DatabaseTransaction, DbBackend, IsolationLevel, Statement};

const DIALECT: Dialect = Dialect {
    clock: "(SELECT CAST(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000 AS SIGNED))",
    integer: "SIGNED",
    binary: "LONGBLOB",
    graph_key: "VARBINARY(256)",
    table_options: " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin",
};

pub(in crate::storage::sql) struct MySql;

impl Driver for MySql {
    fn dialect(&self) -> &'static Dialect {
        &DIALECT
    }

    /// MySQL 默认 REPEATABLE READ 会沿用首次读取的快照，root 锁后的配额统计必须看到最新提交。
    fn claim_isolation(&self) -> Option<IsolationLevel> {
        Some(IsolationLevel::ReadCommitted)
    }

    /// 租约无法释放被暂停进程持有的行锁，必须由数据库终止空闲事务。
    fn session_limits(&self) -> Option<&'static str> {
        Some("SET SESSION wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5")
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

    /// ON DUPLICATE KEY UPDATE 在 FOUND_ROWS 下冲突也计为一行，计数不能证明写入的是本条记录。
    fn ignored_insert_counts(&self) -> bool {
        true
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

    fn catalog(&self, tables: &str, indexes: &str) -> String {
        format!(
            "SELECT CAST((SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' AND TABLE_NAME IN ({tables})) + (SELECT COUNT(DISTINCT INDEX_NAME) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ('kxed_task_records', 'kxed_cron_schedules') AND INDEX_NAME IN ({indexes})) AS SIGNED)"
        )
    }

    /// MySQL 的排序加锁会锁住 filesort 读到的全部行，只能按候选主键逐批加锁。
    fn candidates<'a>(
        &'a self,
        store: &'a SqlTaskStore,
        transaction: &'a DatabaseTransaction,
        eligible: Cond,
        keys: &'a [WindowKey],
        limit: usize,
    ) -> TaskFuture<'a, Result<Vec<ClaimCandidate>, TaskStoreError>> {
        Box::pin(async move {
            let mut locked = Vec::with_capacity(limit);
            let mut remaining = keys;
            for _ in 0..WINDOW {
                let wanted = (limit - locked.len()).min(remaining.len());
                if wanted == 0 {
                    break;
                }
                let (chunk, rest) = remaining.split_at(wanted);
                remaining = rest;
                let query = store
                    .select()
                    .cond_where(eligible.clone())
                    .cond_where(window_keys(chunk))
                    .lock_with_behavior(LockType::Update, LockBehavior::SkipLocked)
                    .to_owned();
                locked.extend(decode_all(transaction, &query).await?);
            }
            Ok(locked)
        })
    }
}
