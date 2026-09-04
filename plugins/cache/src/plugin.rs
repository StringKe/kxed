use crate::{CacheConfig, CacheScope, LocalCache};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginShutdown, PluginStart,
};
use kxed_core::ProcessTopology;
use std::sync::Arc;
use tokio::time::timeout;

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
            let topology = ctx.state::<ProcessTopology>()?;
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
            cache.invalidate_all();
            timeout(ctx.remaining(), cache.run_pending_tasks())
                .await
                .map_err(|_| kxed_core::plugin::PluginError::message("cache shutdown timed out"))
        })
    }
}
