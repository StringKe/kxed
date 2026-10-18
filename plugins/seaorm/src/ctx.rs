use crate::{DatabaseCapability, NamedConnections, SqlDialect};
use kxed_core::{AppCtx, AppErr};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction};
use std::future::Future;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`DatabaseConnection`]；没有安装 `SeaOrmPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxDatabase {
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr>;

    /// `database.connections.<name>` 的连接池；名字没有配置时 500 `database_connection_missing`。
    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr>;

    /// 启动时检测到的主库方言；TiDB 与 MySQL 同协议，只有这里能区分。
    fn db_dialect(&self) -> Result<SqlDialect, AppErr>;

    /// 全部具名连接池，`names()` 列出 `database.connections` 里配置的名字。
    fn db_connections(&self) -> Result<Arc<NamedConnections>, AppErr>;

    /// 在 `ctx.db()` 上执行 [`crate::transaction`]：冲突时整段重放，最多 `attempts` 次；退避会越过 `ctx.deadline()` 时不再重放。
    fn transaction<T, F, Fut>(
        &self,
        attempts: u32,
        work: F,
    ) -> impl Future<Output = Result<T, AppErr>> + Send
    where
        T: Send,
        F: FnMut(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send;

    /// 与 [`Self::transaction`] 相同，事务开在具名连接 `ctx.db_of(name)` 上；名字没有配置时 500 `database_connection_missing`。
    fn transaction_of<T, F, Fut>(
        &self,
        name: &str,
        attempts: u32,
        work: F,
    ) -> impl Future<Output = Result<T, AppErr>> + Send
    where
        T: Send,
        F: FnMut(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxDatabase for C {
    #[track_caller]
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr> {
        self.as_ref().require_state::<DatabaseConnection>()
    }

    #[track_caller]
    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr> {
        self.as_ref().require_state::<NamedConnections>()?.get(name)
    }

    #[track_caller]
    fn db_dialect(&self) -> Result<SqlDialect, AppErr> {
        Ok(self
            .as_ref()
            .require_state::<DatabaseCapability>()?
            .dialect())
    }

    #[track_caller]
    fn db_connections(&self) -> Result<Arc<NamedConnections>, AppErr> {
        self.as_ref().require_state::<NamedConnections>()
    }

    fn transaction<T, F, Fut>(
        &self,
        attempts: u32,
        work: F,
    ) -> impl Future<Output = Result<T, AppErr>> + Send
    where
        T: Send,
        F: FnMut(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send,
    {
        let db = self.db();
        let deadline = self.as_ref().deadline();
        async move { crate::transaction::replay(&*db?, attempts, deadline, work).await }
    }

    fn transaction_of<T, F, Fut>(
        &self,
        name: &str,
        attempts: u32,
        work: F,
    ) -> impl Future<Output = Result<T, AppErr>> + Send
    where
        T: Send,
        F: FnMut(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send,
    {
        let db = self.db_of(name);
        let deadline = self.as_ref().deadline();
        async move { crate::transaction::replay(&*db?, attempts, deadline, work).await }
    }
}

/// 收连接的入口（如 [`crate::audit::soft_delete`]）接受的句柄：连接池、事务以及它们的 `Arc`，
/// `ctx.db()?`、`ctx.db_of(name)?` 与事务闭包里的 `txn` 都能直接传引用，不必写 `&*`。
pub trait AsConnection {
    type Connection: ConnectionTrait;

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

impl<T: AsConnection + ?Sized> AsConnection for Arc<T> {
    type Connection = T::Connection;

    fn as_connection(&self) -> &T::Connection {
        (**self).as_connection()
    }
}
