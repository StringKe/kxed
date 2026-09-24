use super::{SqlTaskStore, TaskStoreError, CHILDREN};
use crate::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend};

pub(super) struct ChildStats {
    pub terminal: u32,
    pub active: u32,
    pub first_pending: u32,
}

impl SqlTaskStore {
    pub(super) async fn graph_child_stats<C: ConnectionTrait>(
        &self,
        connection: &C,
        id: TaskId,
        incarnation: [u8; 16],
        emitted: u32,
    ) -> Result<ChildStats, TaskStoreError> {
        let state = child_task_column("state");
        let lease_until = child_task_column("lease_until");
        let format_version = child_task_column("format_version");
        let integer = if connection.get_database_backend() == DbBackend::MySql {
            "SIGNED"
        } else {
            "BIGINT"
        };
        let sum = |predicate: String| {
            Expr::cust(format!(
                "CAST(COALESCE(SUM(CASE WHEN {predicate} THEN 1 ELSE 0 END), 0) AS {integer})"
            ))
        };
        // 逐个 child 主键读取，避免错误基数估计把每个图统计变成 namespace 全表连接。
        let query = Query::select()
            .from(CHILDREN)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("root_id").eq(id.to_string()))
            .and_where(Expr::col("root_incarnation").eq(const_hex::encode(incarnation)))
            .expr_as(Expr::cust(format!("CAST(COUNT(*) AS {integer})")), "total")
            .expr_as(sum(format!("{state} BETWEEN 6 AND 10")), "terminal")
            .expr_as(sum(format!("{state} BETWEEN 0 AND 5 AND {lease_until} > {}", self.clock)), "active")
            .expr_as(sum(format!("{state} IS NULL OR {format_version} <> 1 OR {state} NOT BETWEEN 0 AND 10 OR {CHILDREN}.format_version <> 1 OR {CHILDREN}.ordinal < 0 OR {CHILDREN}.ordinal >= {emitted}")), "invalid")
            .expr_as(Expr::cust(format!("MIN(CASE WHEN {state} BETWEEN 0 AND 5 THEN {CHILDREN}.ordinal END)")), "first_pending")
            .to_owned();
        let row = connection
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .ok_or(TaskStoreError::CorruptRecord)?;
        let number = |name| -> Result<u32, TaskStoreError> {
            u32::try_from(
                row.try_get::<i64>("", name)
                    .map_err(|_| TaskStoreError::CorruptRecord)?,
            )
            .map_err(|_| TaskStoreError::CorruptRecord)
        };
        if number("total")? != emitted || number("invalid")? != 0 {
            return Err(TaskStoreError::CorruptRecord);
        }
        let first_pending = row
            .try_get::<Option<i64>>("", "first_pending")
            .map_err(|_| TaskStoreError::CorruptRecord)?
            .map(u32::try_from)
            .transpose()
            .map_err(|_| TaskStoreError::CorruptRecord)?
            .unwrap_or(emitted);
        Ok(ChildStats {
            terminal: number("terminal")?,
            active: number("active")?,
            first_pending,
        })
    }
}

pub(super) fn child_task_column(column: &str) -> String {
    format!("(SELECT child_task.{column} FROM {} AS child_task WHERE child_task.namespace = {CHILDREN}.namespace AND child_task.id = {CHILDREN}.task_id AND child_task.incarnation = {CHILDREN}.task_incarnation)", super::super::TABLE)
}
