//! `StateMachinePlugin` 后端选择、预检诊断与存储装配辅助。

use crate::state_machine::StateMachineTables;
use crate::state_machine::config::{StateMachineBackendKind, StateMachineConfig};
use crate::state_machine::runtime::StateMachineHandle;
use crate::state_machine::store::MemoryStateMachineStore;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{ProcessLocalSurface, ProcessTopology};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Memory,
    Redis,
    Database { process_local: bool },
}

pub(super) fn choose(
    probe: &ProcessLocalProbe,
    backend: StateMachineBackendKind,
) -> PluginResult<Choice> {
    match backend {
        StateMachineBackendKind::Memory => Ok(Choice::Memory),
        StateMachineBackendKind::Redis => check_redis(probe).map(|()| Choice::Redis),
        StateMachineBackendKind::Database => {
            check_database(probe).map(|process_local| Choice::Database { process_local })
        }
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
fn check_database(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(PluginError::message(
            "state_machine.backend = \"database\" requires SeaOrmPlugin and database.url",
        ));
    }
    let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
    Ok(database.is_process_local())
}

#[cfg(not(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
)))]
fn check_database(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Err(PluginError::message(
        "state_machine.backend = \"database\" requires any `seaorm-*` feature (or kxed-plugins feature `state-machine-sql`) and SeaOrmPlugin",
    ))
}

pub(super) async fn install_configured(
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
    let probe = ctx.process_local_probe()?;
    match choose(&probe, config.backend)? {
        Choice::Memory => {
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
        Choice::Redis => {
            let pool = ctx.require_state::<crate::redis::RedisPool>()?;
            let prefix = if probe.configured("state_machine.redis_key_prefix")? {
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
        Choice::Redis => unreachable!("checked by choose"),
        #[cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        ))]
        Choice::Database { process_local } => {
            if process_local {
                if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
                    if !topology.acknowledges_process_local(ProcessLocalSurface::StateMachine) {
                        topology.when_clustered(|| {
                            tracing::warn!(
                                "state_machine: this process is part of a cluster but state_machine.backend = \"database\" points at an in-memory SQLite database; use PostgreSQL/MySQL/TiDB or \"redis\""
                            );
                        });
                    }
                }
            }
            let db = ctx.require_state::<sea_orm::DatabaseConnection>()?;
            if !CommandProcess::is_active(&ctx.app_state()) {
                crate::state_machine::store::SqlStateMachineStore::migrate_with_tables(&db, tables)
                    .await
                    .map_err(|error| PluginError::context("state machine migration", error))?;
            }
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
        Choice::Database { .. } => unreachable!("checked by choose"),
    }
}
