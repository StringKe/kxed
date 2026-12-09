use super::{SqlTaskStore, TaskLease, TaskStoreError};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    /// 计数与租约检查在同一条 UPDATE 里完成；读回同样带租约条件，租约在两步之间失效时按失效处理。
    pub(super) async fn hold_unexplained_record(
        &self,
        lease: TaskLease,
    ) -> Result<Option<u32>, TaskStoreError> {
        let condition = self.live_lease(lease)?;
        let statement = Query::update()
            .table(self.records_table())
            .value("unexplained", Expr::col("unexplained").add(1))
            .cond_where(condition.clone())
            .to_owned();
        let updated = self
            .execute_write(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected();
        if updated != 1 {
            return Ok(None);
        }
        let query = Query::select()
            .column("unexplained")
            .from(self.records_table())
            .cond_where(condition)
            .to_owned();
        let Some(row) = self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        else {
            return Ok(None);
        };
        let count = row
            .try_get::<i64>("", "unexplained")
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        u32::try_from(count)
            .map(Some)
            .map_err(|_| TaskStoreError::CorruptRecord)
    }
}
