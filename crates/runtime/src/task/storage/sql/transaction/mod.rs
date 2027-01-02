use super::driver::Driver;
use super::{SqlTaskStore, TaskStoreError};
pub(super) use detached::Cutoff;
use detached::{detached, detached_until};
use sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, ExecResult,
    IsolationLevel, SqliteTransactionMode, StatementBuilder, TransactionOptions, TransactionTrait,
};
use std::future::Future;
use std::ops::Deref;
use std::time::Duration;
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit};
use tokio::time::Instant;

mod detached;
mod permit;
#[cfg(test)]
mod tests;

/// SQLite 写事务持有进程内写闸至结束，取消与图读取事务携带控制面许可；调用方放弃时写闸与许可随回滚保留在独立任务中直至数据库完成。
pub(super) struct SqlTransaction {
    transaction: Option<DatabaseTransaction>,
    writer: Option<OwnedMutexGuard<()>>,
    permit: Option<OwnedSemaphorePermit>,
    grace: Option<Duration>,
    pub(super) cutoff: Cutoff,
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
        detached_until(end, self.grace, self.cutoff.clone())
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
        let (grace, cutoff) = (self.grace, self.cutoff.clone());
        runtime.spawn(async move {
            let rollback = transaction.rollback();
            let rolled_back = match grace {
                Some(grace) => tokio::time::timeout_at(cutoff.after(grace), rollback)
                    .await
                    .unwrap_or_else(|_| Err(DbErr::Custom("rollback timed out".into()))),
                None => rollback.await,
            };
            if let Err(error) = rolled_back {
                let cause = kxed_core::database::ErrorCause::of(&error);
                tracing::warn!(
                    kind = cause.kind,
                    code = cause.code.as_deref(),
                    "abandoned Task transaction failed to roll back"
                );
            }
            drop(held);
        });
    }
}

impl SqlTaskStore {
    pub(super) async fn begin_transaction(&self) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_transaction_until(Cutoff::default()).await
    }

    pub(super) async fn begin_locked_read(&self) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_locked_read_until(Cutoff::default()).await
    }

    pub(super) async fn begin_transaction_until(
        &self,
        cutoff: Cutoff,
    ) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_config(None, None, None, None, cutoff).await
    }

    pub(super) async fn begin_locked_read_until(
        &self,
        cutoff: Cutoff,
    ) -> Result<SqlTransaction, TaskStoreError> {
        let isolation = self.driver.locked_read_isolation();
        self.begin_config(isolation, None, None, None, cutoff).await
    }

    /// 许可随 BEGIN 进入独立任务：调用方放弃后仍在排队的 BEGIN 继续计入闸门。
    pub(super) async fn begin_gated(
        &self,
        permit: Option<OwnedSemaphorePermit>,
        deadline: Option<Instant>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        let isolation = self.driver.locked_read_isolation();
        self.begin_config(isolation, None, deadline, permit, Cutoff::default())
            .await
    }

    /// 调用方期限到了只停止等待，事务体在独立任务里继续到提交；重试靠 fence 读到已提交的结果。
    pub(super) fn detach<T, F>(
        &self,
        work: impl FnOnce(Cutoff) -> F,
    ) -> impl Future<Output = Result<T, TaskStoreError>> + Send + 'static
    where
        T: Send + 'static,
        F: Future<Output = Result<T, TaskStoreError>> + Send + 'static,
    {
        let cutoff = Cutoff::default();
        self.detach_until(work(cutoff.clone()), cutoff)
    }

    /// 事务体带着事务续跑时传入事务的 `cutoff`：放弃后事务体、提交、回滚合计只续跑一个 `begin_limit`。
    pub(super) fn detach_until<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, TaskStoreError>> + Send + 'static,
        cutoff: Cutoff,
    ) -> impl Future<Output = Result<T, TaskStoreError>> + Send + 'static {
        let work = Box::pin(work);
        let limit = self.begin_limit;
        async move {
            detached_until(work, limit, cutoff)
                .await
                .unwrap_or(Err(TaskStoreError::Unavailable))
        }
    }

    /// 在控制面许可下开启一致性快照读事务（不加行锁）；SQLite 使用 WAL 读事务直接读取快照，不经进程内写闸且无 fsync。
    pub(super) async fn begin_read(&self) -> Result<SqlTransaction, TaskStoreError> {
        let permit = self.background_permit().await;
        if self.driver.row_locks() {
            let access = self
                .driver
                .read_only_transactions()
                .then_some(AccessMode::ReadOnly);
            let isolation = self.driver.snapshot_read_isolation();
            return self
                .begin_config(isolation, access, None, permit, Cutoff::default())
                .await;
        }
        let (limit, cutoff) = (self.begin_limit, Cutoff::default());
        let options = TransactionOptions::default();
        begin_detached(&self.database, options, limit, None, permit, cutoff).await
    }

    async fn begin_config(
        &self,
        isolation: Option<IsolationLevel>,
        access: Option<AccessMode>,
        deadline: Option<Instant>,
        permit: Option<OwnedSemaphorePermit>,
        cutoff: Cutoff,
    ) -> Result<SqlTransaction, TaskStoreError> {
        let writer = self.serial_writer().await;
        let (database, limit) = (&self.database, self.begin_limit);
        let options = TransactionOptions {
            isolation_level: isolation,
            access_mode: access,
            sqlite_transaction_mode: write_mode(self.driver.as_ref()),
        };
        let mut begun = begin_detached(database, options, limit, deadline, permit, cutoff).await?;
        begun.writer = writer;
        let limits = self
            .driver
            .session_limits()
            .filter(|_| !self.sessions_limited);
        limit_waits(&begun, limits).await?;
        Ok(begun)
    }

    /// SQLite worker 在调用方放弃后仍会跑完已投递语句；将进程内写闸与语句一同留在独立任务中直至完成，避免后续 `BEGIN IMMEDIATE` 撞上写锁。
    pub(super) async fn execute_write<S: StatementBuilder>(
        &self,
        statement: &S,
    ) -> Result<ExecResult, DbErr> {
        let Some(writer) = self.serial_writer().await else {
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

/// 截止时刻前未取得事务说明语句尚未发出，超时统一返回确定未写入的 `Overloaded`（按时刻而非子任务错误类型判定）。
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
    let options = TransactionOptions {
        sqlite_transaction_mode: write_mode(driver),
        ..TransactionOptions::default()
    };
    let mut begun = begin_detached(database, options, None, None, None, Cutoff::default()).await?;
    limit_waits(&begun, driver.session_limits()).await?;
    Ok(begun
        .transaction
        .take()
        .expect("transaction stays open until commit, rollback or drop"))
}

/// 与业务连接共用一个 SQLite 文件时，DEFERRED 事务读后升级写锁会直接 BUSY，不进 busy handler 排队。
fn write_mode(driver: &dyn Driver) -> Option<SqliteTransactionMode> {
    (!driver.row_locks()).then_some(SqliteTransactionMode::Immediate)
}

/// 在独立任务内执行 `BEGIN` 以防回复前被取消导致 sqlx 漏计事务深度（避免连接携残留事务回池使后续读取停留在初始快照或写入未提交）。
async fn begin_detached(
    database: &DatabaseConnection,
    options: TransactionOptions,
    limit: Option<Duration>,
    deadline: Option<Instant>,
    permit: Option<OwnedSemaphorePermit>,
    cutoff: Cutoff,
) -> Result<SqlTransaction, TaskStoreError> {
    let begin = begin_bounded(database.clone(), options, limit, deadline);
    let begun = async move {
        begin.await.map(|transaction| SqlTransaction {
            transaction: Some(transaction),
            writer: None,
            permit,
            grace: limit,
            cutoff,
        })
    };
    detached(begun)
        .await
        .unwrap_or(Err(TaskStoreError::Unavailable))
}

/// 仅对具备回池探测清理的自建连接池施加 `BEGIN` 时限，使失联连接或调用方已放弃的排队请求及时释放连接池名额；外部注入的连接池等待 `BEGIN` 正常完成。
async fn begin_bounded(
    database: DatabaseConnection,
    options: TransactionOptions,
    limit: Option<Duration>,
    deadline: Option<Instant>,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let begin = database.begin_with_options(options);
    let unavailable = |error| super::acquire::acquire_or_unavailable(&database, error);
    let Some(limit) = limit else {
        return begin.await.map_err(unavailable);
    };
    let until = Instant::now() + limit;
    let stop = deadline.map_or(until, |deadline| deadline.min(until));
    match tokio::time::timeout_at(stop, begin).await {
        Ok(begun) => begun.map_err(unavailable),
        Err(_) if stop < until => Err(TaskStoreError::Overloaded),
        Err(elapsed) => Err(super::acquire::begin_timed_out(&database, elapsed)),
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
            .map_err(crate::task::storage::backend::unavailable)?;
    }
    Ok(())
}
