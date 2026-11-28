use sea_orm::{
    DatabaseConnection, DatabaseTransaction, DbErr, SqliteTransactionMode, TransactionOptions,
    TransactionTrait,
};
use std::future::Future;

/// 开启与 Task 存储 `.within(&txn)` 协同提交的业务写事务：SQLite 直接以 `IMMEDIATE` 模式获取写锁（避免 `DEFERRED` 事务先读后写升级写锁时触发 `BUSY`），其余数据库等同于 `begin()`。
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
