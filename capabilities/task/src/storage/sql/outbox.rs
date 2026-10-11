use super::{record, SqlTaskStore, TaskAdmission, TaskId, TaskStoreError, TABLE};
use kxed_core::database::ErrorCause;
use sea_orm::sea_query::{Cond, Expr, ExprTrait};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};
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

/// 作用域内对同一个调用方连接只比对一次库身份：同一次 `emit(..).within(..)` 的多条记录共用一次查询。
/// 连接在整个作用域里被借用、地址不会被另一个连接复用，所以按地址记住比对过的连接是可靠的。
/// `fresh_keys` 表示作用域内的幂等键都由新事件 id 派生、在库里不存在，接纳不必先读回同键记录。
#[doc(hidden)]
pub async fn within_one_transaction<F: Future>(fresh_keys: bool, future: F) -> F::Output {
    let publication = Publication {
        verified: Cell::new(0),
        fresh_keys,
    };
    PUBLICATION.scope(publication, future).await
}

/// 表名不带库与 schema 限定，接纳写进连接按自己的当前库（PostgreSQL 按 search_path）解析到的那张表；
/// 另一个库里残留同名表时插入照样成功，只能比较身份。内存 SQLite 没有文件名，返回 `None`，只靠错误码判定。
async fn identity<C: ConnectionTrait>(connection: &C) -> Result<Option<Arc<str>>, DbErr> {
    let backend = connection.get_database_backend();
    let sql = match backend {
        DbBackend::Postgres => {
            format!("SELECT concat(current_database(), '/', to_regclass('{TABLE}')::oid)")
        }
        DbBackend::MySql => "SELECT DATABASE()".to_owned(),
        _ => "SELECT file FROM pragma_database_list WHERE name = 'main'".to_owned(),
    };
    let row = connection
        .query_one_raw(Statement::from_string(backend, sql))
        .await?;
    let identity = match row {
        Some(row) => row.try_get_by_index::<Option<String>>(0)?,
        None => None,
    };
    Ok(identity
        .filter(|identity| !identity.is_empty())
        .map(Arc::from))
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

/// 缺表、缺 schema 或无权限（SQLite 码 1、SQLSTATE 类 42 与 `3F000`）时语句确定没有执行；
/// 唯一约束、锁等待与断连不在其中，仍按幂等冲突、可重试与结果未知处理。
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
    /// 在调用方的连接或事务里写入一条接纳记录，提交权在调用方：回滚则记录不存在，提交后才可领取。
    /// 方言不同、连接落在别的库上（PostgreSQL 比较库名与表 OID，MySQL 比较当前库，SQLite 比较主库文件），
    /// 或语句因缺表、缺 schema、无权限被拒时返回 `TransactionWrongDatabase`；其余失败报 `Unavailable`。
    pub async fn admit_in<C: ConnectionTrait>(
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
            self.admitted_in(connection, &task).await?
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
        let caller = identity(connection).await.map_err(|error| {
            On::Caller.failed(error, |error| self.acquire_or_unavailable(error))
        })?;
        if let (Some(store), Some(caller)) = (store, &caller) {
            if store != caller {
                tracing::warn!(
                    "Task admission inside the caller's transaction was refused; the transaction is on another database or schema than the Task storage"
                );
                return Err(TaskStoreError::TransactionWrongDatabase);
            }
        }
        Ok(())
    }

    /// 健康检查时就取好：`admit_in` 若在调用方事务占着同一个池的连接时才取，小连接池会等不到连接。
    pub(super) async fn store_identity(&self) -> Result<&Option<Arc<str>>, TaskStoreError> {
        self.identity
            .get_or_try_init(|| identity(&self.database))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    async fn admitted_in<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
    ) -> Result<Option<TaskId>, TaskStoreError> {
        let Some(key) = task.idempotency else {
            return Ok(None);
        };
        let query = self
            .select()
            .and_where(Expr::col("idempotency").eq(const_hex::encode(key)))
            .cond_where(
                Cond::any()
                    .add(Expr::col("state").lt(6_i64))
                    .add(Expr::col("expires").gt(self.now())),
            )
            .to_owned();
        let Some(row) = connection.query_one(&query).await.map_err(|error| {
            On::Caller.failed(error, |error| self.acquire_or_unavailable(error))
        })?
        else {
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
