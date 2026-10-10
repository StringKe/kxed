use kxed_core::{AppCtx, AppErr};
use sea_orm::DatabaseConnection;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`DatabaseConnection`]；没有安装 `SeaOrmPlugin` 时返回 500、code `state_missing`。
pub trait AppCtxDatabase {
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxDatabase for C {
    #[track_caller]
    fn db(&self) -> Result<Arc<DatabaseConnection>, AppErr> {
        self.as_ref().require_state::<DatabaseConnection>()
    }
}
