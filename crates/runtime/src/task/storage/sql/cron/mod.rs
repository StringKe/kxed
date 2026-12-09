use super::{SqlTaskStore, TaskStoreError, FORMAT};
use crate::task::storage::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, StoredCronOccurrence, StoredCronSchedule,
};
use crate::task::{CronScheduleId, TaskFuture};
use kxed_core::audit::Actor;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::ConnectionTrait;
use std::time::Duration;

mod advance;
mod cleanup;
mod read;
mod record;
mod registration;
pub(super) mod schema;

impl SqlTaskStore {
    fn cron_by_id(&self, id: CronScheduleId) -> Cond {
        self.scope().add(Expr::col("id").eq(id.to_string()))
    }

    fn select_cron(&self) -> SelectStatement {
        Query::select()
            .from(self.cron_schedules_table())
            .columns(record::COLUMNS)
            .columns(super::audit::CREATOR)
            .cond_where(self.scope())
            .to_owned()
    }

    pub(super) async fn database_clock(&self) -> Result<i64, TaskStoreError> {
        self.database
            .query_one(&Query::select().expr_as(self.now(), "clock").to_owned())
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .ok_or(TaskStoreError::Unavailable)?
            .try_get("", "clock")
            .map_err(|_| TaskStoreError::UnsupportedBackend)
    }

    pub(super) async fn check_cron_health(&self) -> Result<(), TaskStoreError> {
        let schedules = self.cron_schedules_table();
        let occurrences = self.cron_occurrences_table();
        for (table, is_schedules) in [(schedules, true), (occurrences, false)] {
            let mut invalid = Cond::any().add(Expr::col("format_version").ne(FORMAT));
            if is_schedules {
                invalid = invalid
                    .add(Expr::col("state").is_not_in(0_i64..3))
                    .add(Expr::col("first_due").lt(0_i64))
                    .add(Expr::col("next_due").lt(Expr::col("first_due")))
                    .add(
                        Cond::all()
                            .add(Expr::col("state").eq(0_i64))
                            .add(Expr::col("next_due").is_null()),
                    )
                    .add(
                        Cond::all()
                            .add(Expr::col("state").is_in([1_i64, 2_i64]))
                            .add(Expr::col("next_due").is_not_null()),
                    );
            }
            let query = Query::select()
                .column("format_version")
                .from(table)
                .cond_where(self.scope())
                .cond_where(invalid)
                .to_owned();
            if self
                .database
                .query_one_raw(self.limited(&query, 1))
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
                .is_some()
            {
                return Err(TaskStoreError::CorruptRecord);
            }
        }
        Ok(())
    }
}

impl CronStore for SqlTaskStore {
    fn clock_unix_ms(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        self.background(|store| async move { store.database_clock().await })
    }

    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(self.register_cron_record(schedule))
    }

    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        self.background(move |store| async move { store.read_cron(id).await })
    }

    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        self.background(move |store| async move { store.scan_cron_records(request).await })
    }

    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.advance_cron_record(advance))
    }

    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.cancel_cron_record(id, incarnation, retention, actor))
    }

    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_ms: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(self.replace_cron_record(schedule, incarnation, next_due_unix_ms))
    }

    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        self.background(move |store| async move { store.read_cron_occurrences(query).await })
    }

    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        self.background(move |store| async move { store.list_cron_records(request).await })
    }

    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        self.background(move |store| async move { store.read_cron_catalog(request).await })
    }

    fn latest_cron_occurrence(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
    ) -> TaskFuture<'_, Result<Option<StoredCronOccurrence>, TaskStoreError>> {
        self.background(move |store| async move {
            store.read_latest_cron_occurrence(id, incarnation).await
        })
    }
}
