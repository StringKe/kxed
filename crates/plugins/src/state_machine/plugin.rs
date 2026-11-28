use crate::state_machine::config::{StateMachineBackendKind, StateMachineConfig};
use crate::state_machine::runtime::StateMachineHandle;
use crate::state_machine::store::{MemoryStateMachineStore, StateMachineStore};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use std::sync::Arc;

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
}

impl StateMachinePlugin {
    /// 按 `[state_machine] backend` 配置选择存储适配器：`memory`（默认）、`database` 或 `redis`。
    pub fn new() -> Self {
        Self {
            source: StoreSource::Configured,
        }
    }

    /// 注入自定义 [`StateMachineStore`] 适配器（此时不得在配置文件中再写 `state_machine.backend`）。
    pub fn adapter(store: impl StateMachineStore) -> Self {
        Self {
            source: StoreSource::Adapter(Some(Arc::new(store))),
        }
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

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<StateMachineConfig>()?;
        validate_backend_requirements(probe, config.backend)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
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
        let handle = match &mut self.source {
            StoreSource::Adapter(slot) => {
                let store = slot.take().ok_or_else(|| {
                    PluginError::message("state machine adapter was already consumed")
                })?;
                StateMachineHandle::new(store, config.backend_timeout)
            }
            StoreSource::Configured => install_configured(&ctx, &config).await?,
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
        "state_machine.backend = \"redis\" requires feature `state-machine-redis` (kxed-plugin-state-machine/storage-redis)",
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
        "state_machine.backend = \"database\" requires any `seaorm-*` feature (kxed-plugin-state-machine/storage-sql) and SeaOrmPlugin",
    ))
}

async fn install_configured(
    ctx: &PluginRun,
    config: &StateMachineConfig,
) -> PluginResult<StateMachineHandle> {
    let _ = ctx;
    match config.backend {
        StateMachineBackendKind::Memory => {
            let store = MemoryStateMachineStore::new(config.max_history_per_entity);
            Ok(StateMachineHandle::new(
                Arc::new(store),
                config.backend_timeout,
            ))
        }
        #[cfg(feature = "state-machine-redis")]
        StateMachineBackendKind::Redis => {
            let pool = ctx.require_state::<crate::redis::RedisPool>()?;
            let store = crate::state_machine::store::RedisStateMachineStore::new(
                pool.as_ref().clone(),
                config.redis_key_prefix.clone(),
                config.max_history_per_entity,
            );
            Ok(StateMachineHandle::new(
                Arc::new(store),
                config.backend_timeout,
            ))
        }
        #[cfg(not(feature = "state-machine-redis"))]
        StateMachineBackendKind::Redis => Err(PluginError::config(
            "state_machine.backend = \"redis\" requires feature `state-machine-redis`",
        )),
        #[cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        ))]
        StateMachineBackendKind::Database => {
            let db = ctx.require_state::<sea_orm::DatabaseConnection>()?;
            crate::state_machine::store::SqlStateMachineStore::migrate(&db)
                .await
                .map_err(|error| PluginError::context("state machine migration", error))?;
            let store = crate::state_machine::store::SqlStateMachineStore::new((*db).clone())
                .map_err(|error| PluginError::context("state machine sql store", error))?;
            Ok(StateMachineHandle::with_sql(store, config.backend_timeout))
        }
        #[cfg(not(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))]
        StateMachineBackendKind::Database => Err(PluginError::config(
            "state_machine.backend = \"database\" requires feature `storage-sql`",
        )),
    }
}
