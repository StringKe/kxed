use crate::{CacheConfig, CacheScope, LocalCache};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginShutdown, PluginStart,
};
use kxed_core::ProcessTopology;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

/// 清空只取退出窗口的一小段，剩余期限留给其后的 plugin。
const CLEAR_FRACTION: f32 = 0.1;
const CLEAR_FLOOR: Duration = Duration::from_millis(250);

pub struct CacheCapability;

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
