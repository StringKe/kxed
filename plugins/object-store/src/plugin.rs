use crate::{ObjectStores, S3Settings};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginResult, PluginRun,
    ProcessLocalProbe,
};

/// 依赖对象存储的 plugin 用 `require_capability::<ObjectStoreCapability>()` 排在本 plugin 之后。
pub struct ObjectStoreCapability;

impl PluginCapability for ObjectStoreCapability {}

/// start 时提供 [`ObjectStores`]，ready 时用一次有界的根目录列举确认存储可用，失败则启动回滚。
#[derive(Default)]
pub struct ObjectStorePlugin {
    stores: Option<ObjectStores>,
}

impl ObjectStorePlugin {
    /// 按 `object_store.s3.*` 连接 S3 兼容存储。
    pub fn new() -> Self {
        Self::default()
    }

    /// 使用调用方构造的存储，不读 `object_store.s3.*`。
    pub fn with_stores(stores: ObjectStores) -> Self {
        Self {
            stores: Some(stores),
        }
    }
}

impl Plugin for ObjectStorePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ObjectStoreCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        self.check_config(&ctx.process_local_probe()?)
    }

    /// 预检对没有任何取值的 section 不做校验，整段漏配 `object_store.s3` 要在这里读一次才与 build 同结论。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if self.stores.is_none() {
            probe.config::<S3Settings>()?;
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let stores = match &self.stores {
            Some(stores) => stores.clone(),
            None => ObjectStores::s3(&*ctx.config::<S3Settings>()?)?,
        };
        ctx.provide(stores)?;
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let stores = ctx.require_state::<ObjectStores>()?;
        stores
            .probe()
            .await
            .map_err(|error| format!("object store readiness probe failed: {error}").into())
    }
}
