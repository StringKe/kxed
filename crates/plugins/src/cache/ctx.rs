use crate::cache::{Cache, CacheScope};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文获取 [`Cache`] 与 [`CacheScope`]；未注册 [`CachePlugin`](crate::cache::CachePlugin) 时返回 500 `state_not_registered`。
pub trait AppCtxCache {
    /// 返回应用注册的 [`Cache`] 句柄。
    fn cache(&self) -> Result<Arc<Cache>, AppErr>;

    /// 返回缓存后端的进程局部或集群共享拓扑作用域。
    fn cache_scope(&self) -> Result<Arc<CacheScope>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxCache for C {
    #[track_caller]
    fn cache(&self) -> Result<Arc<Cache>, AppErr> {
        self.as_ref().require_state::<Cache>()
    }

    #[track_caller]
    fn cache_scope(&self) -> Result<Arc<CacheScope>, AppErr> {
        self.as_ref().require_state::<CacheScope>()
    }
}
