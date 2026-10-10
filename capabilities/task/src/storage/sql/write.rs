use sea_orm::{
    DatabaseConnection, DatabaseTransaction, DbErr, SqliteTransactionMode, TransactionOptions,
    TransactionTrait,
};
use std::future::Future;

/// 开一个要与 Task 存储同提交的业务事务，交给 `.within(&txn)`：SQLite 用 IMMEDIATE 开始，其他数据库等同 `begin()`。
/// SQLite 的 deferred 事务先读后写时，若 Task 存储在两者之间提交过，升级写锁会立即返回 BUSY，`.within` 因此得到 503。
pub trait BeginWrite {
    fn begin_write(&self) -> impl Future<Output = Result<DatabaseTransaction, DbErr>> + Send;
}

impl BeginWrite for DatabaseConnection {
    fn begin_write(&self) -> impl Future<Output = Result<DatabaseTransaction, DbErr>> + Send {
        self.begin_with_options(TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        })
    }
}
