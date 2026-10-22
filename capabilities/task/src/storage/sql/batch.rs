use super::{outbox::On, SqlTaskStore, TaskAdmission, TaskId, TaskStoreError};
use kxed_core::audit::Stamp;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ConnectionTrait, DbErr, SqlErr};

/// 一条多行 INSERT 的行数：每行约 30 个绑定参数，256 行低于 SQLite 32766 与 PostgreSQL、MySQL 65535 的单语句上限。
const BATCH_ROWS: usize = 256;

impl SqlTaskStore {
    /// 整批在一个事务里接纳，任一条失败时事务回滚、一条都不留；期限与结论未知的判定同 `admit_before`。
    /// 不带唯一键与幂等键的批（`submit_all` 的常见情形）用多行 INSERT，1000 条只有 4 次往返，满批也在 `admission_timeout` 内。
    pub(super) async fn admit_records(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let Some(witness) = crate::storage::batch_witness(&tasks) else {
            return Ok(Vec::new());
        };
        let mut stamps = Vec::with_capacity(tasks.len());
        for task in &tasks {
            task.validate()?;
            stamps.push(self.audit.stamp(&task.actor)?);
        }
        let permit = match &self.admission_gate {
            None => None,
            Some(gate) => tokio::time::timeout_at(deadline, gate.clone().acquire_owned())
                .await
                .map_err(|_| TaskStoreError::Overloaded)?
                .ok(),
        };
        let begin = self.begin_gated(permit, Some(deadline));
        let transaction = super::transaction::begun_before(deadline, begin).await?;
        let plain = tasks
            .iter()
            .all(|task| task.unique.is_none() && task.idempotency.is_none());
        let admit = async {
            let ids = if plain {
                self.insert_batch(&*transaction, &tasks, &stamps).await?;
                tasks.iter().map(|task| task.id).collect()
            } else {
                let mut ids = Vec::with_capacity(tasks.len());
                for (task, by) in tasks.iter().zip(&stamps) {
                    let admitted = self.admit_on(&*transaction, task, by, On::Store).await;
                    ids.push(admitted.map_err(|error| match error {
                        TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                        error => error,
                    })?);
                }
                ids
            };
            transaction.commit().await.map_err(|error| {
                crate::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(witness)
            })?;
            Ok(ids)
        };
        tokio::time::timeout_at(deadline, admit)
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(witness)))
    }

    /// 少插了行说明某个 id 已被占用：与逐条接纳遇到不同接纳的同 id 一样按 `IdempotencyConflict` 整批回滚。
    async fn insert_batch<C: ConnectionTrait>(
        &self,
        connection: &C,
        tasks: &[TaskAdmission],
        stamps: &[Stamp],
    ) -> Result<(), TaskStoreError> {
        let plain_insert = self.driver.inserts_plain();
        for (tasks, stamps) in tasks.chunks(BATCH_ROWS).zip(stamps.chunks(BATCH_ROWS)) {
            let rows = tasks
                .iter()
                .zip(stamps)
                .map(|(task, by)| (task, *uuid::Uuid::new_v4().as_bytes(), by));
            let mut statement = self.insert_tasks(rows)?;
            if !plain_insert {
                statement.on_conflict(OnConflict::new().do_nothing_on(["id"]).to_owned());
            }
            let duplicate = |error: &DbErr| {
                matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_)))
            };
            match connection.execute(&statement).await {
                Ok(done) if done.rows_affected() == tasks.len() as u64 => {}
                Ok(_) => return Err(TaskStoreError::IdempotencyConflict),
                Err(error) if duplicate(&error) => return Err(TaskStoreError::IdempotencyConflict),
                Err(error) => return Err(self.acquire_or_unavailable(error)),
            }
        }
        Ok(())
    }
}
