use crate::site_mount::SiteMountRegistry;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从 handler 上下文取站点挂载注册表；`SiteMountPlugin` 启动时把注册表放进 AppState，没安装时返回 500、code `state_not_registered`。
pub trait AppCtxSiteMount {
    fn site_mount(&self) -> Result<Arc<SiteMountRegistry>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxSiteMount for C {
    #[track_caller]
    fn site_mount(&self) -> Result<Arc<SiteMountRegistry>, AppErr> {
        self.as_ref().require_state::<SiteMountRegistry>()
    }
}
