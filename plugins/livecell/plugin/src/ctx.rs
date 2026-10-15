use crate::LivecellRuntime;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`LivecellRuntime`]，`#[on]` 订阅里用它 `publish` 刷新页面；没有安装 `LivecellPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxLivecell {
    fn livecell(&self) -> Result<Arc<LivecellRuntime>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxLivecell for C {
    #[track_caller]
    fn livecell(&self) -> Result<Arc<LivecellRuntime>, AppErr> {
        self.as_ref().require_state::<LivecellRuntime>()
    }
}
