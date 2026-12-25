use super::{
    FORMAT, SqlTaskStore, TaskAdmission, TaskId, TaskStatus, TaskStoreError, outbox::On, record,
};
use kxed_core::audit::Stamp;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, InsertStatement, LockType, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, SqlErr};
use std::sync::atomic::{AtomicBool, Ordering};

/// MySQL、TiDB 死锁（1213）与 PostgreSQL 序列化冲突的 SQLSTATE 同为 `40001`，PostgreSQL 死锁为 `40P01`。
pub(super) fn note_deadlock(error: &DbErr, deadlock: &AtomicBool) {
    if matches!(
        kxed_core::database::ErrorCause::of(error).code.as_deref(),
        Some("40001" | "40P01")
    ) {
        deadlock.store(true, Ordering::Relaxed);
    }
}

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

    /// 在截止时刻前取得接纳许可与 `READ COMMITTED` 事务（避免 MySQL `REPEATABLE READ` 间隙锁互锁）；开启事务前超时确定未写入。
    /// `COMMIT` 之前的语句失败随事务回滚并报 `Unavailable`，仅 `COMMIT` 失败或超时返回 `CommitUnknown`。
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
            crate::task::storage::backend::commit_unknown(error);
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
        self.admit_checked(connection, task, by, on, &AtomicBool::new(false))
            .await
    }

    pub(super) async fn admit_checked<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        by: &Stamp,
        on: On,
        deadlock: &AtomicBool,
    ) -> Result<TaskId, TaskStoreError> {
        if let Some(unique) = &task.unique {
            if let Some(holder) = self.take_unique(connection, task, unique, by, on).await? {
                return Ok(holder);
            }
        }
        // 先直接尝试插入；仅在命中相同 ID 或幂等键冲突时才清理已过期记录并比对（避免常规路径在 MySQL REPEATABLE READ 事务中引入间隙锁）。
        if self.insert_new(connection, task, by, on, deadlock).await? {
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
            // 同幂等键重提仅解除已过期原记录上的幂等键，原记录保留至 prune 宽限期结束（期间按 expired 读取）。
            let released = Query::update()
                .table(self.records_table())
                .value("idempotency", Option::<String>::None)
                .cond_where(expired.clone())
                .and_where(Expr::col("idempotency").eq(key))
                .and_where(Expr::col("id").ne(task.id.to_string()))
                .to_owned();
            connection.execute(&released).await.map_err(|error| {
                note_deadlock(&error, deadlock);
                on.failed(error, |error| self.acquire_or_unavailable(error))
            })?;
        }
        let replaced = Query::delete()
            .from_table(self.records_table())
            .cond_where(expired)
            .and_where(Expr::col("id").eq(task.id.to_string()))
            .to_owned();
        connection.execute(&replaced).await.map_err(|error| {
            note_deadlock(&error, deadlock);
            on.failed(error, |error| self.acquire_or_unavailable(error))
        })?;
        if self.insert_new(connection, task, by, on, deadlock).await? {
            return Ok(task.id);
        }
        let rows = self
            .read_identity(connection, task, identity, on, deadlock)
            .await?;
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

    /// 撞键后读回占用者。MySQL 快照可能看不到快照后提交或接管的行，须用加锁读取最新版本；
    /// 只按唯一列逐个点查加锁，命中时只锁记录本身，避免 `id OR idempotency` 的范围扫描与并发插入互等。
    async fn read_identity<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        identity: Cond,
        on: On,
        deadlock: &AtomicBool,
    ) -> Result<Vec<sea_orm::QueryResult>, TaskStoreError> {
        let failed = |error: DbErr| {
            note_deadlock(&error, deadlock);
            on.failed(error, |error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(task.id)
            })
        };
        let mysql = connection.get_database_backend() == DbBackend::MySql;
        let Some(key) = task.idempotency.filter(|_| mysql) else {
            let mut query = self.select().cond_where(identity).to_owned();
            if mysql {
                query.lock(LockType::Update);
            }
            return connection.query_all(&query).await.map_err(failed);
        };
        let mut keyed = self
            .select()
            .and_where(Expr::col("idempotency").eq(const_hex::encode(key)))
            .to_owned();
        keyed.lock(LockType::Update);
        let mut rows = connection.query_all(&keyed).await.map_err(failed)?;
        let mut by_id = self
            .select()
            .and_where(Expr::col("id").eq(task.id.to_string()))
            .to_owned();
        if rows.is_empty() {
            by_id.lock(LockType::Update);
        }
        let id = task.id.to_string();
        let keyed_ids = rows
            .iter()
            .map(|row| row.try_get::<String>("", "id"))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        if !keyed_ids.contains(&id) {
            rows.extend(connection.query_all(&by_id).await.map_err(failed)?);
        }
        Ok(rows)
    }

    async fn insert_new<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        by: &Stamp,
        on: On,
        deadlock: &AtomicBool,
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
            note_deadlock(&error, deadlock);
            on.failed(error, |error| {
                // 连接都没取到时语句没有发出，结果确定未写入。
                if matches!(error, DbErr::ConnectionAcquire(_)) {
                    return self.acquire_or_unavailable(error);
                }
                crate::task::storage::backend::commit_unknown(error);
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
        self.audit
            .insert(self.records_table(), &record::COLUMNS, rows)
    }

    /// 立即任务的到期时刻取本机与数据库时钟的较小值，使数据库时钟落后时唤醒领取立即可见、超前时执行端无需额外等待。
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
