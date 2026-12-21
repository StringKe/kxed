use crate::state_machine::config::StateMachineConfig;
use crate::state_machine::events::{StateMachineEventEmitter, StateMachineEventListener};
use crate::state_machine::runtime::StateMachineHandle;
use crate::state_machine::select::{choose, install_configured, Choice};
use crate::state_machine::store::StateMachineStore;
use crate::state_machine::StateMachineTables;
use kxed_core::database::TableNameError;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};
#[cfg(all(
    any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ),
    feature = "seaorm-migration"
))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const PROCESS_LOCAL_MEMORY: &str = "state_machine.backend = \"memory\" stores instances in process memory and loses transitions across restarts or peers; use state_machine.backend = \"database\" with SeaOrmPlugin or \"redis\" with RedisPlugin (facade feature state-machine-redis or cluster-backends), or set fabric.allow_process_local = [\"state_machine\"]";
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
const PROCESS_LOCAL_DATABASE: &str = "state_machine.backend = \"database\" points at an in-memory SQLite database, so instances are lost across restarts or peers; use PostgreSQL/MySQL/TiDB, switch to state_machine.backend = \"redis\", or set fabric.allow_process_local = [\"state_machine\"]";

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
    listeners: Vec<StateMachineEventListener>,
    #[cfg(all(
        any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        ),
        feature = "seaorm-migration"
    ))]
    sql_migrations_active: Arc<AtomicBool>,
}

impl StateMachinePlugin {
    fn from_source(source: StoreSource) -> Self {
        Self {
            source,
            tables: Ok(StateMachineTables::default()),
            listeners: Vec::new(),
            #[cfg(all(
                any(
                    feature = "state-machine-sql",
                    all(feature = "state-machine", feature = "seaorm")
                ),
                feature = "seaorm-migration"
            ))]
            sql_migrations_active: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 按 `[state_machine] backend` 配置选择存储适配器：`memory`（默认）、`database` 或 `redis`。
    pub fn new() -> Self {
        Self::from_source(StoreSource::Configured)
    }

    /// 注入自定义 [`StateMachineStore`] 适配器（此时不得在配置文件中再写 `state_machine.backend`）。
    pub fn adapter(store: impl StateMachineStore) -> Self {
        Self::from_source(StoreSource::Adapter(Some(Arc::new(store))))
    }

    /// 注册标准脱敏事件回调钩子（创建、状态转移与拒绝时同步通知）。
    #[must_use]
    pub fn with_event_listener(mut self, listener: StateMachineEventListener) -> Self {
        self.listeners.push(listener);
        self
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
            #[cfg(feature = "seaorm-migration")]
            if let Ok(tables) = self.tables.as_ref() {
                let tables = tables.clone();
                let active = Arc::clone(&self.sql_migrations_active);
                declaration.publish(crate::seaorm::PluginMigrations::new(
                    "state_machine",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || {
                        if active.load(Ordering::Acquire) {
                            crate::state_machine::state_machine_migrations_with_tables(
                                tables.clone(),
                            )
                        } else {
                            Vec::new()
                        }
                    },
                ));
            }
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(
            crate::state_machine::trace::StateMachineTraceContributor,
        ))?;
        #[cfg(all(
            any(
                feature = "state-machine-sql",
                all(feature = "state-machine", feature = "seaorm")
            ),
            feature = "seaorm-migration"
        ))]
        if matches!(self.source, StoreSource::Configured) {
            let probe = ctx.process_local_probe()?;
            let config = ctx.config::<StateMachineConfig>()?;
            let is_sql = matches!(choose(&probe, config.backend)?, Choice::Database { .. });
            self.sql_migrations_active.store(is_sql, Ordering::Release);
        }
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if !matches!(self.source, StoreSource::Configured) {
            return Ok(Vec::new());
        }
        let config = probe.config::<StateMachineConfig>()?;
        let detail = match choose(probe, config.backend)? {
            Choice::Memory => Some(PROCESS_LOCAL_MEMORY),
            Choice::Redis
            | Choice::Database {
                process_local: false,
            } => None,
            #[cfg(any(
                feature = "state-machine-sql",
                all(feature = "state-machine", feature = "seaorm")
            ))]
            Choice::Database {
                process_local: true,
            } => Some(PROCESS_LOCAL_DATABASE),
            #[cfg(not(any(
                feature = "state-machine-sql",
                all(feature = "state-machine", feature = "seaorm")
            )))]
            Choice::Database {
                process_local: true,
            } => unreachable!("checked by choose"),
        };
        Ok(detail
            .into_iter()
            .map(|reason| ProcessLocalUse::new(ProcessLocalSurface::StateMachine, reason))
            .collect())
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<StateMachineConfig>()?;
        choose(probe, config.backend).map(drop)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.resolve_tables()?;
        match &self.source {
            StoreSource::Configured => Self::check_type_config(probe),
            StoreSource::Adapter(_) => {
                probe.config::<StateMachineConfig>()?;
                if !probe.configured("state_machine.backend")? {
                    Ok(())
                } else {
                    Err(PluginError::message(
                        "state_machine.backend only applies to StateMachinePlugin::new(); remove state_machine.backend when using StateMachinePlugin::adapter",
                    ))
                }
            }
        }
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<StateMachineConfig>()?;
        let tables = self.resolve_tables()?.clone();
        let emitter = StateMachineEventEmitter::new();
        for listener in &self.listeners {
            emitter.add_listener(Arc::clone(listener));
        }
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        let emitter =
            emitter.with_event_service(ctx.app_state().get::<kxed_runtime::event::EventService>());
        let handle = match &mut self.source {
            StoreSource::Adapter(slot) => {
                let store = slot.take().ok_or_else(|| {
                    PluginError::message("state machine adapter was already consumed")
                })?;
                StateMachineHandle::new(store, config.backend_timeout)
            }
            StoreSource::Configured => install_configured(&ctx, &config, &tables).await?,
        };
        ctx.provide(handle.with_event_emitter(emitter))?;
        Ok(())
    }
}
