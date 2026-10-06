use super::{schema, SqlTaskStore, TaskStoreError, TABLE};
use crate::storage::IdentityCount;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    /// 一条按 namespace 过滤的 GROUP BY；带上 `PENDING` 字面谓词才能只读 due 索引收录的未结束行。
    pub(super) async fn census(&self) -> Result<Vec<IdentityCount>, TaskStoreError> {
        let query = Query::select()
            .columns(["kind", "identity", "version"])
            .expr_as(Expr::cust("COUNT(*)"), "pending")
            .from(TABLE)
            .cond_where(self.scope())
            .and_where(Expr::cust(schema::PENDING))
            .group_by_columns(["kind", "identity", "version"])
            .to_owned();
        let rows = self
            .database
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        rows.into_iter()
            .map(|row| {
                Ok(IdentityCount {
                    key: super::condition::key_from_column(
                        row.try_get::<i64>("", "kind").map_err(corrupt)?,
                    ),
                    identity: row.try_get("", "identity").map_err(corrupt)?,
                    version: u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?)
                        .map_err(corrupt)?,
                    pending: u64::try_from(row.try_get::<i64>("", "pending").map_err(corrupt)?)
                        .map_err(corrupt)?,
                })
            })
            .collect()
    }
}

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}
