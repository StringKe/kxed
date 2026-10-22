use super::{
    outbox::On, record, SqlTaskStore, TaskAdmission, TaskId, TaskStatus, TaskStoreError, FORMAT,
    TABLE,
};
use kxed_core::audit::Stamp;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, InsertStatement, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbErr, SqlErr};

impl SqlTaskStore {
    pub(super) async fn admit_record(
        &self,
        task: TaskAdmission,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<TaskId, TaskStoreError> {
        task.validate()?;
        // 插入冲突后会先清理过期记录，操作者必须在任何写入前校验。
        let by = self.audit.stamp(&task.actor)?;
        // 唯一键行与记录必须同成同败，带唯一键的接纳总在自己的事务里写，不进 group commit 批次。
        let unique = task.unique.is_some();
        match self.driver.group() {
            Some(group) if !unique => self.grouped_admit(group, task, by, deadline).await,
            _ => match deadline {
                None if unique => self.admit_alone(&task, &by).await,
                None => self.admit_on(&self.database, &task, &by, On::Store).await,
                Some(deadline) => self.admit_before(&task, &by, deadline).await,
            },
        }
    }

    /// 先在期限内取到接纳许可、连接并开事务，这一段到期时语句还没发出，确定未写入；许可随事务持有到结束。
    /// 事务用 READ COMMITTED：MySQL 的 REPEATABLE READ 会把清理与插入的间隙锁持有到提交，并发接纳互相死锁。
    /// COMMIT 前的语句失败随事务回滚，确定未写入，返回 `Unavailable`；只有 COMMIT 失败与期限到期结果未知。
    async fn admit_before(
        &self,
        task: &TaskAdmission,
        by: &Stamp,
        deadline: tokio::time::Instant,
    ) -> Result<TaskId, TaskStoreError> {
        let id = task.id;
        let permit = match &self.admission_gate {
            None => None,
            Some(gate) => tokio::time::timeout_at(deadline, gate.clone().acquire_owned())
                .await
                .map_err(|_| TaskStoreError::Overloaded)?
                .ok(),
        };
        let begin = self.begin_gated(permit, Some(deadline));
        let transaction = super::transaction::begun_before(deadline, begin).await?;
        tokio::time::timeout_at(deadline, self.admit_committed(transaction, task, by))
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
    }

    /// 整批在一个事务里依次接纳，任一条失败时事务回滚、一条都不留；期限与结论未知的判定同 `admit_before`。
    pub(super) async fn admit_records(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let Some(first) = tasks.first().map(|task| task.id) else {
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
        let admit = async {
            let mut ids = Vec::with_capacity(tasks.len());
            for (task, by) in tasks.iter().zip(&stamps) {
                let admitted = self.admit_on(&*transaction, task, by, On::Store).await;
                ids.push(admitted.map_err(|error| match error {
                    TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                    error => error,
                })?);
            }
            transaction.commit().await.map_err(|error| {
                crate::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(first)
            })?;
            Ok(ids)
        };
        tokio::time::timeout_at(deadline, admit)
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(first)))
    }

    /// group commit 批次回滚后单独重做一条接纳，事务与 `admit_before` 相同，没有期限。
    pub(super) async fn admit_alone(
        &self,
        task: &TaskAdmission,
        by: &Stamp,
    ) -> Result<TaskId, TaskStoreError> {
        let transaction = self.begin_locked_read().await?;
        self.admit_committed(transaction, task, by).await
    }

    async fn admit_committed(
        &self,
        transaction: super::transaction::SqlTransaction,
        task: &TaskAdmission,
        by: &Stamp,
    ) -> Result<TaskId, TaskStoreError> {
        let admitted = self
            .admit_on(&*transaction, task, by, On::Store)
            .await
            .map_err(|error| match error {
                TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                error => error,
            })?;
        transaction.commit().await.map_err(|error| {
            crate::storage::backend::commit_unknown(error);
            TaskStoreError::CommitUnknown(task.id)
        })?;
        Ok(admitted)
    }

    pub(super) async fn admit_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        by: &Stamp,
        on: On,
    ) -> Result<TaskId, TaskStoreError> {
        if let Some(unique) = &task.unique {
            if let Some(holder) = self.take_unique(connection, unique, task.id, on).await? {
                return Ok(holder);
            }
        }
        // 先直接插入；只有与已有 id 或幂等键冲突时，才清理过期记录并比对。
        // 清理在 MySQL 调用方的 REPEATABLE READ 事务里会对不存在的键取间隙锁，放在常见路径上并发接纳会互相死锁。
        if self.insert_new(connection, task, by, on).await? {
            return Ok(task.id);
        }
        let mut identity = Cond::any().add(Expr::col("id").eq(task.id.to_string()));
        let expired = Cond::all()
            .add(self.scope())
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::col("state").is_in(super::record::TERMINAL_STATES))
            .add(Expr::col("expires").lte(self.now()))
            .add(Expr::exists(self.graph_child_link()).not());
        if let Some(key) = task.idempotency {
            let key = const_hex::encode(key);
            identity = identity.add(Expr::col("idempotency").eq(key.clone()));
            // 同键重提只解除旧记录的幂等键；旧记录留到 prune 的宽限期结束，读方在此之前看到 expired 而不是 absent。
            let released = Query::update()
                .table(TABLE)
                .value("idempotency", Option::<String>::None)
                .cond_where(expired.clone())
                .and_where(Expr::col("idempotency").eq(key))
                .and_where(Expr::col("id").ne(task.id.to_string()))
                .to_owned();
            connection
                .execute(&released)
                .await
                .map_err(|error| on.failed(error, |error| self.acquire_or_unavailable(error)))?;
        }
        let replaced = Query::delete()
            .from_table(TABLE)
            .cond_where(expired)
            .and_where(Expr::col("id").eq(task.id.to_string()))
            .to_owned();
        connection
            .execute(&replaced)
            .await
            .map_err(|error| on.failed(error, |error| self.acquire_or_unavailable(error)))?;
        if self.insert_new(connection, task, by, on).await? {
            return Ok(task.id);
        }
        let query = self.select().cond_where(identity).to_owned();
        let rows = connection.query_all(&query).await.map_err(|error| {
            on.failed(error, |error| {
                crate::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(task.id)
            })
        })?;
        if rows.len() != 1 {
            return Err(if rows.is_empty() {
                TaskStoreError::CommitUnknown(task.id)
            } else {
                TaskStoreError::IdempotencyConflict
            });
        }
        let stored = record::decode(
            rows.into_iter()
                .next()
                .ok_or(TaskStoreError::CommitUnknown(task.id))?,
            self.audit,
        )?;
        if stored.admission.task_type != task.task_type
            || stored.admission.fingerprint != task.fingerprint
            || stored.admission.idempotency != task.idempotency
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        Ok(stored.admission.id)
    }

    async fn insert_new<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        by: &Stamp,
        on: On,
    ) -> Result<bool, TaskStoreError> {
        let mut statement = self.insert_task(task, *uuid::Uuid::new_v4().as_bytes(), by)?;
        let plain = self.driver.inserts_plain();
        if !plain {
            statement.on_conflict(OnConflict::new().do_nothing_on(["id"]).to_owned());
        }
        let executed = connection.execute(&statement).await;
        let duplicate =
            |error: &DbErr| matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_)));
        if plain && executed.as_ref().is_err_and(duplicate) {
            return Ok(false);
        }
        let outcome = executed.map_err(|error| {
            on.failed(error, |error| {
                // 连接都没取到时语句没有发出，结果确定未写入。
                if matches!(error, DbErr::ConnectionAcquire(_)) {
                    return self.acquire_or_unavailable(error);
                }
                crate::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(task.id)
            })
        })?;
        Ok(outcome.rows_affected() == 1)
    }

    pub(super) fn insert_task(
        &self,
        task: &TaskAdmission,
        incarnation: [u8; 16],
        by: &Stamp,
    ) -> Result<InsertStatement, TaskStoreError> {
        self.insert_tasks([(task, incarnation, by)])
    }

    /// `by` 是调用方由 `TaskAdmission.actor` 转换的写入者，created_* 与 updated_* 都取它，存储层不读取当前作用域。
    pub(super) fn insert_tasks<'a>(
        &self,
        tasks: impl IntoIterator<Item = (&'a TaskAdmission, [u8; 16], &'a Stamp)>,
    ) -> Result<InsertStatement, TaskStoreError> {
        let rows = tasks.into_iter().map(|(task, incarnation, by)| {
            (
                Vec::from(self.task_values(task, incarnation)),
                self.audit.by(by),
            )
        });
        self.audit.insert(TABLE, &record::COLUMNS, rows)
    }

    /// 立即任务的 due 取本机与数据库时钟的较小者：领取按数据库时钟判断到期，数据库落后时接纳后的唤醒领取仍能读到它，
    /// 数据库超前时保留本机值，执行端不会按本机时钟把它当成未来任务再等一次。
    fn admitted_due(&self, task: &TaskAdmission) -> Expr {
        if task.scheduled {
            return Expr::val(task.due_unix_ms);
        }
        Expr::case(self.now().lt(task.due_unix_ms), self.now())
            .finally(task.due_unix_ms)
            .into()
    }

    fn task_values(
        &self,
        task: &TaskAdmission,
        incarnation: [u8; 16],
    ) -> [Expr; record::COLUMNS.len()] {
        let status = if task.scheduled {
            TaskStatus::Scheduled
        } else {
            TaskStatus::Queued
        };
        let (exclusive_key, exclusive_mode) = record::exclusive_values(task.exclusive.as_ref());
        [
            task.id.to_string().into(),
            const_hex::encode(incarnation).into(),
            FORMAT.into(),
            super::condition::key_column(task.task_type.kind).into(),
            task.task_type.name.clone().into(),
            i64::from(task.task_type.version).into(),
            task.input.to_vec().into(),
            self.admitted_due(task),
            i64::from(task.scheduled).into(),
            record::code(status).into(),
            task.idempotency.map(const_hex::encode).into(),
            const_hex::encode(task.fingerprint).into(),
            0_i64.into(),
            Option::<String>::None.into(),
            0_i64.into(),
            Option::<Vec<u8>>::None.into(),
            0_i64.into(),
            self.namespace.clone().into(),
            i64::from(task.priority.code()).into(),
            record::trace_value(task.trace).into(),
            exclusive_key.into(),
            exclusive_mode.into(),
        ]
    }
}
