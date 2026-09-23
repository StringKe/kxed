use super::{SqlTaskStore, TaskStoreError};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, TransactionTrait,
};

#[cfg(test)]
mod tests;

impl SqlTaskStore {
    pub(super) async fn begin_transaction(&self) -> Result<DatabaseTransaction, TaskStoreError> {
        begin(&self.database).await
    }
}

pub(super) async fn begin(
    database: &DatabaseConnection,
) -> Result<DatabaseTransaction, TaskStoreError> {
    let transaction = database
        .begin()
        .await
        .map_err(|_| TaskStoreError::Unavailable)?;
    // 租约无法释放被暂停进程持有的行锁，必须由数据库终止空闲事务。
    let timeout = match transaction.get_database_backend() {
        DbBackend::Postgres => Some("SET LOCAL statement_timeout = '5s'; SET LOCAL idle_in_transaction_session_timeout = '5s'"),
        DbBackend::MySql => Some("SET SESSION wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5"),
        DbBackend::Sqlite => None,
        _ => return Err(TaskStoreError::UnsupportedBackend),
    };
    if let Some(statement) = timeout {
        transaction
            .execute_unprepared(statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
    }
    Ok(transaction)
}
