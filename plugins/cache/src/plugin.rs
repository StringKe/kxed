use crate::handle::Backend;
use crate::local::LocalCache;
use crate::{Cache, CacheBackendKind, CacheConfig, CacheLocality, CacheScope};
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

/// `cache.backend` 选出的后端。
#[derive(Clone, Copy)]
enum Choice {
    Memory,
    Redis,
}

impl Choice {
    fn locality(self) -> CacheLocality {
        match self {
            Self::Memory => CacheLocality::ProcessLocal,
            Self::Redis => CacheLocality::Shared,
        }
    }
}

#[derive(Default)]
pub struct CachePlugin {
    local: Option<Arc<LocalCache>>,
}

impl CachePlugin {
    /// 按 `cache.backend` 选择后端：`memory`（缺省）用进程内 Moka，`redis` 用 `RedisPlugin` 连接池上全集群共享的 Redis。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for CachePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<CacheCapability>();
        #[cfg(feature = "storage-redis")]
        dependencies.after::<kxed_plugin_redis::RedisPlugin>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let choice = choose(probe, probe.config::<CacheConfig>()?.backend)?;
        Ok(crate::topology::process_local_use(choice.locality()))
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
        let config = ctx.config::<CacheConfig>()?;
        let probe = ctx.process_local_probe()?;
        let topology = ctx.require_state::<ProcessTopology>()?;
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
            #[cfg(feature = "storage-redis")]
            Choice::Redis => {
                let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
                Backend::Redis(redis_backend(pool.as_ref().clone(), &config, &scope))
            }
            #[cfg(not(feature = "storage-redis"))]
            Choice::Redis => return Err(redis_missing()),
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
    }
}

fn redis_missing() -> PluginError {
    PluginError::message(if cfg!(feature = "storage-redis") {
        "cache.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
    } else {
        "cache.backend = \"redis\" requires the kxed feature `cache-redis` (kxed-plugin-cache feature `storage-redis`)"
    })
}

#[cfg(feature = "storage-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    kxed_plugin_redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "storage-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

/// 期限已由 [`Plugin::check_type_config`] 保证至少有一个。
#[cfg(feature = "storage-redis")]
fn redis_backend(
    pool: kxed_plugin_redis::RedisPool,
    config: &CacheConfig,
    scope: &CacheScope,
) -> crate::redis::RedisCache {
    use crate::redis::{Expire, RedisCache};
    let expire = Expire {
        live: config.time_to_live,
        idle: config.time_to_idle,
    };
    let redis = &config.redis;
    RedisCache::new(
        pool,
        &redis.prefix,
        expire,
        redis.max_value_bytes,
        redis.generation_refresh_interval,
        scope.unknown_format(),
    )
}
