use crate::handle::{Backend, LocalCache};
use crate::{Cache, CacheConfig, CacheLocality, CacheScope};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginError, PluginFuture, PluginResult,
    PluginShutdown, PluginStart, PluginStopToken,
};
use kxed_core::ProcessTopology;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{interval, timeout, MissedTickBehavior};

/// 清空只取退出窗口的一小段，剩余期限留给其后的 plugin。
const CLEAR_FRACTION: f32 = 0.1;
const CLEAR_FLOOR: Duration = Duration::from_millis(250);

/// 与 moka 内部的日志同步间隔一致。
const MAINTENANCE_INTERVAL: Duration = Duration::from_millis(300);

pub struct CacheCapability;

impl PluginCapability for CacheCapability {}

/// moka 0.12 没有后台线程，写日志满时 insert 停在就绪事件上，事件只由维护发出；
/// 维护跑完到等待者注册之间的通知会丢，全部写者都在等时没有调用方再触发维护，insert 永久挂起。
/// 周期维护每轮结束都通知全部等待者，挂起最长一个间隔。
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

enum CacheSource {
    Local,
    #[cfg(feature = "redis")]
    Redis,
}

pub struct CachePlugin {
    source: CacheSource,
    local: Option<Arc<LocalCache>>,
}

impl CachePlugin {
    /// 进程内 moka cache；启动时已在集群里且未设 `cache.allow_process_local_in_cluster` 时拒绝启动。
    pub fn new() -> Self {
        Self {
            source: CacheSource::Local,
            local: None,
        }
    }

    /// 经 `RedisPlugin` 连接池读写的全集群共享 cache，必须且只能配置 `time_to_live` 与 `time_to_idle` 之一。
    #[cfg(feature = "redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
    pub fn redis() -> Self {
        Self {
            source: CacheSource::Redis,
            local: None,
        }
    }

    fn locality(&self) -> CacheLocality {
        match self.source {
            CacheSource::Local => CacheLocality::ProcessLocal,
            #[cfg(feature = "redis")]
            CacheSource::Redis => CacheLocality::Shared,
        }
    }
}

impl Default for CachePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for CachePlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<CacheCapability>();
        #[cfg(feature = "redis")]
        if matches!(self.source, CacheSource::Redis) {
            dependencies.require_capability::<kxed_plugin_redis::RedisCapability>();
        }
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<CacheConfig>()?;
            let topology = ctx.require_state::<ProcessTopology>()?;
            let scope = CacheScope::evaluate(
                &topology,
                self.locality(),
                config.allow_process_local_in_cluster,
            )?;
            let backend = match self.source {
                CacheSource::Local => {
                    let cache = Arc::new(config.build_cache());
                    self.local = Some(cache.clone());
                    ctx.spawn(
                        "cache-maintenance",
                        maintain(cache.clone(), ctx.stop_token()),
                    )?;
                    Backend::Local {
                        cache,
                        max_bytes: config.max_capacity_bytes,
                    }
                }
                #[cfg(feature = "redis")]
                CacheSource::Redis => Backend::Redis(redis_backend(&ctx, &config)?),
            };
            ctx.provide(Cache::new(backend))?;
            ctx.provide(scope)?;
            Ok(())
        })
    }

    /// Redis 后端不清数据：共享 key 属于整个集群，单个进程退出不能清空它。
    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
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
        })
    }
}

#[cfg(feature = "redis")]
fn redis_backend(
    ctx: &PluginStart,
    config: &CacheConfig,
) -> PluginResult<crate::redis::RedisCache> {
    use crate::redis::{Expire, RedisCache};
    let expire = match (config.time_to_live, config.time_to_idle) {
        (Some(ttl), None) => Expire::Live(ttl),
        (None, Some(tti)) => Expire::Idle(tti),
        _ => {
            return Err(PluginError::message(
                "cache: `CachePlugin::redis()` needs exactly one of cache.time_to_live or cache.time_to_idle; \
                 unbounded entries are not allowed on a shared Redis",
            ))
        }
    };
    let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
    let redis = &config.redis;
    Ok(RedisCache::new(
        pool.as_ref().clone(),
        &redis.prefix,
        expire,
        redis.max_value_bytes,
        redis.generation_refresh,
    ))
}
