use super::super::audit::UpdatedBy;
use super::{CronAdvance, FORMAT, SqlTaskStore, TaskStoreError};
use crate::task::CronScheduleId;
use crate::task::storage::cron::retention_ms;
use kxed_core::audit::{Actor, Stamp};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::time::Duration;

const OCCURRENCE_COLUMNS: [&str; 7] = [
    "namespace",
    "schedule_id",
    "incarnation",
    "format_version",
    "scheduled_at",
    "task_id",
    "task_incarnation",
];

impl SqlTaskStore {
    pub(super) async fn advance_cron_record(
        &self,
        advance: CronAdvance,
    ) -> Result<bool, TaskStoreError> {
        advance.validate()?;
        let task = self.audit.stamp(&advance.task.actor)?;
        let store = self.clone();
        self.detach(|cutoff| async move {
            let transaction = store.begin_transaction_until(cutoff).await?;
            let result = store
                .advance_cron_transaction(&transaction, &advance, &task)
                .await;
            match result {
                Ok(true) => {
                    transaction.commit().await.map_err(|error| {
                        crate::task::storage::backend::commit_unknown(error);
                        TaskStoreError::CronCommitUnknown(advance.id)
                    })?;
                    Ok(true)
                }
                other => {
                    transaction
                        .rollback()
                        .await
                        .map_err(|error| store.acquire_or_unavailable(error))?;
                    other
                }
            }
        })
        .await
    }

    async fn advance_cron_transaction(
        &self,
        transaction: &DatabaseTransaction,
        advance: &CronAdvance,
        task: &Stamp,
    ) -> Result<bool, TaskStoreError> {
        let cron = self.audit.stamp(&Actor::cron())?;
        let expires = if advance.next_due_unix_ms.is_none() {
            self.now().add(retention_ms(advance.retention)?)
        } else {
            Expr::val(0_i64)
        };
        let statement = Query::update()
            .table(self.cron_schedules_table())
            .value("next_due", advance.next_due_unix_ms)
            .value(
                "state",
                if advance.next_due_unix_ms.is_some() {
                    0_i64
                } else {
                    2_i64
                },
            )
            .value("expires", expires)
            .values(self.audit.updated(UpdatedBy::Actor(&cron)))
            .cond_where(self.cron_by_id(advance.id))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(advance.incarnation)))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").eq(0_i64))
            .and_where(
                Expr::col("kind").eq(crate::task::storage::sql::condition::key_column(
                    advance.task.task_type.kind,
                )),
            )
            .and_where(Expr::col("name").eq(advance.task.task_type.name.clone()))
            .and_where(Expr::col("version").eq(i64::from(advance.task.task_type.version)))
            .and_where(Expr::col("next_due").eq(advance.scheduled_unix_ms))
            .and_where(Expr::col("next_due").lte(self.now()))
            .to_owned();
        if transaction
            .execute(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected()
            != 1
        {
            return Ok(false);
        }
        if !advance.admit {
            return Ok(true);
        }
        // 定时触发复用任务声明的唯一键语义：仍在阻塞阶段且按 Keep 保留原持有者时跳过本次落盘，游标照常推进。
        if let Some(unique) = &advance.task.unique
            && self
                .take_unique(
                    transaction,
                    &advance.task,
                    unique,
                    task,
                    super::super::outbox::On::Store,
                )
                .await?
                .is_some()
        {
            return Ok(true);
        }
        // occurrence 的 task id 由代次与计划时刻确定，游标仍在此刻却已有同 id 记录只能是身份冲突，重试不会改变结局。
        let occupied = Query::select()
            .column("id")
            .from(self.records_table())
            .cond_where(self.by_id(advance.task.id))
            .to_owned();
        if transaction
            .query_one(&occupied)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .is_some()
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        let incarnation = *uuid::Uuid::new_v4().as_bytes();
        transaction
            .execute(&self.insert_task(&advance.task, incarnation, task)?)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let values: Vec<Expr> = vec![
            self.namespace.clone().into(),
            advance.id.to_string().into(),
            const_hex::encode(advance.incarnation).into(),
            FORMAT.into(),
            advance.scheduled_unix_ms.into(),
            advance.task.id.to_string().into(),
            const_hex::encode(incarnation).into(),
        ];
        let occurrence = self.audit.insert(
            self.cron_occurrences_table(),
            &OCCURRENCE_COLUMNS,
            [(values, self.audit.by(task))],
        )?;
        transaction
            .execute(&occurrence)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        Ok(true)
    }

    pub(super) async fn cancel_cron_record(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        retention: Duration,
        actor: Actor,
    ) -> Result<bool, TaskStoreError> {
        let retention = retention_ms(retention)?;
        let by = self.audit.stamp(&actor)?;
        let statement = Query::update()
            .table(self.cron_schedules_table())
            .value("state", 1_i64)
            .value("next_due", Option::<i64>::None)
            .value("expires", self.now().add(retention))
            .values(self.audit.updated(UpdatedBy::Actor(&by)))
            .values(self.audit.deleted(&by))
            .cond_where(self.cron_by_id(id))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(incarnation)))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").is_in([0_i64, 2_i64]))
            .to_owned();
        let cancelled = self
            .execute_write(&statement)
            .await
            .map_err(|error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CronCommitUnknown(id)
            })?
            .rows_affected()
            == 1;
        if !cancelled {
            self.read_cron(id).await?;
        }
        Ok(cancelled)
    }
}
