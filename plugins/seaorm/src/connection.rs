use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseExecutor, DatabaseTransaction, TransactionTrait,
};
use std::sync::Arc;

/// 本 crate 收连接的入口接受的句柄：连接池、事务、迁移里 `manager.get_connection()` 给出的连接，以及它们的 `Arc`；
/// `ctx.db()?`、`ctx.db_of(name)?` 与事务闭包里的 `txn` 直接传引用，不必写 `&*`。孤儿规则不允许对全部 `ConnectionTrait` 实现。
/// 要求能开事务：变更历史的读旧行、写日志与业务语句在同一个事务（已在事务里时是 savepoint）里执行。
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
