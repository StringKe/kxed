use super::{SqlTaskStore, TaskStoreError, FORMAT};
use crate::task::storage::MAX_STORE_CLAIM_BATCH;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(in crate::task::storage::sql) async fn prune_storage(
        &self,
        limit: usize,
        grace: std::time::Duration,
    ) -> Result<u64, TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit) {
            return Err(TaskStoreError::InvalidRecord);
        }
        let mut removed = self.prune_records(limit, grace).await?;
        if removed < limit as u64 {
            removed += self
                .prune_cron_occurrences(limit - removed as usize)
                .await?;
        }
        if removed < limit as u64 {
            removed += self.prune_cron_schedules(limit - removed as usize).await?;
        }
        if removed < limit as u64 {
            removed += self.prune_graphs(limit - removed as usize).await?;
        }
        Ok(removed)
    }

    async fn prune_cron_schedules(&self, limit: usize) -> Result<u64, TaskStoreError> {
        let expired = self
            .scope()
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::col("state").is_in([1_i64, 2_i64]))
            .add(Expr::col("expires").lte(self.now()));
        let query = Query::select()
            .column("id")
            .from(self.cron_schedules_table())
            .cond_where(expired.clone())
            .order_by("expires", Order::Asc)
            .order_by("id", Order::Asc)
            .to_owned();
        let ids = self
            .database
            .query_all_raw(self.limited(&query, limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| {
                row.try_get::<String>("", "id")
                    .map_err(|_| TaskStoreError::CorruptRecord)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Ok(0);
        }
        let statement = Query::delete()
            .from_table(self.cron_schedules_table())
            .cond_where(expired)
            .and_where(Expr::col("id").is_in(ids))
            .to_owned();
        Ok(self
            .execute_write(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected())
    }

    async fn prune_cron_occurrences(&self, limit: usize) -> Result<u64, TaskStoreError> {
        let expired = self
            .scope()
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::exists(self.retained_cron_task()).not());
        let query = Query::select()
            .columns(["schedule_id", "incarnation", "scheduled_at"])
            .from(self.cron_occurrences_table())
            .cond_where(expired.clone())
            .order_by("scheduled_at", Order::Asc)
            .order_by("schedule_id", Order::Asc)
            .to_owned();
        let rows = self
            .database
            .query_all_raw(self.limited(&query, limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        if rows.is_empty() {
            return Ok(0);
        }
        let mut selected = Cond::any();
        for row in rows {
            let corrupt = |_| TaskStoreError::CorruptRecord;
            selected = selected.add(
                Cond::all()
                    .add(
                        Expr::col("schedule_id")
                            .eq(row.try_get::<String>("", "schedule_id").map_err(corrupt)?),
                    )
                    .add(
                        Expr::col("incarnation")
                            .eq(row.try_get::<String>("", "incarnation").map_err(corrupt)?),
                    )
                    .add(
                        Expr::col("scheduled_at")
                            .eq(row.try_get::<i64>("", "scheduled_at").map_err(corrupt)?),
                    ),
            );
        }
        let statement = Query::delete()
            .from_table(self.cron_occurrences_table())
            .cond_where(expired)
            .cond_where(selected)
            .to_owned();
        Ok(self
            .execute_write(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected())
    }
}
