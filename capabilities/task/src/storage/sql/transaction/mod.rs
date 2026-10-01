use super::driver::Driver;
use super::{SqlTaskStore, TaskStoreError};
use sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, ExecResult,
    IsolationLevel, StatementBuilder, TransactionTrait,
};
use std::future::Future;
use std::ops::Deref;
use std::time::Duration;
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit};
use tokio::time::Instant;

#[cfg(test)]
mod tests;

/// SQLite 的写事务在提交或回滚前一直占用进程内写闸；取消与图读取的事务另带一个控制面闸门许可。
/// 字段按声明顺序析构：事务先排队回滚，许可后交还。
pub(super) struct SqlTransaction {
    transaction: Option<DatabaseTransaction>,
    writer: Option<OwnedMutexGuard<()>>,
    permit: Option<OwnedSemaphorePermit>,
}

impl SqlTransaction {
    pub(super) async fn commit(self) -> Result<(), DbErr> {
        self.end(true).await
    }

    pub(super) async fn rollback(self) -> Result<(), DbErr> {
        self.end(false).await
    }

    /// 取消在提交后还要读一次状态，许可由调用方持有到整个取消结束。
    pub(super) fn take_permit(&mut self) -> Option<OwnedSemaphorePermit> {
        self.permit.take()
    }

    async fn end(mut self, commit: bool) -> Result<(), DbErr> {
        let transaction = self
            .transaction
            .take()
            .expect("transaction stays open until commit, rollback or drop");
        let end = async move {
            if commit {
                transaction.commit().await
            } else {
                transaction.rollback().await
            }
        };
        let Some(writer) = self.writer.take() else {
            return end.await;
        };
        let end = async move {
            let _writer = writer;
            end.await
        };
        detached(end)
            .await
            .unwrap_or_else(|| Err(DbErr::Custom("storage write task cancelled".into())))
    }
}

impl Deref for SqlTransaction {
    type Target = DatabaseTransaction;

    fn deref(&self) -> &DatabaseTransaction {
        self.transaction
            .as_ref()
            .expect("transaction stays open until commit, rollback or drop")
    }
}

/// 调用方放弃时 sqlx 的 SQLite worker 仍会跑完已发出的语句，写锁到回滚完成才释放：写闸随回滚留在独立任务里。
impl Drop for SqlTransaction {
    fn drop(&mut self) {
        let (Some(transaction), Some(writer)) = (self.transaction.take(), self.writer.take())
        else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let permit = self.permit.take();
        runtime.spawn(async move {
            if let Err(error) = transaction.rollback().await {
                tracing::warn!(%error, "abandoned SQLite Task transaction failed to roll back");
            }
            drop((writer, permit));
        });
    }
}

impl SqlTaskStore {
    pub(super) async fn begin_transaction(&self) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_with(None, None).await
    }

    pub(super) async fn begin_with(
        &self,
        isolation: Option<IsolationLevel>,
        deadline: Option<Instant>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_config(isolation, None, deadline, None).await
    }

    /// 许可随 BEGIN 进入独立任务：调用方放弃后仍在排队的 BEGIN 继续计入闸门。
    pub(super) async fn begin_gated(
        &self,
        permit: Option<OwnedSemaphorePermit>,
        deadline: Option<Instant>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_config(None, None, deadline, permit).await
    }

    /// 闸门在排队等许可时才计入调用方的期限；工作 future 在拿到许可前不会被 poll。
    /// 工作内部不能再取许可：闸门只有 1 个许可时会永远等待。
    pub(super) fn gated<'a, T: Send + 'a>(
        &'a self,
        work: impl Future<Output = T> + Send + 'a,
    ) -> crate::TaskFuture<'a, T> {
        Box::pin(async move {
            let _permit = self.control_permit().await;
            work.await
        })
    }

    pub(super) fn background<'a, T: Send + 'a>(
        &'a self,
        work: impl Future<Output = T> + Send + 'a,
    ) -> crate::TaskFuture<'a, T> {
        Box::pin(async move {
            let _permit = self.background_permit().await;
            work.await
        })
    }

    pub(super) async fn control_permit(&self) -> Option<OwnedSemaphorePermit> {
        let gate = self.control_gate.clone()?;
        gate.acquire_owned().await.ok()
    }

    pub(super) async fn background_permit(&self) -> Option<OwnedSemaphorePermit> {
        if !self.gate_background {
            return None;
        }
        self.control_permit().await
    }

    /// 多条语句读同一提交点，不取行锁；控制面许可随事务持有到结束。SQLite 用 WAL 读事务取快照，
    /// 不进进程内写闸、不写行也不 fsync，高频轮询不会排在写入之前占住写闸。
    pub(super) async fn begin_read(&self) -> Result<SqlTransaction, TaskStoreError> {
        let permit = self.background_permit().await;
        if self.driver.row_locks() {
            let access = self
                .driver
                .read_only_transactions()
                .then_some(AccessMode::ReadOnly);
            return self
                .begin_config(Some(IsolationLevel::RepeatableRead), access, None, permit)
                .await;
        }
        let (transaction, permit) =
            begin_detached(&self.database, None, None, self.begin_limit, None, permit).await?;
        Ok(SqlTransaction {
            transaction: Some(transaction),
            writer: None,
            permit,
        })
    }

    async fn begin_config(
        &self,
        isolation: Option<IsolationLevel>,
        access: Option<AccessMode>,
        deadline: Option<Instant>,
        permit: Option<OwnedSemaphorePermit>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        let writer = self.writer().await;
        let limit = self.begin_limit;
        let (transaction, permit) =
            begin_detached(&self.database, isolation, access, limit, deadline, permit).await?;
        let limits = self
            .driver
            .session_limits()
            .filter(|_| !self.sessions_limited);
        Ok(SqlTransaction {
            transaction: Some(limit_waits(transaction, limits).await?),
            writer,
            permit,
        })
    }

    /// SQLite 的 sqlx worker 在调用方放弃后仍把语句跑完，写锁到那时才释放。写闸跟语句一起留在独立任务里，
    /// 否则下一批 group commit 的 BEGIN IMMEDIATE 撞上仍被占用的写锁，在 busy handler 里等到超时。
    pub(super) async fn execute_write<S: StatementBuilder>(
        &self,
        statement: &S,
    ) -> Result<ExecResult, DbErr> {
        let Some(writer) = self.writer().await else {
            return self.database.execute(statement).await;
        };
        let statement = self.database.get_database_backend().build(statement);
        let database = self.database.clone();
        let write = async move {
            let _writer = writer;
            database.execute_raw(statement).await
        };
        detached(write)
            .await
            .unwrap_or_else(|| Err(DbErr::Custom("storage write task cancelled".into())))
    }
}

/// 期限前没拿到事务时一条语句都还没发出，到期一律是确定未写入的 `Overloaded`。
/// 独立任务按同一期限截断 BEGIN，可能先以自己的错误结束，所以按时刻而不是按错误种类判定。
pub(super) async fn begun_before(
    deadline: Instant,
    begin: impl Future<Output = Result<SqlTransaction, TaskStoreError>>,
) -> Result<SqlTransaction, TaskStoreError> {
    match tokio::time::timeout_at(deadline, begin).await {
        Ok(begun) if Instant::now() < deadline => begun,
        _ => Err(TaskStoreError::Overloaded),
    }
}

pub(super) async fn begin(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let (transaction, _) = begin_detached(database, None, None, None, None, None).await?;
    limit_waits(transaction, driver.session_limits()).await
}

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池：MySQL 之后的读停在旧快照，写不提交。
/// 独立任务让调用方离开后 BEGIN 仍能完成并排队回滚；期限见 `begin_within`。
async fn begin_detached(
    database: &DatabaseConnection,
    isolation: Option<IsolationLevel>,
    access: Option<AccessMode>,
    limit: Option<Duration>,
    deadline: Option<Instant>,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<(DatabaseTransaction, Option<OwnedSemaphorePermit>), TaskStoreError> {
    let begin = begin_within(database.clone(), isolation, access, limit, deadline);
    detached(async move { begin.await.map(|transaction| (transaction, permit)) })
        .await
        .unwrap_or(Err(TaskStoreError::Unavailable))
}

/// `limit` 只给回池时会关掉这类连接的自建池：黑洞连接上的 BEGIN 在期限后交还名额，调用方放弃后也不再占着 sqlx 的公平队列。
/// 注入池回池时没有同样的清理，截断 BEGIN 会让连接带着事务回池，只能等它完成，调用方期限在这里不生效。
async fn begin_within(
    database: DatabaseConnection,
    isolation: Option<IsolationLevel>,
    access: Option<AccessMode>,
    limit: Option<Duration>,
    deadline: Option<Instant>,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let begin = database.begin_with_config(isolation, access);
    let Some(limit) = limit else {
        return begin.await.map_err(crate::storage::backend::unavailable);
    };
    let until = Instant::now() + limit;
    let stop = deadline.map_or(until, |deadline| deadline.min(until));
    match tokio::time::timeout_at(stop, begin).await {
        Ok(begun) => begun.map_err(crate::storage::backend::unavailable),
        Err(_) if stop < until => Err(TaskStoreError::Overloaded),
        Err(elapsed) => Err(crate::storage::backend::unavailable(elapsed)),
    }
}

/// 独立任务 panic 时在调用方重新抛出；runtime 关闭取消了任务时返回 `None`。
async fn detached<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Option<T> {
    match tokio::spawn(work).await {
        Ok(done) => Some(done),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => None,
    }
}

async fn limit_waits(
    transaction: DatabaseTransaction,
    limits: Option<&'static str>,
) -> Result<DatabaseTransaction, TaskStoreError> {
    // 租约无法释放被暂停进程持有的行锁，必须由数据库终止空闲事务。
    if let Some(statement) = limits {
        transaction
            .execute_unprepared(statement)
            .await
            .map_err(crate::storage::backend::unavailable)?;
    }
    Ok(transaction)
}
