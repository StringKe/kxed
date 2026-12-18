use crate::seaorm::{
    DatabaseCapability, DatabaseConfig, NamedConnections, SqlDialect, TimedTransactionError,
    TransactionTimeoutOptions,
};
use kxed_core::{AppCtx, AppErr};
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use std::future::Future;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`DatabaseConnection`]；没有安装 `SeaOrmPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxDatabase {
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr>;

    /// `database.connections.<name>` 的连接池；名字没有配置时 500 `database_connection_missing`。
    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr>;

    /// 只读查询用的连接池：配了 `database.read_connection` 时是那个具名连接，否则是主库；同一个 HTTP 请求里调用过 `ctx.db()`（含 `ctx.transaction`）之后回到主库，不在请求里时不回。
    /// `ctx.after_response` 的闭包在请求结束后的新任务里运行，不沿用这个回主库标记，要读本请求刚写入的行时用 `ctx.db()`。
    fn read_db(&self) -> Result<Arc<DatabaseConnection>, AppErr>;

    /// 启动时检测到的主库方言；TiDB 与 MySQL 同协议，只有这里能区分。
    fn db_dialect(&self) -> Result<SqlDialect, AppErr>;

    /// 全部具名连接池，`names()` 列出 `database.connections` 里配置的名字。
    fn db_connections(&self) -> Result<Arc<NamedConnections>, AppErr>;

    /// 在 `ctx.db()` 上开启单个事务（不发 `SET TRANSACTION`，SQLite 用 `BEGIN IMMEDIATE`）。
    fn begin_transaction(&self)
        -> impl Future<Output = Result<DatabaseTransaction, AppErr>> + Send;

    /// 在具名连接 `ctx.db_of(name)` 上开启单个事务（不发 `SET TRANSACTION`，SQLite 用 `BEGIN IMMEDIATE`）。
    fn begin_transaction_of(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<DatabaseTransaction, AppErr>> + Send;

    /// 在 `ctx.db()` 上执行 [`crate::seaorm::transaction`]：冲突时整段重放，最多尝试 `attempts` 次；退避将越过 `ctx.deadline()` 时终止重放。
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

    /// 在 `ctx.db()` 上执行 [`crate::seaorm::transaction_for`]：超过 `options.budget()` 时立即返回并后台取消在途语句、确认回滚或隔离连接。
    fn transaction_for<T, F, Fut>(
        &self,
        options: impl Into<TransactionTimeoutOptions> + Send,
        work: F,
    ) -> impl Future<Output = Result<T, TimedTransactionError>> + Send
    where
        T: Send,
        F: FnOnce(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send;

    /// 与 [`Self::transaction_for`] 相同，事务开在具名连接 `ctx.db_of(name)` 上；名字没有配置时返回 `Failed`。
    fn timed_transaction_of<T, F, Fut>(
        &self,
        name: &str,
        options: impl Into<TransactionTimeoutOptions> + Send,
        work: F,
    ) -> impl Future<Output = Result<T, TimedTransactionError>> + Send
    where
        T: Send,
        F: FnOnce(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxDatabase for C {
    #[track_caller]
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr> {
        crate::seaorm::connection::replica::mark_primary_used();
        self.as_ref().require_state::<DatabaseConnection>()
    }

    #[track_caller]
    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr> {
        self.as_ref().require_state::<NamedConnections>()?.get(name)
    }

    #[track_caller]
    fn read_db(&self) -> Result<Arc<DatabaseConnection>, AppErr> {
        let config = self.as_ref().config::<DatabaseConfig>();
        let config = config.map_err(AppErr::internal)?;
        match &config.read_connection {
            Some(name) if !crate::seaorm::connection::replica::primary_used() => self.db_of(name),
            _ => self.db(),
        }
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

    fn begin_transaction(
        &self,
    ) -> impl Future<Output = Result<DatabaseTransaction, AppErr>> + Send {
        let db = self.db();
        async move { crate::seaorm::connection::transaction::begin_transaction(&*db?).await }
    }

    fn begin_transaction_of(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<DatabaseTransaction, AppErr>> + Send {
        let db = self.db_of(name);
        async move { crate::seaorm::connection::transaction::begin_transaction(&*db?).await }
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
        async move {
            crate::seaorm::connection::transaction::replay(&*db?, attempts, deadline, work).await
        }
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
        async move {
            crate::seaorm::connection::transaction::replay(&*db?, attempts, deadline, work).await
        }
    }

    fn transaction_for<T, F, Fut>(
        &self,
        options: impl Into<TransactionTimeoutOptions> + Send,
        work: F,
    ) -> impl Future<Output = Result<T, TimedTransactionError>> + Send
    where
        T: Send,
        F: FnOnce(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send,
    {
        let db = self.db();
        let options = options.into();
        async move {
            let db = db.map_err(|error| TimedTransactionError::Failed {
                error,
                rollback: None,
            })?;
            crate::seaorm::connection::transaction::transaction_for(&db, options, work).await
        }
    }

    fn timed_transaction_of<T, F, Fut>(
        &self,
        name: &str,
        options: impl Into<TransactionTimeoutOptions> + Send,
        work: F,
    ) -> impl Future<Output = Result<T, TimedTransactionError>> + Send
    where
        T: Send,
        F: FnOnce(Arc<DatabaseTransaction>) -> Fut + Send,
        Fut: Future<Output = Result<T, AppErr>> + Send,
    {
        let db = self.db_of(name);
        let options = options.into();
        async move {
            let db = db.map_err(|error| TimedTransactionError::Failed {
                error,
                rollback: None,
            })?;
            crate::seaorm::connection::transaction::transaction_for(&db, options, work).await
        }
    }
}
