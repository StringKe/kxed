//! 可靠推送：为 `delivery = reliable` 的 subscription 分配每 topic 单调序号并保留日志，断线重连按序号补发。
//! 插件提供 [`ReliablePush`] 的宿主实现，没有它时 `delivery = reliable` 的订阅启动失败。

mod config;
mod memory;
#[cfg(feature = "reliable-push-redis")]
mod redis;
#[cfg(feature = "reliable-push-sql")]
mod sql;
mod tables;

pub use config::{ReliablePushBackendKind, ReliablePushConfig};
#[cfg(feature = "reliable-push-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "reliable-push-sql")))]
pub use sql::{reliable_push_migrations, reliable_push_migrations_with_tables, SqlPush};
pub use tables::{
    ReliablePushTables, ReliablePushTablesError, DEFAULT_EVENTS_TABLE, DEFAULT_TOPICS_TABLE,
};

use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use kxed_runtime::procedure::{ReliablePush, SharedReliablePush};
use std::sync::Arc;

/// 为新建或重建的主题生成稳定、非空、仅含小写十六进制字符的 16 字节代际标识。
pub(crate) fn new_epoch() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::UNIX_EPOCH;

    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u128, |elapsed| elapsed.as_nanos());
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(seq);
    hasher.write_u128(nanos);
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

const PROCESS_LOCAL_MEMORY: &str = "reliable_push.backend = \"memory\" numbers and buffers events per process, so clients reconnecting to another node cannot resume by seq; set reliable_push.backend = \"redis\" with RedisPlugin (facade feature reliable-push-redis) or reliable_push.backend = \"database\" with shared SeaOrmPlugin (facade feature reliable-push-sql), or set fabric.allow_process_local = [\"reliable_push\"]";
#[cfg(feature = "reliable-push-sql")]
const PROCESS_LOCAL_DATABASE: &str = "reliable_push.backend = \"database\" points at an in-memory SQLite database, so clients reconnecting to another node cannot resume by seq; use PostgreSQL/MySQL/TiDB, switch to reliable_push.backend = \"redis\", or set fabric.allow_process_local = [\"reliable_push\"]";

/// 可靠推送插件：默认使用进程内内存后端；配置 `reliable_push.backend = "redis"`（别名 `"valkey"`）或 `"database"`（别名 `"sql"`）时支持跨进程与重启后按序号补发。
#[derive(Default)]
pub struct ReliablePushPlugin {
    custom_store: Option<Arc<dyn ReliablePush>>,
    tables: ReliablePushTables,
    table_error: Option<String>,
}

impl ReliablePushPlugin {
    /// 创建默认可靠推送插件实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 直接注入自定义 [`ReliablePush`] 存储实现（启动时优先使用，跳过内置 Memory/Redis/SQL 装配）。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn ReliablePush>) -> Self {
        self.custom_store = Some(store);
        self
    }

    /// 为 SQL 后端设置统一表名前缀（如 `"app"` 或 `"app_"` -> `app_reliable_push_topics` / `app_reliable_push_events`）。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        match ReliablePushTables::with_prefix(prefix.as_ref()) {
            Ok(tables) => {
                self.tables = tables;
                self.table_error = None;
            }
            Err(err) => {
                self.table_error = Some(err.to_string());
            }
        }
        self
    }

    /// 为 SQL 后端逐表覆写表名配置（默认 `kxed_reliable_push_topics` / `kxed_reliable_push_events`）。
    #[must_use]
    pub fn with_tables(mut self, tables: ReliablePushTables) -> Self {
        self.tables = tables;
        self.table_error = None;
        self
    }

    fn validate_tables(&self) -> PluginResult {
        if let Some(err) = &self.table_error {
            return Err(PluginError::config(err.clone()));
        }
        self.tables
            .validate()
            .map_err(|err| PluginError::config(err.to_string()))
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Memory,
    Redis,
    Database { process_local: bool },
}

fn choose(probe: &ProcessLocalProbe, backend: ReliablePushBackendKind) -> PluginResult<Choice> {
    match backend {
        ReliablePushBackendKind::Memory => Ok(Choice::Memory),
        ReliablePushBackendKind::Redis if pool_provided(probe)? => Ok(Choice::Redis),
        ReliablePushBackendKind::Redis => Err(redis_missing()),
        ReliablePushBackendKind::Database => database_choice(probe),
    }
}

fn redis_missing() -> PluginError {
    PluginError::config(if cfg!(feature = "reliable-push-redis") {
        "reliable_push.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "reliable_push.backend = \"redis\" requires the kxed feature `reliable-push-redis` or `cluster-backends` (kxed-plugins feature `reliable-push-redis`)"
    })
}

fn database_missing() -> PluginError {
    PluginError::config(if cfg!(feature = "reliable-push-sql") {
        "reliable_push.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url"
    } else {
        "reliable_push.backend = \"database\" requires the kxed feature `reliable-push-sql` (kxed-plugins feature `reliable-push-sql`) and a registered SeaOrmPlugin"
    })
}

#[cfg(feature = "reliable-push-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    crate::redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "reliable-push-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

#[cfg(feature = "reliable-push-sql")]
fn database_choice(probe: &ProcessLocalProbe) -> PluginResult<Choice> {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(database_missing());
    }
    let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
    Ok(Choice::Database {
        process_local: database.is_process_local(),
    })
}

#[cfg(not(feature = "reliable-push-sql"))]
fn database_choice(_: &ProcessLocalProbe) -> PluginResult<Choice> {
    Err(database_missing())
}

impl Plugin for ReliablePushPlugin {
    fn declare(&self, _declaration: &mut PluginDeclaration) {
        if self.custom_store.is_some() {
            return;
        }
        #[cfg(feature = "reliable-push-redis")]
        _declaration.after::<crate::redis::RedisPlugin>();
        #[cfg(feature = "reliable-push-sql")]
        _declaration.after::<crate::seaorm::SeaOrmPlugin>();
        #[cfg(all(feature = "reliable-push-sql", feature = "seaorm-migration"))]
        if self.table_error.is_none() && self.tables.validate().is_ok() {
            let tables = self.tables.clone();
            _declaration.publish(crate::seaorm::PluginMigrations::new(
                "reliable_push",
                crate::seaorm::PRIORITY_PLUGIN,
                move || reliable_push_migrations_with_tables(tables.clone()),
            ));
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if self.custom_store.is_some() {
            return Ok(Vec::new());
        }
        let config = probe.config::<ReliablePushConfig>()?;
        let detail = match choose(probe, config.backend)? {
            Choice::Memory => Some(PROCESS_LOCAL_MEMORY),
            Choice::Redis => None,
            #[cfg(feature = "reliable-push-sql")]
            Choice::Database {
                process_local: true,
            } => Some(PROCESS_LOCAL_DATABASE),
            #[cfg(not(feature = "reliable-push-sql"))]
            Choice::Database {
                process_local: true,
            } => unreachable!("checked by database_choice"),
            Choice::Database {
                process_local: false,
            } => None,
        };
        Ok(detail
            .into_iter()
            .map(|reason| ProcessLocalUse::new(ProcessLocalSurface::ReliablePush, reason))
            .collect())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.validate_tables()?;
        if self.custom_store.is_some() {
            return Ok(());
        }
        Self::check_type_config(probe)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<ReliablePushConfig>()?;
        choose(probe, config.backend).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.validate_tables()?;
        if let Some(store) = self.custom_store.clone() {
            ctx.provide(SharedReliablePush::new(store))?;
            return Ok(());
        }
        let config = ctx.config::<ReliablePushConfig>()?;
        let probe = ctx.process_local_probe()?;
        let choice = choose(&probe, config.backend)?;
        let push: Arc<dyn ReliablePush> = match choice {
            Choice::Memory => {
                if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
                    topology.when_clustered(|| {
                        tracing::warn!("reliable_push: this process is part of a cluster but reliable_push.backend = \"memory\" is process-local; set reliable_push.backend = \"redis\" with RedisPlugin (facade feature reliable-push-redis) or reliable_push.backend = \"database\" with shared SeaOrmPlugin (facade feature reliable-push-sql)");
                    });
                }
                Arc::new(memory::MemoryPush::new(config.retention, config.ttl))
            }
            Choice::Redis => {
                #[cfg(feature = "reliable-push-redis")]
                {
                    let pool = ctx.require_state::<crate::redis::RedisPool>()?;
                    let key_prefix = if probe.configured("reliable_push.key_prefix")? {
                        config.key_prefix.clone()
                    } else {
                        ctx.config::<kxed_core::crypto::AppConfig>()?
                            .redis_prefix("push:")
                    };
                    Arc::new(crate::reliable_push::redis::RedisPush::new(
                        (*pool).clone(),
                        config.retention,
                        config.ttl,
                        key_prefix,
                    ))
                }
                #[cfg(not(feature = "reliable-push-redis"))]
                unreachable!("checked by choose")
            }
            Choice::Database { process_local } => {
                #[cfg(feature = "reliable-push-sql")]
                {
                    if process_local {
                        if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
                            topology.when_clustered(|| {
                                tracing::warn!("reliable_push: this process is part of a cluster but reliable_push.backend = \"database\" points at a process-local SQLite database; use PostgreSQL/MySQL/TiDB or reliable_push.backend = \"redis\"");
                            });
                        }
                    }
                    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
                    let namespace = ctx
                        .config::<kxed_core::crypto::AppConfig>()?
                        .namespace("kxed");
                    sql::SqlPush::migrate_with_tables(&database, &self.tables)
                        .await
                        .map_err(|error| {
                            PluginError::context("reliable_push table migration", error)
                        })?;
                    let sql_push =
                        sql::SqlPush::new((*database).clone(), config.retention, config.ttl)
                            .with_tables(self.tables.clone())
                            .map_err(|error| PluginError::config(error.to_string()))?
                            .with_namespace(namespace);
                    Arc::new(sql_push)
                }
                #[cfg(not(feature = "reliable-push-sql"))]
                {
                    let _ = process_local;
                    unreachable!("checked by choose")
                }
            }
        };
        ctx.provide(SharedReliablePush::new(push))?;
        Ok(())
    }
}

#[cfg(all(test, feature = "reliable-push-sql"))]
mod plugin_tests {
    use super::*;
    use kxed_core::plugin::PluginId;
    use kxed_core::ConfigLoader;

    fn probe_with(overrides: &[(&str, &str)], registered: &[PluginId]) -> ProcessLocalProbe {
        let mut loader = ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, *value).unwrap();
        }
        let repo = loader.load().unwrap();
        ProcessLocalProbe::new(repo, registered.to_vec())
    }

    #[test]
    fn database_backend_without_seaorm_plugin_fails_config_check() {
        let probe = probe_with(&[("reliable_push.backend", "sql")], &[]);
        let error = ReliablePushPlugin::check_type_config(&probe)
            .expect_err("database backend without SeaOrmPlugin must fail");
        assert!(
            error.to_string().contains("SeaOrmPlugin"),
            "error should guide SeaOrmPlugin registration: {error}"
        );
    }

    #[cfg(feature = "seaorm-sqlite")]
    #[test]
    fn database_backend_reports_process_local_for_sqlite_memory_and_shared_for_file_db() {
        let registered = [PluginId::of::<crate::seaorm::SeaOrmPlugin>()];
        let sqlite_probe = probe_with(
            &[
                ("reliable_push.backend", "database"),
                ("database.url", "sqlite::memory:"),
            ],
            &registered,
        );
        let surfaces = ReliablePushPlugin::new()
            .process_local_surfaces(&sqlite_probe)
            .unwrap();
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].surface, ProcessLocalSurface::ReliablePush);

        let file_probe = probe_with(
            &[
                ("reliable_push.backend", "sql"),
                ("database.url", "sqlite:///tmp/kxed-reliable-push-shared.db"),
            ],
            &registered,
        );
        let shared = ReliablePushPlugin::new()
            .process_local_surfaces(&file_probe)
            .unwrap();
        assert!(
            shared.is_empty(),
            "non-memory database is not process-local"
        );
    }
}
