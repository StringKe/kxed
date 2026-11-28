use crate::search::Search;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`Search`]；没有安装 `SearchPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxSearch {
    fn search(&self) -> Result<Arc<Search>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxSearch for C {
    #[track_caller]
    fn search(&self) -> Result<Arc<Search>, AppErr> {
        self.as_ref().require_state::<Search>()
    }
}
