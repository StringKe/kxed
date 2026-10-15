use crate::ObjectStoreClient;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`ObjectStoreClient`]；没有安装 `ObjectStorePlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxObjectStore {
    fn object_store(&self) -> Result<Arc<ObjectStoreClient>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxObjectStore for C {
    #[track_caller]
    fn object_store(&self) -> Result<Arc<ObjectStoreClient>, AppErr> {
        self.as_ref().require_state::<ObjectStoreClient>()
    }
}
