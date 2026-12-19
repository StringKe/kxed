use super::group::{Admissions, ADMIT_ALL_ROWS};
use super::{outbox::On, SqlTaskStore, TaskAdmission, TaskId, TaskStoreError};
use kxed_core::audit::Stamp;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ConnectionTrait, DbErr, SqlErr};
use std::sync::atomic::AtomicBool;

/// 一条多行 INSERT 的行数：每行约 30 个绑定参数，256 行低于 SQLite 32766 与 PostgreSQL、MySQL 65535 的单语句上限。
const BATCH_ROWS: usize = 256;

impl SqlTaskStore {
    /// 在单个事务或批次 savepoint 内原子接纳整批任务；不含唯一键与幂等键的批次走多行 `INSERT` 以缩减数据库往返次数。
    pub(super) async fn admit_records(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let Some(witness) = crate::task::storage::batch_witness(&tasks) else {
            return Ok(Vec::new());
        };
        let mut stamps = Vec::with_capacity(tasks.len());
        for task in &tasks {
            task.validate()?;
            stamps.push(self.audit.stamp(&task.actor)?);
        }
        let all = Admissions {
            tasks,
            stamps,
            deadline,
            witness,
        };
        // 小批与同时到达的其他写入合并提交；带唯一键的记录与逐条接纳一样在自己的事务里写。
        let grouped =
            all.tasks.len() <= ADMIT_ALL_ROWS && all.tasks.iter().all(|task| task.unique.is_none());
        match self.driver.group() {
            Some(group) if grouped => self.grouped_admit_all(group, all).await,
            _ => self.admit_together(all).await,
        }
    }

    /// 整批独占一个事务；group commit 批次回滚后的重做也走这里。
    pub(super) async fn admit_together(
        &self,
        all: Admissions,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let (deadline, witness) = (all.deadline, all.witness);
        let permit = match &self.admission_gate {
            None => None,
            Some(gate) => tokio::time::timeout_at(deadline, gate.clone().acquire_owned())
                .await
                .map_err(|_| TaskStoreError::Overloaded)?
                .ok(),
        };
        let begin = self.begin_gated(permit, Some(deadline));
        let transaction = super::transaction::begun_before(deadline, begin).await?;
        let admit = async {
            let ids = self
                .admit_rows(&*transaction, &all.tasks, &all.stamps)
                .await?;
            transaction.commit().await.map_err(|error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(witness)
            })?;
            Ok(ids)
        };
        tokio::time::timeout_at(deadline, admit)
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(witness)))
    }

    /// 在调用方的事务或 savepoint 里写入整批；提交之前的失败都确定未写入，`CommitUnknown` 因此改报 `Unavailable`。
    pub(super) async fn admit_rows<C: ConnectionTrait>(
        &self,
        connection: &C,
        tasks: &[TaskAdmission],
        stamps: &[Stamp],
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        self.admit_rows_checked(connection, tasks, stamps, &AtomicBool::new(false))
            .await
    }

    pub(super) async fn admit_rows_checked<C: ConnectionTrait>(
        &self,
        connection: &C,
        tasks: &[TaskAdmission],
        stamps: &[Stamp],
        deadlock: &AtomicBool,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let plain = tasks
            .iter()
            .all(|task| task.unique.is_none() && task.idempotency.is_none());
        if plain {
            self.insert_batch(connection, tasks, stamps, deadlock)
                .await?;
            return Ok(tasks.iter().map(|task| task.id).collect());
        }
        let mut ids = Vec::with_capacity(tasks.len());
        for (task, by) in tasks.iter().zip(stamps) {
            let admitted = self
                .admit_checked(connection, task, by, On::Store, deadlock)
                .await;
            ids.push(admitted.map_err(|error| match error {
                TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                error => error,
            })?);
        }
        Ok(ids)
    }

    /// 少插了行说明某个 id 已被占用：与逐条接纳遇到不同接纳的同 id 一样按 `IdempotencyConflict` 整批回滚。
    async fn insert_batch<C: ConnectionTrait>(
        &self,
        connection: &C,
        tasks: &[TaskAdmission],
        stamps: &[Stamp],
        deadlock: &AtomicBool,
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
                Err(error) => {
                    super::admission::note_deadlock(&error, deadlock);
                    return Err(self.acquire_or_unavailable(error));
                }
            }
        }
        Ok(())
    }
}
