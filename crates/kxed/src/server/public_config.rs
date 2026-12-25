use super::config::{
    DispatchConfig, ResidentsConfig, ServerBindings, ServerConfig, StaticFilesConfig,
    TaskStorageBackend, TasksConfig, process_capabilities,
};
use crate::Result;
#[cfg(any(test, feature = "testing"))]
use kxed_core::ConfigLoader;
use kxed_core::ConfigRepository;
use kxed_runtime::fabric::FabricSettings as InternalFabricConfig;
use kxed_runtime::resident::ResidentSettings;
use kxed_runtime::task::TaskSettings;

/// 框架 section 一次读全后的进程配置；应用只经 [`crate::App::config`] 传入 `ConfigLoader`。
#[derive(Clone)]
pub(crate) struct RuntimeConfig {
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
    pub(crate) fn from_repository(repository: ConfigRepository) -> Result<Self> {
        let server = repository.config::<ServerConfig>()?;
        let tasks = repository.config::<TasksConfig>()?;
        let residents = repository.config::<ResidentsConfig>()?;
        let dispatch = repository.config::<DispatchConfig>()?;
        // 审计 id 类型决定认证与各表写入的列值，配置错误要在任何 plugin 启动前失败。
        repository.config::<kxed_core::audit::AuditConfig>()?;
        let mut inner = InternalFabricConfig::from_repository(&repository)?;
        inner.capabilities = process_capabilities(&server, &tasks);
        let mut server = ServerBindings::try_from(server.as_ref())?;
        server.limits.dispatch_timeout = dispatch.timeout();
        if inner.starts_clustered() {
            server.limits.dispatch_expected_nodes = repository
                .get::<Option<u16>>("fabric.placement.expected_nodes")
                .ok()
                .flatten()
                .map_or(0, usize::from);
        }
        let static_files = repository.config::<StaticFilesConfig>()?;
        server.serve.static_mounts = static_files.mounts()?;
        server.serve.static_spas = static_files.spas()?;
        repository.config::<crate::telemetry::TelemetryConfig>()?;
        let task_storage = tasks.storage(&repository)?;
        let resident = residents.settings_for_shutdown(server.limits.shutdown.timeout)?;
        let mut task = tasks.settings()?;
        // 调度资格以 ProcessCapabilities 为唯一来源，防止 server.role = "web" 保留 scheduling_enabled = true。
        task.scheduling_enabled = inner
            .capabilities
            .contains(kxed_core::ProcessCapabilities::TASK_SCHEDULING);
        Ok(Self {
            inner,
            repository,
            server,
            task,
            task_storage,
            resident,
        })
    }

    /// 测试场景的配置：loopback listener、临时内部 runtime port；Task 存储什么都没写时有 `task-sqlite` 就是内存 SQLite 而不是缺省文件。
    #[cfg(test)]
    pub(crate) fn ephemeral() -> Result<ConfigLoader> {
        Self::ephemeral_on(ConfigLoader::testing())
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn ephemeral_on(loader: ConfigLoader) -> Result<ConfigLoader> {
        let loader = loader
            .with_override("fabric.cluster.bind", "127.0.0.1:0")?
            .with_override("fabric.gossip.bind", "127.0.0.1:0")?
            .with_override("server.http.bind", "127.0.0.1:0")?
            .with_override("server.tcp.bind", "127.0.0.1:0")?
            .with_override("server.udp.bind", "127.0.0.1:0")?;
        #[cfg(feature = "task-sqlite")]
        let loader = loader.with_section_default("tasks.storage.url", "sqlite::memory:")?;
        Ok(loader)
    }

    pub(crate) fn repository(&self) -> &ConfigRepository {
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

#[cfg(test)]
mod tests {
    use super::RuntimeConfig;
    use kxed_core::ConfigLoader;

    #[test]
    fn dispatch_expected_nodes_tracks_starts_clustered_across_discovery_modes() {
        for mode in [
            None,
            Some("none"),
            Some("multicast"),
            Some("storage"),
            Some("seeds"),
        ] {
            let clustered = !matches!(mode, None | Some("none"));
            let mut loader = ConfigLoader::testing();
            if let Some(mode) = mode {
                loader = loader.with_override("fabric.discovery.mode", mode).unwrap();
            }
            if mode == Some("seeds") {
                loader = loader
                    .with_override("fabric.seeds", ["127.0.0.1:7911"])
                    .unwrap();
            }
            let sizes = if clustered {
                1..=kxed_runtime::fabric::MAX_NODES + 1
            } else {
                1..=1
            };
            for nodes in sizes {
                let repo = loader
                    .clone()
                    .with_override("fabric.placement.expected_nodes", nodes)
                    .unwrap()
                    .load()
                    .unwrap();
                let config = RuntimeConfig::from_repository(repo);
                if clustered && nodes == 1 {
                    let err = config.err().expect("cluster quorum").to_string();
                    assert!(err.contains("quorum"), "{mode:?}: {err}");
                } else if nodes > kxed_runtime::fabric::MAX_NODES {
                    let err = config.err().expect("cluster capacity").to_string();
                    assert!(err.contains("expected_nodes"), "{mode:?}: {err}");
                } else {
                    assert_eq!(
                        config
                            .unwrap()
                            .into_parts()
                            .server
                            .limits
                            .dispatch_expected_nodes,
                        if clustered { nodes } else { 0 },
                        "mode={mode:?}, nodes={nodes}"
                    );
                }
            }
        }
    }

    #[test]
    fn task_scheduling_enabled_follows_process_capabilities_across_roles() {
        use kxed_core::ProcessCapabilities;

        for (role, cfg_exec, cfg_sched, expect_exec, expect_sched) in [
            ("web", true, true, false, false),
            ("web", false, false, false, false),
            ("worker", true, true, true, true),
            ("worker", true, false, true, false),
            ("worker", false, true, false, true),
            ("worker", false, false, false, false),
            ("all", true, true, true, true),
            ("all", true, false, true, false),
            ("all", false, true, false, true),
            ("all", false, false, false, false),
        ] {
            let repo = ConfigLoader::testing()
                .with_override("server.role", role)
                .unwrap()
                .with_override("tasks.execution.enabled", cfg_exec)
                .unwrap()
                .with_override("tasks.scheduling.enabled", cfg_sched)
                .unwrap()
                .load()
                .unwrap();
            let parts = RuntimeConfig::from_repository(repo).unwrap().into_parts();
            assert_eq!(
                parts
                    .fabric
                    .capabilities
                    .contains(ProcessCapabilities::TASK_EXECUTION),
                expect_exec,
                "role={role}, exec={cfg_exec}, sched={cfg_sched}"
            );
            assert_eq!(
                parts
                    .fabric
                    .capabilities
                    .contains(ProcessCapabilities::TASK_SCHEDULING),
                expect_sched,
                "role={role}, exec={cfg_exec}, sched={cfg_sched}"
            );
            assert_eq!(
                parts.task.scheduling_enabled, expect_sched,
                "role={role}, exec={cfg_exec}, sched={cfg_sched}"
            );
        }
    }
}
