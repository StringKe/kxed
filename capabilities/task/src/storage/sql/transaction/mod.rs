use super::driver::Driver;
use super::{SqlTaskStore, TaskStoreError};
use sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, IsolationLevel,
    TransactionTrait,
};
use std::ops::Deref;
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
        self.begin_config(
            Some(IsolationLevel::RepeatableRead),
            Some(AccessMode::ReadOnly),
        )
        .await
    }

    /// 没有行锁的 SQLite 用 WAL 读事务取快照，不进进程内写闸、不写行也不 fsync，
    /// 高频轮询不会排在写入之前占住写闸与唯一连接。
    pub(super) async fn begin_read(&self) -> Result<SqlTransaction, TaskStoreError> {
        if self.driver.row_locks() {
            return self.begin_snapshot().await;
        }
        let transaction = self
            .database
            .begin()
            .await
            .map_err(crate::storage::backend::unavailable)?;
        Ok(SqlTransaction {
            transaction,
            _writer: None,
        })
    }

    async fn begin_config(
        &self,
        isolation: Option<IsolationLevel>,
        access: Option<AccessMode>,
    ) -> Result<SqlTransaction, TaskStoreError> {
        let writer = self.writer().await;
        let transaction = self
            .database
            .begin_with_config(isolation, access)
            .await
            .map_err(crate::storage::backend::unavailable)?;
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
    let transaction = database
        .begin()
        .await
        .map_err(crate::storage::backend::unavailable)?;
    limit_waits(transaction, driver.session_limits()).await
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
