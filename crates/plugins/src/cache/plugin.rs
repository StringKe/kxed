use crate::cache::handle::Backend;
use crate::cache::local::LocalCache;
#[cfg(not(feature = "cache-sql"))]
use crate::cache::select::database_missing;
#[cfg(feature = "cache-redis")]
use crate::cache::select::redis_backend;
#[cfg(not(feature = "cache-redis"))]
use crate::cache::select::redis_missing;
use crate::cache::select::{Choice, choose};
use crate::cache::{Cache, CacheBackend, CacheConfig, CacheScope, CacheTables};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    PluginStopToken, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalUse, ProcessTopology};
use std::sync::Arc;
#[cfg(all(feature = "cache-sql", feature = "seaorm-migration"))]
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::{MissedTickBehavior, interval, timeout};

/// 清空只取退出窗口的一小段，剩余期限留给其后的 plugin。
const CLEAR_FRACTION: f32 = 0.1;
const CLEAR_FLOOR: Duration = Duration::from_millis(250);

/// 与 moka 内部的日志同步间隔一致。
const MAINTENANCE_INTERVAL: Duration = Duration::from_millis(300);

/// 声明缓存与互斥锁能力已注册的能力标记。
pub struct CacheCapability;

impl PluginCapability for CacheCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("CachePlugin::new()", "cache"),
    );
}

/// 周期推进 Moka 待处理维护任务并唤醒写日志满时挂起的写入协程。
async fn maintain(cache: Arc<LocalCache>, stop: PluginStopToken) -> PluginResult {
    let mut tick = interval(MAINTENANCE_INTERVAL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            _ = tick.tick() => cache.run_pending_tasks().await,
        }
    }
}

/// 按 `cache.backend` 或自定义 [`CacheBackend`] 装配缓存并提供 [`Cache`] 与 [`CacheScope`] 的插件。
#[derive(Default)]
pub struct CachePlugin {
    local: Option<Arc<LocalCache>>,
    custom_backend: Option<Arc<dyn CacheBackend>>,
    table_prefix: Option<String>,
    explicit_tables: Option<Result<CacheTables, String>>,
    #[cfg(all(feature = "cache-sql", feature = "seaorm-migration"))]
    sql_migration_tables: Arc<Mutex<Option<CacheTables>>>,
}

impl CachePlugin {
    /// 创建 [`CachePlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注入自定义 [`CacheBackend`]；启用后忽略 `cache.backend` 配置且不强依赖 `RedisPlugin` / `SeaOrmPlugin`。
    #[must_use]
    pub fn with_backend(mut self, backend: Arc<dyn CacheBackend>) -> Self {
        self.custom_backend = Some(backend);
        self
    }

    /// 为 SQL 缓存后端设置统一表前缀（如 `"app"` 或 `"app_"` -> `app_cache_entries`、`app_cache_locks`、`app_cache_meta`、`app_cache_sorted_sets`）。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.table_prefix = Some(prefix.as_ref().to_owned());
        self
    }

    /// 为 SQL 缓存后端显式指定四张物理表名（优先级高于 [`Self::with_table_prefix`] 与全局默认值）。
    #[must_use]
    pub fn with_tables(mut self, tables: CacheTables) -> Self {
        self.explicit_tables = Some(tables.validate().map(|()| tables));
        self
    }

    /// 按「逐表指定 > 插件显式前缀 > `AppStorageDefaults` > 组件默认」顺序解析表名。
    fn resolve_tables(&self, probe: &ProcessLocalProbe) -> PluginResult<CacheTables> {
        if let Some(explicit) = &self.explicit_tables {
            return explicit.clone().map_err(PluginError::config);
        }
        if let Some(prefix) = &self.table_prefix {
            return CacheTables::with_prefix(prefix).map_err(PluginError::config);
        }
        if let Some(default_prefix) = probe.storage_defaults().table_prefix() {
            return CacheTables::with_prefix(default_prefix).map_err(PluginError::config);
        }
        Ok(CacheTables::default())
    }
}

impl Plugin for CachePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<CacheCapability>();
        if self.custom_backend.is_none() {
            #[cfg(feature = "cache-redis")]
            dependencies.after::<crate::redis::RedisPlugin>();
            #[cfg(feature = "cache-sql")]
            dependencies.after::<crate::seaorm::SeaOrmPlugin>();
            #[cfg(all(feature = "cache-sql", feature = "seaorm-migration"))]
            {
                let resolved = Arc::clone(&self.sql_migration_tables);
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "cache",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || {
                        resolved
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone()
                            .map(crate::cache::sql::cache_migrations_unchecked)
                            .unwrap_or_default()
                    },
                ));
            }
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if let Some(custom) = &self.custom_backend {
            return Ok(crate::cache::topology::process_local_use(custom.locality()));
        }
        let choice = choose(probe, probe.config::<CacheConfig>()?.backend)?;
        Ok(crate::cache::topology::process_local_use(choice.locality()))
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        if self.custom_backend.is_some() {
            return Ok(());
        }
        self.resolve_tables(probe)?;
        Self::check_type_config(probe)
    }

    fn build(&mut self, ctx: &mut kxed_core::plugin::PluginBuild) -> PluginResult {
        #[cfg(all(feature = "cache-sql", feature = "seaorm-migration"))]
        if self.custom_backend.is_none() {
            let probe = ctx.process_local_probe()?;
            let is_sql = matches!(
                choose(&probe, ctx.config::<CacheConfig>()?.backend)?,
                Choice::Database(_)
            );
            let tables = if is_sql {
                Some(self.resolve_tables(&probe)?)
            } else {
                None
            };
            *self
                .sql_migration_tables
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = tables;
        }
        ctx.register_trace_contributor(Arc::new(crate::cache::trace::CacheTraceContributor))
    }

    /// 共享 Redis 上不允许无界数据；缺连接池的报错也经这里。判定只读配置，按类型声明时预检也执行，与启动同一结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<CacheConfig>()?;
        let choice = choose(probe, config.backend)?;
        let unbounded = config.time_to_live.is_none() && config.time_to_idle.is_none();
        if unbounded && matches!(choice, Choice::Redis) {
            return Err(PluginError::message(
                "cache: the Redis backend needs cache.time_to_live or cache.time_to_idle; \
                 unbounded entries are not allowed on a shared Redis",
            ));
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let topology = ctx.require_state::<ProcessTopology>()?;
        if let Some(custom) = self.custom_backend.clone() {
            let scope = CacheScope::evaluate(&topology, custom.locality());
            ctx.provide(Cache::from_backend(custom).with_tasks(ctx.tasks()?))?;
            ctx.provide(scope)?;
            return Ok(());
        }
        let config = ctx.config::<CacheConfig>()?;
        let probe = ctx.process_local_probe()?;
        #[allow(unused_variables)]
        let tables = self.resolve_tables(&probe)?;
        let choice = choose(&probe, config.backend)?;
        let scope = CacheScope::evaluate(&topology, choice.locality());
        let backend = match choice {
            Choice::Memory => {
                let local = config.local_backend();
                if CommandProcess::is_active(&ctx.app_state()) {
                    local.locks.warn_on_first_lock();
                }
                self.local = Some(local.cache.clone());
                ctx.spawn(
                    "cache-maintenance",
                    maintain(local.cache.clone(), ctx.stop_token()),
                )?;
                Backend::Local(local)
            }
            #[cfg(feature = "cache-redis")]
            Choice::Redis => {
                let pool = ctx.require_state::<crate::redis::RedisPool>()?;
                let prefix = if probe.configured("cache.redis.prefix")? {
                    config.redis.prefix.clone()
                } else {
                    ctx.config::<kxed_core::crypto::AppConfig>()?
                        .namespace(&config.redis.prefix)
                };
                Backend::Redis(redis_backend(
                    pool.as_ref().clone(),
                    &config,
                    &prefix,
                    &scope,
                ))
            }
            #[cfg(not(feature = "cache-redis"))]
            Choice::Redis => return Err(redis_missing()),
            #[cfg(feature = "cache-sql")]
            Choice::Database(_) => {
                let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
                if !CommandProcess::is_active(&ctx.app_state()) {
                    crate::cache::SqlCacheStore::migrate_with_tables(&database, &tables)
                        .await
                        .map_err(|error| PluginError::context("cache table migration", error))?;
                }
                let namespace = if probe.configured("cache.redis.prefix")? {
                    config.redis.prefix.clone()
                } else {
                    ctx.config::<kxed_core::crypto::AppConfig>()?
                        .namespace(&config.redis.prefix)
                };
                let max_bytes = usize::try_from(config.redis.max_value_bytes).unwrap_or(usize::MAX);
                let store = crate::cache::SqlCacheStore::new((*database).clone())
                    .map_err(|error| PluginError::context("sql cache store", error))?
                    .with_tables(tables)
                    .map_err(|error| PluginError::context("sql cache tables", error))?
                    .with_namespace(namespace)
                    .with_expiration(config.time_to_live, config.time_to_idle)
                    .with_max_value_bytes(max_bytes);
                Backend::Sql(store)
            }
            #[cfg(not(feature = "cache-sql"))]
            Choice::Database(_) => return Err(database_missing()),
        };
        ctx.provide(Cache::new(backend).with_tasks(ctx.tasks()?))?;
        ctx.provide(scope)?;
        Ok(())
    }

    /// Redis 后端不清数据：共享 key 属于整个集群，单个进程退出不能清空它。
    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let Some(cache) = self.local.take() else {
            return Ok(());
        };
        // 其他 plugin 或 handler 可能在退出后仍持有 `Cache`，清空让它们读不到旧值并释放 payload。
        cache.invalidate_all();
        timeout(
            ctx.slice(CLEAR_FRACTION, CLEAR_FLOOR),
            cache.run_pending_tasks(),
        )
        .await
        .map_err(|_| PluginError::message("cache shutdown timed out"))
    }
}
