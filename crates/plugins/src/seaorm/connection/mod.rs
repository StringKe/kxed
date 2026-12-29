pub(crate) mod cause;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod cause_tests;
pub(crate) mod dialect;
pub(crate) mod named;
pub(crate) mod named_ops;
pub(crate) mod replica;
pub(crate) mod retry;
#[cfg(test)]
mod retry_tests;
pub(crate) mod startup_schema;
pub(crate) mod transaction;

use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseExecutor, DatabaseTransaction, TransactionTrait,
};
use std::sync::Arc;

/// 数据库连接与事务统一抽象，支持连接池、事务、迁移执行器及对应的 `Arc` 包装，并具备开启事务或保存点的能力以承载原子审计日志写入。
pub trait AsConnection: Sync {
    type Connection: ConnectionTrait + TransactionTrait<Transaction = DatabaseTransaction>;

    fn as_connection(&self) -> &Self::Connection;
}

impl AsConnection for DatabaseConnection {
    type Connection = Self;

    fn as_connection(&self) -> &Self {
        self
    }
}

impl AsConnection for DatabaseTransaction {
    type Connection = Self;

    fn as_connection(&self) -> &Self {
        self
    }
}

impl AsConnection for DatabaseExecutor<'_> {
    type Connection = Self;

    fn as_connection(&self) -> &Self {
        self
    }
}

impl<T: AsConnection + Send + ?Sized> AsConnection for Arc<T> {
    type Connection = T::Connection;

    fn as_connection(&self) -> &T::Connection {
        (**self).as_connection()
    }
}
