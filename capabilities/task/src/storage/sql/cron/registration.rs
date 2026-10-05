use super::super::audit::UpdatedBy;
use super::{
    record, CronAdmission, SqlTaskStore, StoredCronSchedule, TaskStoreError, FORMAT, SCHEDULES,
};
use kxed_core::audit::Stamp;
use sea_orm::sea_query::{Expr, ExprTrait, LockType, OnConflict, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};

impl SqlTaskStore {
    pub(super) async fn register_cron_record(
        &self,
        schedule: CronAdmission,
    ) -> Result<StoredCronSchedule, TaskStoreError> {
        schedule.validate()?;
        let by = self.audit.stamp(&schedule.actor)?;
        let transaction = self.begin_transaction().await?;
        let result = self
            .register_cron_transaction(&transaction, &schedule, &by)
            .await;
        match result {
            Ok(record) => {
                transaction.commit().await.map_err(|error| {
                    crate::storage::backend::commit_unknown(error);
                    TaskStoreError::CronCommitUnknown(schedule.id)
                })?;
                Ok(record)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                Err(error)
            }
        }
    }

    async fn register_cron_transaction(
        &self,
        transaction: &DatabaseTransaction,
        schedule: &CronAdmission,
        by: &Stamp,
    ) -> Result<StoredCronSchedule, TaskStoreError> {
        let incarnation = *uuid::Uuid::new_v4().as_bytes();
        let values: Vec<Expr> = vec![
            self.namespace.clone().into(),
            schedule.id.to_string().into(),
            const_hex::encode(incarnation).into(),
            FORMAT.into(),
            crate::storage::sql::condition::key_column(schedule.task_type.kind).into(),
            schedule.task_type.identity.clone().into(),
            i64::from(schedule.task_type.version).into(),
            schedule.input.to_vec().into(),
            const_hex::encode(schedule.fingerprint).into(),
            schedule.first_due_unix_millis.into(),
            schedule.first_due_unix_millis.into(),
            0_i64.into(),
            0_i64.into(),
        ];
        let insert = self
            .audit
            .insert(SCHEDULES, &record::COLUMNS, [(values, self.audit.by(by))])?
            .on_conflict(OnConflict::new().do_nothing_on(["id"]).to_owned())
            .to_owned();
        // SQLite 先写后读，避免两个 deferred transaction 同时升级读锁。
        transaction
            .execute(&insert)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let mut select = self
            .select_cron()
            .and_where(Expr::col("id").eq(schedule.id.to_string()))
            .to_owned();
        if self.driver.row_locks() {
            select.lock(LockType::Update);
        }
        let row = transaction
            .query_one(&select)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .ok_or(TaskStoreError::CorruptRecord)?;
        let mut record = record::decode(row, self.audit)?;
        // 已取消的记录只为旧代次保留历史，重建开启新代次，可以换成新的模板。
        if record.admission.task_type != schedule.task_type
            || (!record.cancelled
                && (record.admission.fingerprint != schedule.fingerprint
                    || record.admission.input != schedule.input))
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        if record.cancelled {
            let statement = Query::update()
                .table(SCHEDULES)
                .value("incarnation", const_hex::encode(incarnation))
                .value("input", schedule.input.to_vec())
                .value("fingerprint", const_hex::encode(schedule.fingerprint))
                .value("first_due", schedule.first_due_unix_millis)
                .value("next_due", schedule.first_due_unix_millis)
                .value("state", 0_i64)
                .value("expires", 0_i64)
                .values(self.audit.updated(UpdatedBy::Actor(by)))
                .values(self.audit.restored())
                .cond_where(self.cron_by_id(schedule.id))
                .and_where(Expr::col("incarnation").eq(const_hex::encode(record.incarnation)))
                .and_where(Expr::col("state").eq(1_i64))
                .to_owned();
            if transaction
                .execute(&statement)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
                .rows_affected()
                != 1
            {
                return Err(TaskStoreError::Unavailable);
            }
            // 恢复保留原创建者，读回的 actor 与 created_by_* 一致。
            record.admission = CronAdmission {
                actor: record.admission.actor.clone(),
                ..schedule.clone()
            };
            record.incarnation = incarnation;
            record.next_due_unix_millis = Some(schedule.first_due_unix_millis);
            record.cancelled = false;
        }
        Ok(record)
    }

    pub(super) async fn replace_cron_record(
        &self,
        schedule: CronAdmission,
        previous: [u8; 16],
        cursor: Option<i64>,
    ) -> Result<Option<StoredCronSchedule>, TaskStoreError> {
        schedule.validate()?;
        let by = self.audit.stamp(&schedule.actor)?;
        let incarnation = *uuid::Uuid::new_v4().as_bytes();
        let statement = Query::update()
            .table(SCHEDULES)
            .value("incarnation", const_hex::encode(incarnation))
            .value("input", schedule.input.to_vec())
            .value("fingerprint", const_hex::encode(schedule.fingerprint))
            .value("first_due", schedule.first_due_unix_millis)
            .value("next_due", schedule.first_due_unix_millis)
            .value("state", 0_i64)
            .value("expires", 0_i64)
            .values(self.audit.updated(UpdatedBy::Actor(&by)))
            .cond_where(self.cron_by_id(schedule.id))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(previous)))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(
                Expr::col("kind").eq(crate::storage::sql::condition::key_column(
                    schedule.task_type.kind,
                )),
            )
            .and_where(Expr::col("identity").eq(schedule.task_type.identity.clone()))
            .and_where(Expr::col("version").eq(i64::from(schedule.task_type.version)))
            .and_where(Expr::col("state").is_in([0_i64, 2_i64]))
            .and_where(match cursor {
                Some(due) => Expr::col("next_due").eq(due),
                None => Expr::col("next_due").is_null(),
            })
            .to_owned();
        let transaction = self.begin_transaction().await?;
        let replaced = match transaction.execute(&statement).await {
            Ok(result) => result.rows_affected() == 1,
            Err(error) => {
                let _ = transaction.rollback().await;
                return Err(self.acquire_or_unavailable(error));
            }
        };
        if !replaced {
            let _ = transaction.rollback().await;
            return Ok(None);
        }
        let select = self
            .select_cron()
            .and_where(Expr::col("id").eq(schedule.id.to_string()))
            .to_owned();
        let record = match transaction.query_one(&select).await {
            Ok(Some(row)) => record::decode(row, self.audit),
            Ok(None) => Err(TaskStoreError::CorruptRecord),
            Err(error) => Err(self.acquire_or_unavailable(error)),
        };
        let record = match record {
            Ok(record) => record,
            Err(error) => {
                let _ = transaction.rollback().await;
                return Err(error);
            }
        };
        transaction.commit().await.map_err(|error| {
            crate::storage::backend::commit_unknown(error);
            TaskStoreError::CronCommitUnknown(schedule.id)
        })?;
        Ok(Some(record))
    }
}
