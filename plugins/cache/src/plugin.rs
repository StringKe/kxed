use crate::{CacheConfig, CacheScope, LocalCache};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginResult, PluginShutdown,
    PluginStart, PluginStopToken,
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

impl PluginCapability for CacheCapability {}

#[derive(Default)]
pub struct CachePlugin {
    cache: Option<Arc<LocalCache>>,
}

impl CachePlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for CachePlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<CacheCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<CacheConfig>()?;
            let topology = ctx.require_state::<ProcessTopology>()?;
            let cache = ctx.provide(config.build_cache())?;
            ctx.provide(CacheScope::evaluate(&topology, &config))?;
            ctx.spawn(
                "cache-maintenance",
                maintain(cache.clone(), ctx.stop_token()),
            )?;
            self.cache = Some(cache);
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let Some(cache) = self.cache.take() else {
                return Ok(());
            };
            // 其他 plugin 或 handler 可能在退出后仍持有 `Arc<LocalCache>`，清空让它们读不到旧值并释放 payload。
            cache.invalidate_all();
            timeout(
                ctx.slice(CLEAR_FRACTION, CLEAR_FLOOR),
                cache.run_pending_tasks(),
            )
            .await
            .map_err(|_| kxed_core::plugin::PluginError::message("cache shutdown timed out"))
        })
    }
}
