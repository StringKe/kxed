use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDependencies, PluginFuture, PluginManager, PluginStart,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugin_cache::{CacheKey, CachePlugin, CacheValue, LocalCache};
use std::sync::Arc;

struct ConsumerState {
    cache: Arc<LocalCache>,
}

struct ConsumerPlugin;

impl Plugin for ConsumerPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<CachePlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let cache = ctx.state::<LocalCache>()?;
            ctx.provide(ConsumerState { cache })?;
            Ok(())
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::new()
        .read_files(false)
        .read_dotenv(false)
        .read_process_environment(false)
        .load()?;
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository)?;
    // 没有 Fabric 的 assembly 就是 N=1，官方 plugin 的进程内 store 据此判定自己不是降级语义。
    manager.provide(ProcessTopology::default())?;
    manager.register(CachePlugin::new())?;
    manager.register(ConsumerPlugin)?;
    manager.boot().await?;

    assert!(manager.readiness().is_ready());
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Ready);
    let consumer = manager.app_state().require::<ConsumerState>()?;
    let key: CacheKey = Arc::from("direct:consumer");
    let value: CacheValue = Arc::from(&b"composable"[..]);
    consumer.cache.insert(key.clone(), value.clone()).await;
    let loaded = consumer.cache.get(&key).await.expect("cache value");
    assert!(Arc::ptr_eq(&value, &loaded));

    manager.shutdown().await?;
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(consumer.cache.get(&key).await.is_none());
    println!("PASS: direct core, official cache, and consumer plugin lifecycle");
    Ok(())
}
