use crate::storage::sql::driver::Driver;
use crate::storage::TaskStoreError;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::ConnectionTrait;

const TABLES: &str = "'kxed_task_records', 'kxed_cron_schedules', 'kxed_cron_occurrences', 'kxed_task_graphs', 'kxed_task_graph_children'";
const INDEXES: &str = "'kxed_task_idempotency', 'kxed_task_due', 'kxed_task_retention', 'kxed_cron_due', 'kxed_cron_expiry'";
/// 表级幂等约束加完整 lease、expiry 索引的表同样可用；在已有大表上增删索引会长时间阻塞写入。
const WIDE_INDEXES: &str =
    "'kxed_task_due', 'kxed_task_lease', 'kxed_task_expiry', 'kxed_cron_due', 'kxed_cron_expiry'";

pub(super) async fn complete(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<bool, TaskStoreError> {
    // 已有 schema 上的 CREATE INDEX IF NOT EXISTS 仍会锁表，扩容时必须避开 DDL。
    let query = Query::select()
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(TABLES, INDEXES))),
            "narrow_count",
        )
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(TABLES, WIDE_INDEXES))),
            "wide_count",
        )
        .to_owned();
    let row = database
        .query_one(&query)
        .await
        .map_err(crate::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?;
    let count = |column| {
        row.try_get::<i64>("", column)
            .map_err(crate::storage::backend::unavailable)
    };
    Ok(count("narrow_count")? == 10 || count("wide_count")? == 10)
}
