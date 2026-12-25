use crate::object_store::ctx::Disks;
use crate::object_store::disks::DiskSource;
use crate::object_store::events::{ObjectStoreEvent, ObjectStoreEventBus};
use crate::object_store::settings::check_buffer_bytes;
use crate::object_store::store::Buffers;
use crate::object_store::trace::ObjectStoreTraceContributor;
use crate::object_store::{LocalStoreConfig, ObjectStoreClient, ObjectStoreConfig, S3Config};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ConfigSection, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::broadcast;

/// 依赖对象存储的 plugin 用 `require_capability::<ObjectStoreCapability>()` 排在本 plugin 之后。
pub struct ObjectStoreCapability;

impl PluginCapability for ObjectStoreCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("ObjectStorePlugin::new()", "object-store"),
    );
}

/// start 时提供缺省存储 [`ObjectStoreClient`] 与 `object_store.disks` 的具名存储，全部打开后才一起发布，任一个打不开时启动回滚、不留下已打开的；ready 时对每个存储做一次有界的根目录列举确认可用，失败则启动回滚。
#[derive(Default)]
pub struct ObjectStorePlugin {
    stores: Option<ObjectStoreClient>,
    /// `memory()` 让每个具名 disk 也各用一份进程内存储。
    memory: bool,
    read_buffer_bytes: Option<u64>,
    write_buffer_bytes: Option<u64>,
    event_bus: ObjectStoreEventBus,
}

/// 缺省存储实际选用的后端；预检、build、进程内数据面判定与 start 都经 [`ObjectStorePlugin::backend`] 得出同一个结论。
enum Backend {
    Supplied { process_local: bool },
    S3,
    Local,
    Disk,
}

const MEMORY_IN_CLUSTER: &str = "ObjectStorePlugin::memory keeps objects in process memory, so other processes cannot read what this one stores; register ObjectStorePlugin::new() with object_store.s3.* or another shared store, or set fabric.allow_process_local = [\"object_store\"] if per-process objects are intended";
const LOCAL_IN_CLUSTER: &str = "object_store.local keeps objects in a directory of this machine, so other processes cannot read what this one stores; configure object_store.s3.* instead, or set fabric.allow_process_local = [\"object_store\"] if object_store.local.root is a mount every process shares or per-process objects are intended";

impl ObjectStorePlugin {
    /// 写了 `object_store.local.*` 时用本机目录，否则按 `object_store.s3.*` 连接 S3 兼容存储；`object_store.default` 指定具名 disk 时缺省存储就是那个 disk，两段都不读。
    pub fn new() -> Self {
        Self::default()
    }

    /// 使用调用方构造的存储作缺省存储，不读 `object_store.s3.*` 与 `object_store.local.*`；具名 disk 照样按 `object_store.disks` 打开。
    pub fn with_stores(stores: ObjectStoreClient) -> Self {
        Self {
            stores: Some(stores),
            ..Self::default()
        }
    }

    /// 进程内存存储（[`ObjectStoreClient::memory`]），本机开发与测试不必起 S3 兼容容器；不读 `object_store.s3.*`。
    /// `object_store.disks` 的每个 disk 也各用一份进程内存储，只读 `prefix` 与 `read_only`。
    pub fn memory() -> Self {
        Self {
            memory: true,
            ..Self::with_stores(ObjectStoreClient::memory())
        }
    }

    /// 返回共享的对象存储脱敏事件广播总线句柄。
    pub fn event_bus(&self) -> ObjectStoreEventBus {
        self.event_bus.clone()
    }

    /// 在插件装配阶段预先订阅对象存储核心操作的脱敏事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<ObjectStoreEvent> {
        self.event_bus.subscribe()
    }

    /// 发布的句柄上读进内存的段合计上限，覆盖 `object_store.read_buffer_bytes`，三个构造器同一含义；范围与配置键相同（1 MiB 到 4 GiB），越界时预检与 start 报同一条配置错误。
    #[must_use]
    pub fn with_read_buffer_bytes(mut self, bytes: u64) -> Self {
        self.read_buffer_bytes = Some(bytes);
        self
    }

    /// 发布的句柄上分片上传缓冲与在途的分片合计上限，覆盖 `object_store.write_buffer_bytes`，三个构造器同一含义；范围与配置键相同（1 MiB 到 4 GiB），越界时预检与 start 报同一条配置错误。
    #[must_use]
    pub fn with_write_buffer_bytes(mut self, bytes: u64) -> Self {
        self.write_buffer_bytes = Some(bytes);
        self
    }

    /// 读与写两份缓冲额度：代码里设的值按配置键的范围校验后覆盖配置。
    fn buffers(&self, configured: &ObjectStoreConfig) -> PluginResult<(u64, u64)> {
        let pick = |key: &'static str, set: Option<u64>, configured: u64| match set {
            Some(bytes) => check_buffer_bytes(key, bytes).map(|()| bytes),
            None => Ok(configured),
        };
        let read = pick(
            "read_buffer_bytes",
            self.read_buffer_bytes,
            configured.read_buffer_bytes,
        )?;
        let write = pick(
            "write_buffer_bytes",
            self.write_buffer_bytes,
            configured.write_buffer_bytes,
        )?;
        Ok((read, write))
    }

    fn backend(
        &self,
        probe: &ProcessLocalProbe,
        settings: &ObjectStoreConfig,
    ) -> PluginResult<Backend> {
        if !settings.default.is_empty() {
            if self.stores.is_some() && !self.memory {
                return Err(PluginError::config(SUPPLIED_AND_DEFAULT));
            }
            if !self.memory
                && (probe.configured(S3Config::NAMESPACE)?
                    || probe.configured(LocalStoreConfig::NAMESPACE)?)
            {
                return Err(PluginError::config(DEFAULT_AND_TOP_LEVEL));
            }
            return Ok(Backend::Disk);
        }
        if let Some(stores) = &self.stores {
            return Ok(Backend::Supplied {
                process_local: stores.is_process_local(),
            });
        }
        if !probe.configured(LocalStoreConfig::NAMESPACE)? {
            if !cfg!(feature = "object-store-s3") {
                return Err(PluginError::config(S3_FEATURE));
            }
            return Ok(Backend::S3);
        }
        if probe.configured(S3Config::NAMESPACE)? {
            return Err(PluginError::config(
                "object_store.s3 and object_store.local are both configured: keep the one this deployment uses",
            ));
        }
        Ok(Backend::Local)
    }

    /// 缺省存储与各具名 disk 里只要有一个是进程内存储或本机目录，本 plugin 就用到进程内数据面。
    fn process_local_reason(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Option<&'static str>> {
        let settings = probe.config::<ObjectStoreConfig>()?;
        let mut local = false;
        let mut memory = self.memory;
        match self.backend(probe, &settings)? {
            Backend::Supplied { process_local } => memory |= process_local,
            Backend::Local => local = true,
            Backend::S3 | Backend::Disk => {}
        }
        for (name, disk) in &settings.disks {
            local |= matches!(disk.source(name, self.memory)?, DiskSource::Local(_));
        }
        Ok(match (memory, local) {
            (true, _) => Some(MEMORY_IN_CLUSTER),
            (false, true) => Some(LOCAL_IN_CLUSTER),
            (false, false) => None,
        })
    }

    /// 先打开缺省存储（指定 disk 时它在 disk 之后定），再按名字顺序打开各 disk；任何一个打不开时，已打开的随返回一起丢弃、不发布。
    fn open(
        &self,
        ctx: &PluginRun,
        settings: &ObjectStoreConfig,
    ) -> PluginResult<(ObjectStoreClient, Disks)> {
        let (read_buffer, write_buffer) = self.buffers(settings)?;
        let buffers = Buffers::new(read_buffer, write_buffer);
        let backend = self.backend(&ctx.process_local_probe()?, settings)?;
        let top = match (&self.stores, &backend) {
            (_, Backend::Disk) => None,
            (Some(stores), _) => Some(stores.clone()),
            (None, Backend::Local) => Some(ObjectStoreClient::local(
                &ctx.config::<LocalStoreConfig>()?.root,
            )?),
            (None, _) => Some(connect_s3(ctx)?),
        };
        let mut opened = BTreeMap::new();
        for (name, disk) in &settings.disks {
            opened.insert(
                name.clone(),
                disk.open(name, self.memory)?
                    .with_buffers(&buffers)
                    .with_event_bus(self.event_bus.clone())
                    .with_bucket_label(name.as_str()),
            );
        }
        let mut disks = BTreeMap::new();
        for (name, disk) in &settings.disks {
            let mut client = opened[name].clone();
            if let Some((target, policy)) = disk.mirror() {
                client = client.with_mirror(name, opened[target].clone(), policy);
            }
            disks.insert(name.clone(), Arc::new(client));
        }
        let stores = match top {
            Some(top) => top
                .with_buffers(&buffers)
                .with_event_bus(self.event_bus.clone()),
            None => match disks.get(&settings.default) {
                Some(disk) => (**disk).clone(),
                None => {
                    return Err(PluginError::config(
                        "object_store.default names no configured disk",
                    ));
                }
            },
        };
        Ok((stores, Disks(disks)))
    }
}

impl Plugin for ObjectStorePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ObjectStoreCapability>();
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        declaration.after::<kxed_runtime::event::EventPlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(ObjectStoreTraceContributor))?;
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
        let settings = probe.config::<ObjectStoreConfig>()?;
        self.buffers(&settings)?;
        for (name, disk) in &settings.disks {
            disk.source(name, self.memory)?;
        }
        match self.backend(probe, &settings)? {
            Backend::Supplied { .. } | Backend::Disk => Ok(()),
            Backend::Local => probe.config::<LocalStoreConfig>().map(drop),
            Backend::S3 => probe.config::<S3Config>().map(drop),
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
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        if let Some(events) = ctx.app_state().get::<kxed_runtime::event::EventService>() {
            self.event_bus.bind_event_service(events);
        }
        ctx.provide(self.event_bus.clone())?;
        let (stores, disks) = self.open(&ctx, &*ctx.config::<ObjectStoreConfig>()?)?;
        ctx.provide(stores)?;
        ctx.provide(disks)?;
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let stores = ctx.require_state::<ObjectStoreClient>()?;
        if let Err(error) = stores.probe().await {
            return Err(format!("object store readiness probe failed: {error}").into());
        }
        for (name, disk) in &ctx.require_state::<Disks>()?.0 {
            if let Err(error) = disk.probe().await {
                return Err(
                    format!("object store disk {name} readiness probe failed: {error}").into(),
                );
            }
        }
        Ok(())
    }
}

const SUPPLIED_AND_DEFAULT: &str = "object_store.default names a disk, but ObjectStorePlugin::with_stores already supplies the default store: remove object_store.default or register ObjectStorePlugin::new()";
const DEFAULT_AND_TOP_LEVEL: &str = "object_store.default names a disk, so object_store.s3 and object_store.local are not read: remove them or remove object_store.default";

const S3_FEATURE: &str = "object_store: without object_store.local.* the plugin connects to S3, which needs the kxed-plugins feature `object-store-s3` (enabled by kxed feature `object-store`)";

#[cfg(feature = "object-store-s3")]
fn connect_s3(ctx: &PluginRun) -> PluginResult<ObjectStoreClient> {
    Ok(ObjectStoreClient::s3(&*ctx.config::<S3Config>()?)?)
}

#[cfg(not(feature = "object-store-s3"))]
fn connect_s3(_ctx: &PluginRun) -> PluginResult<ObjectStoreClient> {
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
    use kxed_core::ConfigLoader;
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};

    #[test]
    fn the_s3_backend_passes_the_config_check_only_with_the_feature() {
        let config = ConfigLoader::testing()
            .with_override("object_store.s3.bucket", "uploads")
            .and_then(|loader| loader.load())
            .expect("object store config");
        let checked =
            ObjectStorePlugin::new().check_config(&ProcessLocalProbe::new(config, Vec::new()));
        if cfg!(feature = "object-store-s3") {
            checked.expect("an S3 bucket passes with the s3 feature");
        } else {
            let error = checked.expect_err("S3 needs the s3 feature").to_string();
            assert!(error.contains(S3_FEATURE), "{error}");
        }
    }
}
