use super::{
    CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan, FORMAT, SqlTaskStore,
    StoredCronOccurrence, StoredCronSchedule, TaskStoreError, record,
};
use crate::task::storage::sql::condition::{declared, excluded_rows};
use crate::task::{CronOccurrenceId, CronScheduleId};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query, SelectStatement};
use sea_orm::{ConnectionTrait, QueryResult};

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
            .map_err(|error| self.acquire_or_unavailable(error))?
            .map(|row| record::decode(row, self.audit))
            .transpose()
    }

    pub(super) async fn scan_cron_records(
        &self,
        request: CronScan,
    ) -> Result<CronDue, TaskStoreError> {
        request.validate()?;
        let now = self.database_clock().await?;
        let mut query = self
            .select_cron()
            .cond_where(declared(request.declarations))
            .and_where(Expr::col("state").eq(0_i64))
            .and_where(Expr::col("next_due").lte(now))
            .order_by("next_due", Order::Asc)
            .order_by("id", Order::Asc)
            .to_owned();
        if !request.excluded.is_empty() {
            let excluded = request
                .excluded
                .into_iter()
                .map(|(id, incarnation)| (id.to_string(), const_hex::encode(incarnation)))
                .collect();
            query.and_where(excluded_rows(excluded));
        }
        let rows = self
            .database
            .query_all_raw(self.limited(&query, request.limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let mut schedules = Vec::with_capacity(rows.len());
        let mut corrupt = Vec::new();
        for row in rows {
            let key = record::key(&row);
            match record::decode(row, self.audit) {
                Ok(schedule) => schedules.push(schedule),
                // 读不出 (id, incarnation) 的行无法按行排除，只能让整次扫描失败。
                Err(TaskStoreError::CorruptRecord) => corrupt.push(key?),
                Err(error) => return Err(error),
            }
        }
        Ok(CronDue::new(now, schedules).with_corrupt(corrupt))
    }

    pub(super) async fn list_cron_records(
        &self,
        request: CronList,
    ) -> Result<Vec<StoredCronSchedule>, TaskStoreError> {
        request.validate()?;
        let mut query = self
            .select_cron()
            .cond_where(declared(vec![request.task_type]))
            .and_where(Expr::col("state").eq(0_i64))
            .order_by("id", Order::Asc)
            .to_owned();
        if let Some(after) = request.after {
            query.and_where(Expr::col("id").gt(after.to_string()));
        }
        let mut statement = self.limited(&query, request.limit as u64);
        if self.driver.prefers_ordered_primary_key() {
            let hint = format!(
                "SELECT /*+ USE_INDEX({}, {}) */",
                self.table_state.tables.cron_schedules,
                self.table_state.tables.cron_declared_index()
            );
            statement.sql = statement.sql.replacen("SELECT", &hint, 1);
        }
        self.database
            .query_all_raw(statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| record::decode(row, self.audit))
            .collect()
    }

    /// 全部已声明与未声明计划共用 id 排序，单条查询直接读取全局前 `limit` 条。
    pub(super) async fn read_cron_catalog(
        &self,
        request: CronCatalog,
    ) -> Result<Vec<StoredCronSchedule>, TaskStoreError> {
        request.validate()?;
        let mut query = self
            .select_cron()
            .and_where(Expr::col("state").eq(0_i64))
            .order_by("id", Order::Asc)
            .to_owned();
        if let Some(tasks) = request.tasks {
            query.and_where(Expr::col("name").is_in(tasks));
        }
        if let Some(after) = request.after {
            query.and_where(Expr::col("id").gt(after.to_string()));
        }
        self.database
            .query_all_raw(self.limited(&query, request.limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| record::decode(row, self.audit))
            .collect()
    }

    pub(super) fn retained_cron_task(&self) -> SelectStatement {
        let occurrences = self.cron_occurrences_table();
        Query::select()
            .expr(Expr::val(1_i64))
            .from_as(self.records_table(), "task")
            .and_where(Expr::col(("task", "namespace")).equals((occurrences.clone(), "namespace")))
            .and_where(Expr::col(("task", "id")).equals((occurrences.clone(), "task_id")))
            .and_where(Expr::col(("task", "incarnation")).equals((occurrences, "task_incarnation")))
            .cond_where(
                Cond::any()
                    .add(Expr::col(("task", "format_version")).ne(FORMAT))
                    .add(
                        Expr::col(("task", "state"))
                            .is_not_in(super::super::record::TERMINAL_STATES),
                    )
                    .add(Expr::col(("task", "expires")).gt(self.now())),
            )
            .to_owned()
    }

    /// 不按任务保留期过滤：最近一次的任务已被回收时它早已结束，由调用方按任务状态判断。
    pub(super) async fn read_latest_cron_occurrence(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
    ) -> Result<Option<StoredCronOccurrence>, TaskStoreError> {
        let query = Query::select()
            .columns(["format_version", "scheduled_at", "task_id"])
            .from(self.cron_occurrences_table())
            .cond_where(self.scope())
            .and_where(Expr::col("schedule_id").eq(id.to_string()))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(incarnation)))
            .order_by("scheduled_at", Order::Desc)
            .to_owned();
        self.database
            .query_one_raw(self.limited(&query, 1))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .map(|row| occurrence(id, &row))
            .transpose()
    }

    pub(super) async fn read_cron_occurrences(
        &self,
        request: CronOccurrenceQuery,
    ) -> Result<Vec<StoredCronOccurrence>, TaskStoreError> {
        request.validate()?;
        let mut query = Query::select()
            .columns(["format_version", "scheduled_at", "task_id"])
            .from(self.cron_occurrences_table())
            .cond_where(self.scope())
            .and_where(Expr::col("schedule_id").eq(request.id.to_string()))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(request.incarnation)))
            .and_where(Expr::exists(self.retained_cron_task()))
            .order_by("scheduled_at", Order::Asc)
            .to_owned();
        if let Some(after) = request.after {
            query.and_where(Expr::col("scheduled_at").gt(after.scheduled_unix_ms()));
        }
        self.database
            .query_all_raw(self.limited(&query, request.limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| occurrence(request.id, &row))
            .collect()
    }
}

fn occurrence(
    id: CronScheduleId,
    row: &QueryResult,
) -> Result<StoredCronOccurrence, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let scheduled = row.try_get::<i64>("", "scheduled_at").map_err(corrupt)?;
    if row.try_get::<i64>("", "format_version").map_err(corrupt)? != FORMAT || scheduled < 0 {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(StoredCronOccurrence {
        id: CronOccurrenceId::new(id, scheduled),
        task_id: row
            .try_get::<String>("", "task_id")
            .map_err(corrupt)?
            .parse()
            .map_err(|_| TaskStoreError::CorruptRecord)?,
    })
}
