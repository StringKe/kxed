use super::driver::Driver;
use super::{SqlTaskStore, TaskStoreError};
use sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, IsolationLevel,
    TransactionTrait,
};
use std::ops::Deref;
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;

#[cfg(test)]
mod tests;

/// SQLite 的写事务在提交或回滚前一直占用进程内写闸。
pub(super) struct SqlTransaction {
    transaction: DatabaseTransaction,
    _writer: Option<OwnedMutexGuard<()>>,
}

impl SqlTransaction {
    pub(super) async fn commit(self) -> Result<(), DbErr> {
        self.transaction.commit().await
    }

    pub(super) async fn rollback(self) -> Result<(), DbErr> {
        self.transaction.rollback().await
    }
}

impl Deref for SqlTransaction {
    type Target = DatabaseTransaction;

    fn deref(&self) -> &DatabaseTransaction {
        &self.transaction
    }
}

impl SqlTaskStore {
    pub(super) async fn begin_transaction(&self) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_with(None).await
    }

    pub(super) async fn begin_with(
        &self,
        isolation: Option<IsolationLevel>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        self.begin_config(isolation, None).await
    }

    /// 多条语句读同一提交点，不取行锁。
    pub(super) async fn begin_snapshot(&self) -> Result<SqlTransaction, TaskStoreError> {
        let access = self
            .driver
            .read_only_transactions()
            .then_some(AccessMode::ReadOnly);
        self.begin_config(Some(IsolationLevel::RepeatableRead), access)
            .await
    }

    /// 没有行锁的 SQLite 用 WAL 读事务取快照，不进进程内写闸、不写行也不 fsync，
    /// 高频轮询不会排在写入之前占住写闸与唯一连接。
    pub(super) async fn begin_read(&self) -> Result<SqlTransaction, TaskStoreError> {
        if self.driver.row_locks() {
            return self.begin_snapshot().await;
        }
        Ok(SqlTransaction {
            transaction: begin_detached(&self.database, None, None, self.begin_limit).await?,
            _writer: None,
        })
    }

    async fn begin_config(
        &self,
        isolation: Option<IsolationLevel>,
        access: Option<AccessMode>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        let writer = self.writer().await;
        let transaction =
            begin_detached(&self.database, isolation, access, self.begin_limit).await?;
        let limits = self
            .driver
            .session_limits()
            .filter(|_| !self.sessions_limited);
        Ok(SqlTransaction {
            transaction: limit_waits(transaction, limits).await?,
            _writer: writer,
        })
    }
}

pub(super) async fn begin(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let transaction = begin_detached(database, None, None, None).await?;
    limit_waits(transaction, driver.session_limits()).await
}

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池：MySQL 之后的读停在旧快照，写不提交。
/// 独立任务让调用方离开后 BEGIN 仍能完成并排队回滚；`limit` 只给回池时会关掉这类连接的自建池，
/// 黑洞连接上的 BEGIN 因此在期限后交还名额，而不是等内核重传耗尽。
async fn begin_detached(
    database: &DatabaseConnection,
    isolation: Option<IsolationLevel>,
    access: Option<AccessMode>,
    limit: Option<Duration>,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let begin = begin_within(database.clone(), isolation, access, limit);
    match tokio::spawn(begin).await {
        Ok(begun) => begun,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(TaskStoreError::Unavailable),
    }
}

async fn begin_within(
    database: DatabaseConnection,
    isolation: Option<IsolationLevel>,
    access: Option<AccessMode>,
    limit: Option<Duration>,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let begin = database.begin_with_config(isolation, access);
    let begun = match limit {
        Some(limit) => tokio::time::timeout(limit, begin)
            .await
            .map_err(crate::storage::backend::unavailable)?,
        None => begin.await,
    };
    begun.map_err(crate::storage::backend::unavailable)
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
