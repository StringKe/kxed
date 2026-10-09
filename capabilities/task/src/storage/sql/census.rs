use super::{record, schema, SqlTaskStore, TaskStoreError, TABLE};
use crate::storage::{IdentityCount, StatusCount};
use sea_orm::sea_query::{Expr, Query, SelectStatement};
use sea_orm::{ConnectionTrait, QueryResult};

impl SqlTaskStore {
    /// 一条按 namespace 过滤的 GROUP BY；带上 `PENDING` 字面谓词才能只读 due 索引收录的未结束行。
    pub(super) async fn census(&self) -> Result<Vec<IdentityCount>, TaskStoreError> {
        let rows = self
            .unfinished_groups(&["kind", "identity", "version"])
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(IdentityCount {
                    key: key(&row)?,
                    identity: row.try_get("", "identity").map_err(corrupt)?,
                    version: version(&row)?,
                    pending: records(&row)?,
                })
            })
            .collect()
    }

    pub(super) async fn census_by_status(&self) -> Result<Vec<StatusCount>, TaskStoreError> {
        let rows = self
            .unfinished_groups(&["kind", "identity", "version", "state"])
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(StatusCount {
                    key: key(&row)?,
                    identity: row.try_get("", "identity").map_err(corrupt)?,
                    version: version(&row)?,
                    status: record::status(row.try_get::<i64>("", "state").map_err(corrupt)?)?,
                    records: records(&row)?,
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
            .from(TABLE)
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

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}
