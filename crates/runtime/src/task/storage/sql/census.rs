use super::{record, schema, SqlTaskStore, TaskStoreError};
use crate::task::storage::{NameCount, StatusCount};
use crate::task::TaskStatus;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Func, Query, SelectStatement};
use sea_orm::{ConnectionTrait, QueryResult};

impl SqlTaskStore {
    /// 一条按 namespace 过滤的 GROUP BY；带上 `PENDING` 字面谓词才能只读 due 索引收录的未结束行。
    pub(super) async fn census(&self) -> Result<Vec<NameCount>, TaskStoreError> {
        let rows = self.unfinished_groups(&["kind", "name", "version"]).await?;
        rows.into_iter()
            .map(|row| {
                Ok(NameCount {
                    key: key(&row)?,
                    name: row.try_get("", "name").map_err(corrupt)?,
                    version: version(&row)?,
                    pending: records(&row)?,
                })
            })
            .collect()
    }

    pub(super) async fn census_by_status(&self) -> Result<Vec<StatusCount>, TaskStoreError> {
        let rows = self
            .unfinished_groups(&["kind", "name", "version", "state"])
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(StatusCount {
                    key: key(&row)?,
                    name: row.try_get("", "name").map_err(corrupt)?,
                    version: version(&row)?,
                    status: record::status(row.try_get::<i64>("", "state").map_err(corrupt)?)?,
                    records: records(&row)?,
                    due: due(&row)?,
                })
            })
            .collect()
    }

    async fn unfinished_groups(
        &self,
        columns: &[&'static str],
    ) -> Result<Vec<QueryResult>, TaskStoreError> {
        let query: SelectStatement = Query::select()
            .columns(columns.iter().copied())
            .expr_as(Expr::cust("COUNT(*)"), "records")
            .expr_as(Func::count(due_now(self.due_horizon())), "due")
            .from(self.records_table())
            .cond_where(self.scope())
            .and_where(Expr::cust(schema::PENDING))
            .group_by_columns(columns.iter().copied())
            .to_owned();
        self.database
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))
    }
}

/// 统计单组内已到期的 `Scheduled` 条数；采用 `COUNT(CASE ..)` 而非 `SUM` 以确保 PostgreSQL、MySQL 与 TiDB 均返回整型列。
fn due_now(now: Expr) -> sea_orm::sea_query::CaseStatement {
    Expr::case(
        Cond::all()
            .add(Expr::col("state").eq(record::code(TaskStatus::Scheduled)))
            .add(Expr::col("due_unix_ms").lte(now)),
        Expr::val(1_i64),
    )
}

fn key(row: &QueryResult) -> Result<u64, TaskStoreError> {
    Ok(super::condition::key_from_column(
        row.try_get::<i64>("", "kind").map_err(corrupt)?,
    ))
}

fn version(row: &QueryResult) -> Result<u32, TaskStoreError> {
    u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?).map_err(corrupt)
}

fn records(row: &QueryResult) -> Result<u64, TaskStoreError> {
    u64::try_from(row.try_get::<i64>("", "records").map_err(corrupt)?).map_err(corrupt)
}

fn due(row: &QueryResult) -> Result<u64, TaskStoreError> {
    u64::try_from(row.try_get::<i64>("", "due").map_err(corrupt)?).map_err(corrupt)
}

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}
