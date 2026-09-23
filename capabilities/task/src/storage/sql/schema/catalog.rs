use crate::storage::TaskStoreError;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, DbBackend};

const TABLES: &str = "'kxed_task_records', 'kxed_cron_schedules', 'kxed_cron_occurrences', 'kxed_task_graphs', 'kxed_task_graph_children'";
const INDEXES: &str =
    "'kxed_task_due', 'kxed_task_lease', 'kxed_task_expiry', 'kxed_cron_due', 'kxed_cron_expiry'";

pub(super) async fn complete(database: &impl ConnectionTrait) -> Result<bool, TaskStoreError> {
    // 已有 schema 上的 CREATE INDEX IF NOT EXISTS 仍会锁表，扩容时必须避开 DDL。
    let count = match database.get_database_backend() {
        DbBackend::Postgres => format!(
            "SELECT COUNT(*) FROM pg_catalog.pg_class c WHERE pg_catalog.pg_table_is_visible(c.oid) AND ((c.relkind IN ('r', 'p') AND c.relname IN ({TABLES})) OR (c.relkind = 'i' AND c.relname IN ({INDEXES}) AND EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indexrelid = c.oid AND i.indisvalid AND i.indisready)))"
        ),
        DbBackend::Sqlite => format!(
            "SELECT COUNT(*) FROM sqlite_schema WHERE (type = 'table' AND name IN ({TABLES})) OR (type = 'index' AND name IN ({INDEXES}))"
        ),
        DbBackend::MySql => format!(
            "SELECT CAST((SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' AND TABLE_NAME IN ({TABLES})) + (SELECT COUNT(DISTINCT INDEX_NAME) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ('kxed_task_records', 'kxed_cron_schedules') AND INDEX_NAME IN ({INDEXES})) AS SIGNED)"
        ),
        _ => return Err(TaskStoreError::UnsupportedBackend),
    };
    let query = Query::select()
        .expr_as(Expr::cust(format!("({count})")), "object_count")
        .to_owned();
    let row = database
        .query_one(&query)
        .await
        .map_err(|_| TaskStoreError::Unavailable)?
        .ok_or(TaskStoreError::Unavailable)?;
    let count = row
        .try_get::<i64>("", "object_count")
        .map_err(|_| TaskStoreError::Unavailable)?;
    Ok(count == 10)
}
