use crate::storage::sql::driver::Driver;
use crate::storage::TaskStoreError;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::ConnectionTrait;

const TABLES: &str = "'kxed_task_records', 'kxed_cron_schedules', 'kxed_cron_occurrences', 'kxed_task_graphs', 'kxed_task_graph_children'";
const INDEXES: &str =
    "'kxed_task_due', 'kxed_task_lease', 'kxed_task_expiry', 'kxed_cron_due', 'kxed_cron_expiry'";

pub(super) async fn complete(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<bool, TaskStoreError> {
    // 已有 schema 上的 CREATE INDEX IF NOT EXISTS 仍会锁表，扩容时必须避开 DDL。
    let count = driver.catalog(TABLES, INDEXES);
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
