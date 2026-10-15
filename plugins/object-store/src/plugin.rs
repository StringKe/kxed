use crate::settings::check_read_buffer_bytes;
use crate::{LocalSettings, ObjectStoreSettings, ObjectStores, S3Settings};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ConfigSection, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};

/// 依赖对象存储的 plugin 用 `require_capability::<ObjectStoreCapability>()` 排在本 plugin 之后。
pub struct ObjectStoreCapability;

impl PluginCapability for ObjectStoreCapability {}

/// start 时提供 [`ObjectStores`]，ready 时用一次有界的根目录列举确认存储可用，失败则启动回滚。
#[derive(Default)]
pub struct ObjectStorePlugin {
    stores: Option<ObjectStores>,
    read_buffer_bytes: Option<u64>,
}

/// 本 plugin 实际选用的后端；预检、build、进程内数据面判定与 start 都经 [`ObjectStorePlugin::backend`] 得出同一个结论。
enum Backend {
    Supplied { process_local: bool },
    S3,
    Local,
}

const MEMORY_IN_CLUSTER: &str = "ObjectStorePlugin::memory keeps objects in process memory, so other processes cannot read what this one stores; register ObjectStorePlugin::new() with object_store.s3.* or another shared store, or set fabric.allow_process_local = [\"object_store\"] if per-process objects are intended";
const LOCAL_IN_CLUSTER: &str = "object_store.local keeps objects in a directory of this machine, so other processes cannot read what this one stores; configure object_store.s3.* instead, or set fabric.allow_process_local = [\"object_store\"] if object_store.local.root is a mount every process shares or per-process objects are intended";

impl ObjectStorePlugin {
    /// 写了 `object_store.local.*` 时用本机目录，否则按 `object_store.s3.*` 连接 S3 兼容存储；读缓冲额度取 `object_store.read_buffer_bytes`。
    pub fn new() -> Self {
        Self::default()
    }

    /// 使用调用方构造的存储，不读 `object_store.*`；读缓冲额度缺省 256 MiB，用 [`Self::read_buffer_bytes`] 设置。
    pub fn stores(stores: ObjectStores) -> Self {
        Self {
            stores: Some(stores),
            read_buffer_bytes: None,
        }
    }

    /// 进程内存存储（[`ObjectStores::memory`]），本机开发与测试不必起 S3 兼容容器；不读 `object_store.s3.*`。
    pub fn memory() -> Self {
        Self::stores(ObjectStores::memory())
    }

    /// `stores(..)` 与 `memory()` 发布的句柄上读进内存的段合计上限，范围与 `object_store.read_buffer_bytes` 相同（1 MiB 到 4 GiB），
    /// 越界时预检与 start 报同一条配置错误；`new()` 读配置键，再调用这个方法同样是配置错误。
    #[must_use]
    pub fn read_buffer_bytes(mut self, bytes: u64) -> Self {
        self.read_buffer_bytes = Some(bytes);
        self
    }

    fn supplied_read_buffer(&self) -> PluginResult<Option<u64>> {
        match (&self.stores, self.read_buffer_bytes) {
            (_, None) => Ok(None),
            (None, Some(_)) => Err(PluginError::config(READ_BUFFER_ON_NEW)),
            (Some(_), Some(bytes)) => {
                check_read_buffer_bytes(bytes)?;
                Ok(Some(bytes))
            }
        }
    }

    fn backend(&self, probe: &ProcessLocalProbe) -> PluginResult<Backend> {
        if let Some(stores) = &self.stores {
            return Ok(Backend::Supplied {
                process_local: stores.is_process_local(),
            });
        }
        if !probe.configured(LocalSettings::NAMESPACE)? {
            if !cfg!(feature = "s3") {
                return Err(PluginError::config(S3_FEATURE));
            }
            return Ok(Backend::S3);
        }
        if probe.configured(S3Settings::NAMESPACE)? {
            return Err(PluginError::config(
                "object_store.s3 and object_store.local are both configured: keep the one this deployment uses",
            ));
        }
        Ok(Backend::Local)
    }

    fn process_local_reason(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Option<&'static str>> {
        Ok(match self.backend(probe)? {
            Backend::Supplied {
                process_local: true,
            } => Some(MEMORY_IN_CLUSTER),
            Backend::Local => Some(LOCAL_IN_CLUSTER),
            Backend::Supplied { .. } | Backend::S3 => None,
        })
    }
}

impl Plugin for ObjectStorePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ObjectStoreCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        if let Some(reason) = self.process_local_reason(&ctx.process_local_probe()?)? {
            let topology = ctx.require_state::<ProcessTopology>()?;
            if !topology.acknowledges_process_local(ProcessLocalSurface::ObjectStore) {
                topology.when_clustered(move || warn_process_local_in_cluster(reason));
            }
        }
        Ok(())
    }

    /// 预检对没有任何取值的 section 不做校验，整段漏配 `object_store.s3` 要在这里读一次才与 build 同结论。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        self.supplied_read_buffer()?;
        let backend = self.backend(probe)?;
        if matches!(backend, Backend::Supplied { .. }) {
            return Ok(());
        }
        probe.config::<ObjectStoreSettings>()?;
        match backend {
            Backend::Local => probe.config::<LocalSettings>().map(drop),
            _ => probe.config::<S3Settings>().map(drop),
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(self
            .process_local_reason(probe)?
            .map(|reason| ProcessLocalUse::new(ProcessLocalSurface::ObjectStore, reason))
            .into_iter()
            .collect())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let supplied_read_buffer = self.supplied_read_buffer()?;
        let stores = match (&self.stores, self.backend(&ctx.process_local_probe()?)?) {
            (Some(stores), _) => match supplied_read_buffer {
                Some(bytes) => stores.clone().with_read_buffer_bytes(bytes),
                None => stores.clone(),
            },
            (None, backend) => {
                let read_buffer = ctx.config::<ObjectStoreSettings>()?.read_buffer_bytes;
                let stores = match backend {
                    Backend::Local => ObjectStores::local(&ctx.config::<LocalSettings>()?.root)?,
                    _ => connect_s3(&ctx)?,
                };
                stores.with_read_buffer_bytes(read_buffer)
            }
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

const READ_BUFFER_ON_NEW: &str = "ObjectStorePlugin::read_buffer_bytes applies to stores(..) and memory(); ObjectStorePlugin::new() takes the read buffer from object_store.read_buffer_bytes";
const S3_FEATURE: &str = "object_store: without object_store.local.* the plugin connects to S3, which needs the kxed-plugin-object-store `s3` feature (on by default)";

#[cfg(feature = "s3")]
fn connect_s3(ctx: &PluginRun) -> PluginResult<ObjectStores> {
    Ok(ObjectStores::s3(&*ctx.config::<S3Settings>()?)?)
}

#[cfg(not(feature = "s3"))]
fn connect_s3(_ctx: &PluginRun) -> PluginResult<ObjectStores> {
    Err(PluginError::config(S3_FEATURE))
}

fn warn_process_local_in_cluster(reason: &'static str) {
    tracing::warn!(
        reason,
        "object_store: this process joined a cluster while its object store is process-local"
    );
}

#[cfg(test)]
mod tests {
    use super::{ObjectStorePlugin, S3_FEATURE};
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    use kxed_core::ConfigLoader;

    #[test]
    fn the_s3_backend_passes_the_config_check_only_with_the_feature() {
        let config = ConfigLoader::testing()
            .with_override("object_store.s3.bucket", "uploads")
            .and_then(|loader| loader.load())
            .expect("object store config");
        let checked =
            ObjectStorePlugin::new().check_config(&ProcessLocalProbe::new(config, Vec::new()));
        if cfg!(feature = "s3") {
            checked.expect("an S3 bucket passes with the s3 feature");
        } else {
            let error = checked.expect_err("S3 needs the s3 feature").to_string();
            assert!(error.contains(S3_FEATURE), "{error}");
        }
    }
}
