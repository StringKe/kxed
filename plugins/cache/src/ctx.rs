use crate::Cache;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`Cache`]；没有安装 `CachePlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxCache {
    fn cache(&self) -> Result<Arc<Cache>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxCache for C {
    #[track_caller]
    fn cache(&self) -> Result<Arc<Cache>, AppErr> {
        self.as_ref().require_state::<Cache>()
    }
}
