use crate::cache::handle::Backend;
use crate::cache::local::LocalCache;
use crate::cache::{
    Cache, CacheBackend, CacheBackendKind, CacheConfig, CacheLocality, CacheScope, CacheTables,
};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    PluginStopToken, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalUse, ProcessTopology};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{interval, timeout, MissedTickBehavior};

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

/// `cache.backend` 选出的后端。
#[derive(Clone, Copy)]
enum Choice {
    Memory,
    Redis,
    Database(CacheLocality),
}

impl Choice {
    fn locality(self) -> CacheLocality {
        match self {
            Self::Memory => CacheLocality::ProcessLocal,
            Self::Redis => CacheLocality::Shared,
            Self::Database(locality) => locality,
        }
    }
}

/// 按 `cache.backend` 或自定义 [`CacheBackend`] 装配缓存并提供 [`Cache`] 与 [`CacheScope`] 的插件。
#[derive(Default)]
pub struct CachePlugin {
    local: Option<Arc<LocalCache>>,
    custom_backend: Option<Arc<dyn CacheBackend>>,
    tables: Option<Result<CacheTables, String>>,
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

    /// 为 SQL 缓存后端设置统一表前缀（如 `"app_"` -> `app_cache_entries`、`app_cache_locks`、`app_cache_meta`、`app_cache_sorted_sets`）。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables = Some(CacheTables::with_prefix(prefix.as_ref()));
        self
    }

    /// 为 SQL 缓存后端显式指定四张物理表名。
    #[must_use]
    pub fn with_tables(mut self, tables: CacheTables) -> Self {
        self.tables = Some(tables.validate().map(|()| tables));
        self
    }

    fn resolve_tables(&self) -> PluginResult<CacheTables> {
        match &self.tables {
            Some(Ok(tables)) => Ok(tables.clone()),
            Some(Err(message)) => Err(PluginError::message(message.clone())),
            None => Ok(CacheTables::default()),
        }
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
                let tables = self
                    .tables
                    .as_ref()
                    .and_then(|res| res.as_ref().ok().cloned())
                    .unwrap_or_default();
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "cache",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || crate::cache::sql::cache_migrations_unchecked(tables.clone()),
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
        self.resolve_tables()?;
        Self::check_type_config(probe)
    }

    fn build(&mut self, ctx: &mut kxed_core::plugin::PluginBuild) -> PluginResult {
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
        #[allow(unused_variables)]
        let tables = self.resolve_tables()?;
        let config = ctx.config::<CacheConfig>()?;
        let probe = ctx.process_local_probe()?;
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
                crate::cache::SqlCacheStore::migrate_with_tables(&database, &tables)
                    .await
                    .map_err(|error| PluginError::context("cache table migration", error))?;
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

/// 只读配置与注册清单；预检与 start 都经这里选后端。
fn choose(probe: &ProcessLocalProbe, kind: CacheBackendKind) -> PluginResult<Choice> {
    match kind {
        CacheBackendKind::Memory => Ok(Choice::Memory),
        CacheBackendKind::Redis if pool_provided(probe)? => Ok(Choice::Redis),
        CacheBackendKind::Redis => Err(redis_missing()),
        CacheBackendKind::Database => database_locality(probe).map(Choice::Database),
    }
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "cache-redis") {
        "cache.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "cache.backend = \"redis\" requires the kxed feature `cache-redis` or `cluster-backends` (kxed-plugins feature `cache-redis`)"
    })
}

fn database_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "cache-sql") {
        "cache.backend = \"database\" requires SeaOrmPlugin: register SeaOrmPlugin (kxed::plugins::seaorm) and set database.url"
    } else {
        "cache.backend = \"database\" requires the kxed feature `cache-sql` (kxed-plugins feature `cache-sql`) and a registered SeaOrmPlugin"
    })
}

#[cfg(feature = "cache-sql")]
fn database_locality(probe: &ProcessLocalProbe) -> PluginResult<CacheLocality> {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(database_missing());
    }
    let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
    Ok(if database.is_process_local() {
        CacheLocality::ProcessLocal
    } else {
        CacheLocality::Shared
    })
}

#[cfg(not(feature = "cache-sql"))]
fn database_locality(_: &ProcessLocalProbe) -> PluginResult<CacheLocality> {
    Err(database_missing())
}

#[cfg(feature = "cache-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    crate::redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "cache-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

/// 期限已由 [`Plugin::check_type_config`] 保证至少有一个。
#[cfg(feature = "cache-redis")]
fn redis_backend(
    pool: crate::redis::RedisPool,
    config: &CacheConfig,
    prefix: &str,
    scope: &CacheScope,
) -> crate::cache::redis::RedisCache {
    use crate::cache::redis::{Expire, RedisCache};
    let expire = Expire {
        live: config.time_to_live,
        idle: config.time_to_idle,
    };
    let redis = &config.redis;
    RedisCache::new(
        pool,
        prefix,
        expire,
        redis.max_value_bytes,
        redis.generation_refresh_interval,
        scope.unknown_format(),
    )
}
