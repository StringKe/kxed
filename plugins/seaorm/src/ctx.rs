use crate::NamedConnections;
use kxed_core::{AppCtx, AppErr};
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use std::future::Future;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`DatabaseConnection`]；没有安装 `SeaOrmPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxDatabase {
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr>;

    /// `database.connections.<name>` 的连接池；名字没有配置时 500 `database_connection_unknown`。
    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr>;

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
}
