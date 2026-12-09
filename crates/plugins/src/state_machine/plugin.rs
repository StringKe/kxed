use crate::state_machine::config::{StateMachineBackendKind, StateMachineConfig};
use crate::state_machine::runtime::StateMachineHandle;
use crate::state_machine::store::{MemoryStateMachineStore, StateMachineStore};
use crate::state_machine::StateMachineTables;
use kxed_core::database::TableNameError;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::Arc;

const PROCESS_LOCAL_MEMORY: &str = "state_machine.backend = \"memory\" stores instances in process memory and loses transitions across restarts or peers; use state_machine.backend = \"database\" with SeaOrmPlugin or \"redis\" with RedisPlugin (facade feature state-machine-redis or cluster-backends), or set fabric.allow_process_local = [\"state_machine\"]";

enum StoreSource {
    Configured,
    Adapter(Option<Arc<dyn StateMachineStore>>),
}

/// [`StateMachinePlugin`] 注册后向插件依赖图提供的状态机能力标记。
pub struct StateMachineCapability;

impl PluginCapability for StateMachineCapability {}

/// 状态机插件，负责按配置或显式适配器装配 [`StateMachineHandle`] 并注入应用状态。
pub struct StateMachinePlugin {
    source: StoreSource,
    tables: Result<StateMachineTables, TableNameError>,
}

impl StateMachinePlugin {
    /// 按 `[state_machine] backend` 配置选择存储适配器：`memory`（默认）、`database` 或 `redis`。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
            tables: Ok(StateMachineTables::default()),
        }
    }

    /// 注入自定义 [`StateMachineStore`] 适配器（此时不得在配置文件中再写 `state_machine.backend`）。
    pub fn adapter(store: impl StateMachineStore) -> Self {
        Self {
            source: StoreSource::Adapter(Some(Arc::new(store))),
            tables: Ok(StateMachineTables::default()),
        }
    }

    /// 为 SQL 状态机后端配置统一表名前缀（`<prefix>_sm_instances` 与 `<prefix>_sm_transitions`）；非法前缀将在配置校验与启动阶段被拒绝。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables = StateMachineTables::with_prefix(prefix.as_ref());
        self
    }

    /// 为 SQL 状态机后端逐表覆写物理表名；非法或重复表名将在配置校验与启动阶段被拒绝。
    #[must_use]
    pub fn with_tables(mut self, tables: StateMachineTables) -> Self {
        self.tables = tables.validate().map(|()| tables);
        self
    }

    fn resolve_tables(&self) -> PluginResult<&StateMachineTables> {
        self.tables
            .as_ref()
            .map_err(|error| PluginError::config(error.to_string()))
    }
}

impl Default for StateMachinePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for StateMachinePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<StateMachineCapability>();
        #[cfg(feature = "state-machine-redis")]
        if matches!(self.source, StoreSource::Configured) {
            declaration.after::<crate::redis::RedisPlugin>();
        }
        #[cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        ))]
        if matches!(self.source, StoreSource::Configured) {
            declaration.after::<crate::seaorm::SeaOrmPlugin>();
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if !matches!(self.source, StoreSource::Configured) {
            return Ok(Vec::new());
        }
        let config = probe.config::<StateMachineConfig>()?;
        Ok(match config.backend {
            StateMachineBackendKind::Memory => vec![ProcessLocalUse::new(
                ProcessLocalSurface::StateMachine,
                PROCESS_LOCAL_MEMORY,
            )],
            StateMachineBackendKind::Redis | StateMachineBackendKind::Database => Vec::new(),
        })
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<StateMachineConfig>()?;
        validate_backend_requirements(probe, config.backend)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.resolve_tables()?;
        let config = probe.config::<StateMachineConfig>()?;
        match &self.source {
            StoreSource::Configured => validate_backend_requirements(probe, config.backend),
            StoreSource::Adapter(_) if !probe.configured("state_machine.backend")? => Ok(()),
            StoreSource::Adapter(_) => Err(PluginError::message(
                "state_machine.backend only applies to StateMachinePlugin::new(); remove state_machine.backend when using StateMachinePlugin::adapter",
            )),
        }
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<StateMachineConfig>()?;
        let tables = self.resolve_tables()?.clone();
        let handle = match &mut self.source {
            StoreSource::Adapter(slot) => {
                let store = slot.take().ok_or_else(|| {
                    PluginError::message("state machine adapter was already consumed")
                })?;
                StateMachineHandle::new(store, config.backend_timeout)
            }
            StoreSource::Configured => install_configured(&ctx, &config, &tables).await?,
        };
        ctx.provide(handle)?;
        Ok(())
    }
}

fn validate_backend_requirements(
    probe: &ProcessLocalProbe,
    backend: StateMachineBackendKind,
) -> PluginResult {
    match backend {
        StateMachineBackendKind::Memory => Ok(()),
        StateMachineBackendKind::Redis => check_redis(probe),
        StateMachineBackendKind::Database => check_database(probe),
    }
}

#[cfg(feature = "state-machine-redis")]
fn check_redis(probe: &ProcessLocalProbe) -> PluginResult {
    if crate::redis::RedisPlugin::provides_pool(probe)? {
        return Ok(());
    }
    Err(PluginError::message(
        "state_machine.backend = \"redis\" requires RedisPlugin and redis.url",
    ))
}

#[cfg(not(feature = "state-machine-redis"))]
fn check_redis(_: &ProcessLocalProbe) -> PluginResult {
    Err(PluginError::message(
        "state_machine.backend = \"redis\" requires the kxed feature `state-machine-redis` or `cluster-backends` (kxed-plugins feature `state-machine-redis`)",
    ))
}

#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
fn check_database(probe: &ProcessLocalProbe) -> PluginResult {
    if probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Ok(());
    }
    Err(PluginError::message(
        "state_machine.backend = \"database\" requires SeaOrmPlugin and database.url",
    ))
}

#[cfg(not(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
)))]
fn check_database(_: &ProcessLocalProbe) -> PluginResult {
    Err(PluginError::message(
        "state_machine.backend = \"database\" requires any `seaorm-*` feature (or kxed-plugins feature `state-machine-sql`) and SeaOrmPlugin",
    ))
}

async fn install_configured(
    ctx: &PluginRun,
    config: &StateMachineConfig,
    #[cfg_attr(
        not(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )),
        expect(unused_variables)
    )]
    tables: &StateMachineTables,
) -> PluginResult<StateMachineHandle> {
    match config.backend {
        StateMachineBackendKind::Memory => {
            if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
                if !topology.acknowledges_process_local(ProcessLocalSurface::StateMachine) {
                    topology.when_clustered(|| {
                        tracing::warn!(
                            "state_machine: this process is part of a cluster but state_machine.backend = \"memory\" is process-local; use state_machine.backend = \"database\" with SeaOrmPlugin or \"redis\" with RedisPlugin (facade feature state-machine-redis or cluster-backends)"
                        );
                    });
                }
            }
            let store = MemoryStateMachineStore::new(config.max_history_per_entity);
            Ok(StateMachineHandle::new(
                Arc::new(store),
                config.backend_timeout,
            ))
        }
        #[cfg(feature = "state-machine-redis")]
        StateMachineBackendKind::Redis => {
            let pool = ctx.require_state::<crate::redis::RedisPool>()?;
            let prefix = if ctx
                .process_local_probe()?
                .configured("state_machine.redis_key_prefix")?
            {
                config.redis_key_prefix.clone()
            } else {
                ctx.config::<kxed_core::crypto::AppConfig>()?
                    .redis_prefix("sm")
            };
            let store = crate::state_machine::store::RedisStateMachineStore::new(
                pool.as_ref().clone(),
                prefix,
                config.max_history_per_entity,
            );
            Ok(StateMachineHandle::new(
                Arc::new(store),
                config.backend_timeout,
            ))
        }
        #[cfg(not(feature = "state-machine-redis"))]
        StateMachineBackendKind::Redis => Err(PluginError::config(
            "state_machine.backend = \"redis\" requires the kxed feature `state-machine-redis` or `cluster-backends` (kxed-plugins feature `state-machine-redis`)",
        )),
        #[cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        ))]
        StateMachineBackendKind::Database => {
            let db = ctx.require_state::<sea_orm::DatabaseConnection>()?;
            crate::state_machine::store::SqlStateMachineStore::migrate_with_tables(&db, tables)
                .await
                .map_err(|error| PluginError::context("state machine migration", error))?;
            let store = crate::state_machine::store::SqlStateMachineStore::new((*db).clone())
                .map_err(|error| PluginError::context("state machine sql store", error))?
                .with_tables(tables.clone())
                .map_err(|error| PluginError::config(error.to_string()))?;
            Ok(StateMachineHandle::with_sql(store, config.backend_timeout))
        }
        #[cfg(not(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))]
        StateMachineBackendKind::Database => Err(PluginError::config(
            "state_machine.backend = \"database\" requires any `seaorm-*` feature (or kxed-plugins feature `state-machine-sql`) and SeaOrmPlugin",
        )),
    }
}
