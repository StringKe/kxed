use super::{SqlTaskStore, TaskAdmission, TaskId, TaskStoreError, record};
use kxed_core::database::{ErrorCause, same_table, table_identity};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, LockType};
use sea_orm::{ConnectionTrait, DbBackend, DbErr};
use std::cell::Cell;
use std::future::Future;
use std::sync::Arc;

struct Publication {
    verified: Cell<usize>,
    fresh_keys: bool,
}

tokio::task_local! {
    static PUBLICATION: Publication;
}

/// 在作用域内对同一借用连接仅核对一次目标库身份（供同一次 `emit(..).within(..)` 复用）；`fresh_keys` 为 `true` 时表明幂等键由新事件派生，跳过同键预读。
#[doc(hidden)]
pub async fn within_one_transaction<F: Future>(fresh_keys: bool, future: F) -> F::Output {
    let publication = Publication {
        verified: Cell::new(0),
        fresh_keys,
    };
    PUBLICATION.scope(publication, future).await
}

/// 读取不带库与 schema 限定的任务表物理身份以防范跨库同名表误写；内存 SQLite 无文件名返回 `None`，仅凭错误码判定。
async fn identity<C: ConnectionTrait>(
    connection: &C,
    table: &str,
) -> Result<Option<Arc<str>>, DbErr> {
    Ok(table_identity(connection, table).await?.map(Arc::from))
}

/// 接纳语句在谁的连接上执行：只有调用方事务里被拒的语句说明事务开在别的库上。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum On {
    Store,
    Caller,
}

impl On {
    pub(super) fn failed(
        self,
        error: DbErr,
        otherwise: impl FnOnce(DbErr) -> TaskStoreError,
    ) -> TaskStoreError {
        if self == Self::Caller && wrong_database(&error) {
            return TaskStoreError::TransactionWrongDatabase;
        }
        otherwise(error)
    }
}

/// 识别缺表、缺 schema 或无权限错误（SQLite 码 1、SQLSTATE 42 类与 `3F000`）为确定未执行；唯一约束、锁等待与断连仍按原分类处理。
fn wrong_database(error: &DbErr) -> bool {
    let cause = ErrorCause::of(error);
    let missing = matches!(cause.code.as_deref(), Some("1" | "3F000"))
        || cause
            .code
            .as_deref()
            .is_some_and(|code| code.starts_with("42"));
    if cause.kind != "database" || cause.connection || cause.transient || !missing {
        return false;
    }
    tracing::warn!(
        code = cause.code.as_deref(),
        "Task admission inside the caller's transaction was rejected; the transaction is not on the Task storage database"
    );
    true
}

impl SqlTaskStore {
    /// 在调用方连接或事务内写入接纳记录（随调用方事务一同提交或回滚）；方言不符、连接指向其他库或因缺表无权限被拒时返回 `TransactionWrongDatabase`。
    pub async fn admit_within<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: TaskAdmission,
    ) -> Result<TaskId, TaskStoreError> {
        Box::pin(self.admit_within_inner(connection, task)).await
    }

    async fn admit_within_inner<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: TaskAdmission,
    ) -> Result<TaskId, TaskStoreError> {
        if connection.get_database_backend() != super::backend(&self.database)? {
            return Err(TaskStoreError::TransactionWrongDatabase);
        }
        let address = std::ptr::from_ref(connection).cast::<()>().addr();
        let verified = PUBLICATION.try_with(|scope| scope.verified.get() == address);
        if !verified.unwrap_or(false) {
            self.verify_caller(connection).await?;
            let _ = PUBLICATION.try_with(|scope| scope.verified.set(address));
        }
        task.validate()?;
        let by = self.audit.stamp(&task.actor)?;
        // 调用方给的幂等键可能在同一事务里重复提交，先读回已写的行：再插一次会撞唯一索引，PostgreSQL 会因此中止调用方的事务。
        let fresh = PUBLICATION
            .try_with(|scope| scope.fresh_keys)
            .unwrap_or(false);
        let existing = if fresh {
            None
        } else {
            self.admitted_within(connection, &task).await?
        };
        if let Some(existing) = existing {
            return Ok(existing);
        }
        self.admit_on(connection, &task, &by, On::Caller)
            .await
            .map_err(|error| match error {
                TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                error => error,
            })
    }

    async fn verify_caller<C: ConnectionTrait>(
        &self,
        connection: &C,
    ) -> Result<(), TaskStoreError> {
        let store = self.store_identity().await?;
        let same = same_table(
            connection,
            &self.table_state.tables.records,
            store.as_deref(),
        )
        .await
        .map_err(|error| On::Caller.failed(error, |error| self.acquire_or_unavailable(error)))?;
        if !same {
            tracing::warn!(
                "Task admission inside the caller's transaction was refused; the transaction is on another database or schema than the Task storage"
            );
            return Err(TaskStoreError::TransactionWrongDatabase);
        }
        Ok(())
    }

    /// 健康检查时就取好：`admit_within` 若在调用方事务占着同一个池的连接时才取，小连接池会等不到连接。
    pub(super) async fn store_identity(&self) -> Result<&Option<Arc<str>>, TaskStoreError> {
        self.table_state
            .identity
            .get_or_try_init(|| identity(&self.database, &self.table_state.tables.records))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    async fn admitted_within<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
    ) -> Result<Option<TaskId>, TaskStoreError> {
        let Some(key) = task.idempotency else {
            return Ok(None);
        };
        let mut query = self
            .select()
            .and_where(Expr::col("idempotency").eq(const_hex::encode(key)))
            .cond_where(
                Cond::any()
                    .add(Expr::col("state").lt(6_i64))
                    .add(Expr::col("expires").gt(self.now())),
            )
            .to_owned();
        let failed = |error| On::Caller.failed(error, |error| self.acquire_or_unavailable(error));
        let mut found = connection.query_one(&query).await.map_err(failed)?;
        if found.is_some() && connection.get_database_backend() == DbBackend::MySql {
            // 快照中的键可能已被接管。只在命中后锁定复核，避免为新键取得间隙锁。
            query.lock(LockType::Update);
            found = connection.query_one(&query).await.map_err(failed)?;
        }
        let Some(row) = found else {
            return Ok(None);
        };
        let stored = record::decode(row, self.audit)?;
        if stored.admission.task_type != task.task_type
            || stored.admission.fingerprint != task.fingerprint
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        Ok(Some(stored.admission.id))
    }
}
