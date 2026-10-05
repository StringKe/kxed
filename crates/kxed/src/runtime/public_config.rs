use super::config::{
    process_capabilities, DispatchSection, ResidentsSection, ServerBindings, ServerSection,
    StaticFilesSection, TaskStorageBackend, TasksSection,
};
use crate::{ConfigLoader, ConfigRepository, Result};
use kxed_fabric::FabricConfig as InternalFabricConfig;
use kxed_resident::ResidentSettings;
use kxed_task::TaskSettings;

#[derive(Clone)]
pub struct RuntimeConfig {
    pub(crate) inner: InternalFabricConfig,
    repository: ConfigRepository,
    server: ServerBindings,
    task: TaskSettings,
    task_storage: TaskStorageBackend,
    resident: ResidentSettings,
}

pub(crate) struct RuntimeConfigParts {
    pub(crate) fabric: InternalFabricConfig,
    pub(crate) repository: ConfigRepository,
    pub(crate) server: ServerBindings,
    pub(crate) task: TaskSettings,
    pub(crate) task_storage: TaskStorageBackend,
    pub(crate) resident: ResidentSettings,
}

impl RuntimeConfig {
    pub fn load() -> Result<Self> {
        Self::from_repository(ConfigLoader::new().load()?)
    }

    pub fn from_repository(repository: ConfigRepository) -> Result<Self> {
        let server = repository.section::<ServerSection>()?;
        let tasks = repository.section::<TasksSection>()?;
        let residents = repository.section::<ResidentsSection>()?;
        let dispatch = repository.section::<DispatchSection>()?;
        // 审计 id 类型决定认证与各表写入的列值，配置错误要在任何 plugin 启动前失败。
        repository.section::<kxed_core::audit::AuditConfig>()?;
        let mut inner = InternalFabricConfig::from_repository(&repository)?;
        inner.capabilities = process_capabilities(&server, &tasks);
        let mut server = ServerBindings::try_from(server.as_ref())?;
        server.limits.dispatch_timeout = dispatch.timeout();
        if !inner.seeds.is_empty() {
            server.limits.dispatch_expected_nodes = repository
                .get::<Option<u16>>("fabric.placement.expected_nodes")
                .ok()
                .flatten()
                .map_or(0, usize::from);
        }
        server.serve.static_mounts = repository.section::<StaticFilesSection>()?.mounts()?;
        repository.section::<crate::telemetry::TelemetrySection>()?;
        Ok(Self {
            inner,
            repository,
            server,
            task: tasks.settings()?,
            task_storage: tasks.storage()?,
            resident: residents.settings()?,
        })
    }

    /// 测试和 embedding 场景使用 loopback listener 与临时内部 runtime port。
    pub fn ephemeral() -> Result<Self> {
        let repository = ConfigLoader::testing()
            .with_override("fabric.cluster.bind", "127.0.0.1:0")?
            .with_override("fabric.gossip.bind", "127.0.0.1:0")?
            .with_override("server.http.bind", "127.0.0.1:0")?
            .with_override("server.tcp.bind", "127.0.0.1:0")?
            .with_override("server.udp.bind", "127.0.0.1:0")?
            .with_override("tasks.storage.url", "sqlite::memory:")?
            .load()?;
        Self::from_repository(repository)
    }

    pub fn repository(&self) -> &ConfigRepository {
        &self.repository
    }

    pub(crate) fn listener_binds(&self) -> (&super::ListenerBinds, &super::ListenerBinds) {
        (&self.server.tcp, &self.server.udp)
    }

    pub(crate) fn into_parts(self) -> RuntimeConfigParts {
        RuntimeConfigParts {
            fabric: self.inner,
            repository: self.repository,
            server: self.server,
            task: self.task,
            task_storage: self.task_storage,
            resident: self.resident,
        }
    }

    #[cfg(test)]
    pub(crate) fn into_inner(self) -> InternalFabricConfig {
        self.inner
    }
}
