use super::{
    record, CronDue, CronOccurrenceQuery, CronScan, SqlTaskStore, StoredCronOccurrence,
    StoredCronSchedule, TaskStoreError, FORMAT, OCCURRENCES,
};
use crate::{CronOccurrenceId, CronScheduleId};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query, SelectStatement};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(super) async fn read_cron(
        &self,
        id: CronScheduleId,
    ) -> Result<Option<StoredCronSchedule>, TaskStoreError> {
        let query = self
            .select_cron()
            .and_where(Expr::col("id").eq(id.to_string()))
            .cond_where(
                Cond::any()
                    .add(Expr::col("format_version").ne(FORMAT))
                    .add(Expr::col("state").is_not_in([1_i64, 2_i64]))
                    .add(Expr::col("expires").gt(self.now())),
            )
            .to_owned();
        self.database
            .query_one(&query)
            .await
            .map_err(crate::storage::backend::unavailable)?
            .map(|row| record::decode(row, self.audit))
            .transpose()
    }

    pub(super) async fn scan_cron_records(
        &self,
        request: CronScan,
    ) -> Result<CronDue, TaskStoreError> {
        request.validate()?;
        let now = self.database_clock().await?;
        let mut declarations = Cond::any();
        for declaration in request.declarations {
            declarations = declarations.add(
                Cond::all()
                    .add(Expr::col("kind").eq(i64::from(declaration.kind)))
                    .add(Expr::col("identity").eq(declaration.identity))
                    .add(Expr::col("version").eq(i64::from(declaration.version))),
            );
        }
        let mut query = self
            .select_cron()
            .cond_where(declarations)
            .and_where(Expr::col("state").eq(0_i64))
            .and_where(Expr::col("next_due").lte(now))
            .order_by("next_due", Order::Asc)
            .order_by("id", Order::Asc)
            .to_owned();
        for (id, incarnation) in request.excluded {
            query.cond_where(
                Cond::any()
                    .add(Expr::col("id").ne(id.to_string()))
                    .add(Expr::col("incarnation").ne(const_hex::encode(incarnation))),
            );
        }
        let schedules = self
            .database
            .query_all_raw(self.limited(&query, request.limit as u64))
            .await
            .map_err(crate::storage::backend::unavailable)?
            .into_iter()
            .map(|row| record::decode(row, self.audit))
            .collect::<Result<_, _>>()?;
        Ok(CronDue {
            now_unix_millis: now,
            schedules,
        })
    }

    pub(super) fn retained_cron_task(&self) -> SelectStatement {
        Query::select()
            .expr(Expr::val(1_i64))
            .from_as(super::super::TABLE, "task")
            .and_where(Expr::col(("task", "namespace")).equals((OCCURRENCES, "namespace")))
            .and_where(Expr::col(("task", "id")).equals((OCCURRENCES, "task_id")))
            .and_where(Expr::col(("task", "incarnation")).equals((OCCURRENCES, "task_incarnation")))
            .cond_where(
                Cond::any()
                    .add(Expr::col(("task", "format_version")).ne(FORMAT))
                    .add(Expr::col(("task", "state")).is_not_in(6_i64..11))
                    .add(Expr::col(("task", "expires")).gt(self.now())),
            )
            .to_owned()
    }

    pub(super) async fn read_cron_occurrences(
        &self,
        request: CronOccurrenceQuery,
    ) -> Result<Vec<StoredCronOccurrence>, TaskStoreError> {
        request.validate()?;
        let mut query = Query::select()
            .columns(["format_version", "scheduled_at", "task_id"])
            .from(OCCURRENCES)
            .cond_where(self.scope())
            .and_where(Expr::col("schedule_id").eq(request.id.to_string()))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(request.incarnation)))
            .and_where(Expr::exists(self.retained_cron_task()))
            .order_by("scheduled_at", Order::Asc)
            .to_owned();
        if let Some(after) = request.after {
            query.and_where(Expr::col("scheduled_at").gt(after.scheduled_unix_millis()));
        }
        self.database
            .query_all_raw(self.limited(&query, request.limit as u64))
            .await
            .map_err(crate::storage::backend::unavailable)?
            .into_iter()
            .map(|row| {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                let scheduled = row.try_get::<i64>("", "scheduled_at").map_err(corrupt)?;
                if row.try_get::<i64>("", "format_version").map_err(corrupt)? != FORMAT
                    || scheduled < 0
                {
                    return Err(TaskStoreError::CorruptRecord);
                }
                Ok(StoredCronOccurrence {
                    id: CronOccurrenceId::new(request.id, scheduled),
                    task_id: row
                        .try_get::<String>("", "task_id")
                        .map_err(corrupt)?
                        .parse()
                        .map_err(|_| TaskStoreError::CorruptRecord)?,
                })
            })
            .collect()
    }
}
