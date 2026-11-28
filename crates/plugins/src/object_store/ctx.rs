use crate::object_store::ObjectStoreClient;
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeMap;
use std::sync::Arc;

/// `object_store.disks` 打开的具名存储，start 时与缺省存储一起放进 AppState。
pub(crate) struct Disks(pub(crate) BTreeMap<String, Arc<ObjectStoreClient>>);

/// 从任何带 `AppCtx` 的上下文取 [`ObjectStoreClient`]；没有安装 `ObjectStorePlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxObjectStore {
    /// 缺省存储：`object_store.default` 指定的具名 disk，没指定时按 `object_store.s3` 或 `object_store.local` 建的那一个。
    fn object_store(&self) -> Result<Arc<ObjectStoreClient>, AppErr>;

    /// `object_store.disks.<name>` 配置的具名存储；没有配置这个名字时同样返回 500、code `state_not_registered`。
    fn object_store_of(&self, name: &str) -> Result<Arc<ObjectStoreClient>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxObjectStore for C {
    #[track_caller]
    fn object_store(&self) -> Result<Arc<ObjectStoreClient>, AppErr> {
        self.as_ref().require_state::<ObjectStoreClient>()
    }

    #[track_caller]
    fn object_store_of(&self, name: &str) -> Result<Arc<ObjectStoreClient>, AppErr> {
        let disks = self.as_ref().require_state::<Disks>()?;
        match disks.0.get(name) {
            Some(disk) => Ok(disk.clone()),
            None => Err(AppErr::wiring(format_args!(
                "object store disk {name:?} is not configured; add it under object_store.disks.{name}"
            ))
            .with_code("state_not_registered")),
        }
    }
}
