use crate::{ObjectStores, S3Settings};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};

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

    /// 进程内存存储（[`ObjectStores::memory`]），本机开发与测试不必起 S3 兼容容器；不读 `object_store.s3.*`。
    pub fn memory() -> Self {
        Self::with_stores(ObjectStores::memory())
    }

    fn is_process_local(&self) -> bool {
        self.stores
            .as_ref()
            .is_some_and(ObjectStores::is_process_local)
    }
}

impl Plugin for ObjectStorePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ObjectStoreCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        self.check_config(&probe)?;
        if self.is_process_local() {
            let topology = ctx.require_state::<ProcessTopology>()?;
            topology.check_process_local(&self.process_local_surfaces(&probe)?)?;
            if !topology.acknowledges_process_local(ProcessLocalSurface::ObjectStore) {
                topology.when_clustered(warn_memory_in_cluster);
            }
        }
        Ok(())
    }

    /// 预检对没有任何取值的 section 不做校验，整段漏配 `object_store.s3` 要在这里读一次才与 build 同结论。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if self.stores.is_none() {
            probe.config::<S3Settings>()?;
        }
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        _probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(if self.is_process_local() {
            vec![ProcessLocalUse::new(
                ProcessLocalSurface::ObjectStore,
                "ObjectStorePlugin::memory keeps objects in process memory, so other processes cannot read what this one stores; register ObjectStorePlugin::new() with object_store.s3.* or another shared store, or set fabric.allow_process_local = [\"object_store\"] if per-process objects are intended",
            )]
        } else {
            Vec::new()
        })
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

fn warn_memory_in_cluster() {
    tracing::warn!(
        "object_store: this process joined a cluster but ObjectStorePlugin::memory keeps objects \
         in process memory; other processes cannot read them. Switch to a shared store, or set \
         `fabric.allow_process_local = [\"object_store\"]` to record that per-process objects \
         are intended."
    );
}
