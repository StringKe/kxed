use super::driver::Driver;
use super::{SqlTaskStore, TaskStoreError};
use detached::{detached, detached_with_grace};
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
mod admission_tests;
mod detached;
#[cfg(all(test, feature = "storage-sqlite"))]
mod gate_tests;
#[cfg(test)]
mod tests;

/// SQLite 的写事务在提交或回滚前一直占用进程内写闸；取消与图读取的事务另带一个控制面闸门许可。
/// 写闸与许可都等事务在数据库上结束才交还，调用方放弃时随回滚留在独立任务里。
pub(super) struct SqlTransaction {
    transaction: Option<DatabaseTransaction>,
    writer: Option<OwnedMutexGuard<()>>,
    permit: Option<OwnedSemaphorePermit>,
    grace: Option<Duration>,
}

impl SqlTransaction {
    pub(super) async fn commit(self) -> Result<(), DbErr> {
        self.end(true).await.map(drop)
    }

    pub(super) async fn rollback(self) -> Result<(), DbErr> {
        self.end(false).await.map(drop)
    }

    /// 取消在提交后还要读一次状态：提交结束后许可交回调用方，留给尾读。
    pub(super) async fn commit_keeping_permit(self) -> Result<Option<OwnedSemaphorePermit>, DbErr> {
        self.end(true).await
    }

    async fn end(mut self, commit: bool) -> Result<Option<OwnedSemaphorePermit>, DbErr> {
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
        if self.writer.is_none() && self.permit.is_none() {
            return end.await.map(|()| None);
        }
        let (writer, permit) = (self.writer.take(), self.permit.take());
        let end = async move {
            let _writer = writer;
            end.await.map(|()| permit)
        };
        detached_with_grace(end, self.grace)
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

/// 调用方放弃时已发出的语句仍在数据库上跑完，连接到回滚完成才空出：写闸与许可随回滚留在独立任务里。
impl Drop for SqlTransaction {
    fn drop(&mut self) {
        let Some(transaction) = self.transaction.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let held = (self.writer.take(), self.permit.take());
        let grace = self.grace;
        runtime.spawn(async move {
            let rollback = transaction.rollback();
            let rolled_back = match grace {
                Some(grace) => tokio::time::timeout(grace, rollback)
                    .await
                    .unwrap_or_else(|_| Err(DbErr::Custom("rollback timed out".into()))),
                None => rollback.await,
            };
            if let Err(error) = rolled_back {
                tracing::warn!(%error, "abandoned Task transaction failed to roll back");
            }
            drop(held);
        });
    }
}

impl SqlTaskStore {
    pub(super) async fn begin_transaction(&self) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_with(None, None).await
    }

    pub(super) async fn begin_locked_read(&self) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_with(self.driver.locked_read_isolation(), None)
            .await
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
        self.begin_config(self.driver.locked_read_isolation(), None, deadline, permit)
            .await
    }

    /// 闸门在排队等许可时才计入调用方的期限；工作在拿到许可后才构造。
    /// 工作内部不能再取许可：闸门只有 1 个许可时会永远等待。
    pub(super) fn gated<T, F>(
        &self,
        work: impl FnOnce(SqlTaskStore) -> F + Send + 'static,
    ) -> crate::TaskFuture<'_, Result<T, TaskStoreError>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        Box::pin(async move {
            let permit = self.control_permit().await;
            self.with_permit(permit, work).await
        })
    }

    pub(super) fn background<T, F>(
        &self,
        work: impl FnOnce(SqlTaskStore) -> F + Send + 'static,
    ) -> crate::TaskFuture<'_, Result<T, TaskStoreError>>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        Box::pin(async move {
            let permit = self.background_permit().await;
            self.with_permit(permit, work).await
        })
    }

    /// 带许可的工作在独立任务里跑完才交还许可：调用方放弃后语句仍占着连接，许可要一直计入闸门。
    pub(super) async fn with_permit<T, F>(
        &self,
        permit: Option<OwnedSemaphorePermit>,
        work: impl FnOnce(SqlTaskStore) -> F,
    ) -> Result<T, TaskStoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        let work = work(self.clone());
        let Some(permit) = permit else {
            return work.await;
        };
        self.detach(async move {
            let _permit = permit;
            work.await
        })
        .await
    }

    /// 调用方期限到了只停止等待，事务体在独立任务里继续到提交；重试靠 fence 读到已提交的结果。
    pub(super) async fn detach<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    ) -> Result<T, TaskStoreError> {
        detached_with_grace(work, self.begin_limit)
            .await
            .unwrap_or(Err(TaskStoreError::Unavailable))
    }

    pub(super) async fn control_permit(&self) -> Option<OwnedSemaphorePermit> {
        self.control_gate.as_ref()?.foreground().await
    }

    pub(super) async fn background_permit(&self) -> Option<OwnedSemaphorePermit> {
        if !self.gate_background {
            return None;
        }
        self.control_gate.as_ref()?.background().await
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
        begin_detached(&self.database, None, None, self.begin_limit, None, permit).await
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
        let mut begun =
            begin_detached(&self.database, isolation, access, limit, deadline, permit).await?;
        begun.writer = writer;
        let limits = self
            .driver
            .session_limits()
            .filter(|_| !self.sessions_limited);
        limit_waits(&begun, limits).await?;
        Ok(begun)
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
    let mut begun = begin_detached(database, None, None, None, None, None).await?;
    limit_waits(&begun, driver.session_limits()).await?;
    Ok(begun
        .transaction
        .take()
        .expect("transaction stays open until commit, rollback or drop"))
}

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池：MySQL 之后的读停在旧快照，写不提交。
/// 独立任务让调用方离开后 BEGIN 仍能完成并带着许可回滚；期限见 `begin_within`。
async fn begin_detached(
    database: &DatabaseConnection,
    isolation: Option<IsolationLevel>,
    access: Option<AccessMode>,
    limit: Option<Duration>,
    deadline: Option<Instant>,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<SqlTransaction, TaskStoreError> {
    let begin = begin_within(database.clone(), isolation, access, limit, deadline);
    let begun = async move {
        begin.await.map(|transaction| SqlTransaction {
            transaction: Some(transaction),
            writer: None,
            permit,
            grace: limit,
        })
    };
    detached(begun)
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

async fn limit_waits(
    transaction: &DatabaseTransaction,
    limits: Option<&'static str>,
) -> Result<(), TaskStoreError> {
    // 租约无法释放被暂停进程持有的行锁，必须由数据库终止空闲事务。
    if let Some(statement) = limits {
        transaction
            .execute_unprepared(statement)
            .await
            .map_err(crate::storage::backend::unavailable)?;
    }
    Ok(())
}
