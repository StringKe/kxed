use crate::{Cache, CacheScope};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`Cache`]；没有安装 `CachePlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxCache {
    fn cache(&self) -> Result<Arc<Cache>, AppErr>;

    /// 所选后端的部署形态：进程内还是全集群共享，以及运行期是否已进入集群。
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
