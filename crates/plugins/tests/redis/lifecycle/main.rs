mod backpressure;
mod logs;
mod pairing;
mod runtime;
mod server;
mod shutdown;
mod startup;

use kxed_core::plugin::{PluginManager, PluginStatus};
use kxed_core::ConfigLoader;
use kxed_plugins::redis::RedisPlugin;
use std::time::{Duration, Instant};

const POOL_SIZE: u64 = 2;

fn manager(url: &str, overrides: &[(&str, &str)]) -> PluginManager {
    let mut loader = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .with_override("redis.pool_size", POOL_SIZE)
        .unwrap();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    manager
}

fn redis_status(manager: &PluginManager) -> PluginStatus {
    manager
        .readiness()
        .statuses()
        .into_iter()
        .find(|status| status.plugin.ends_with("RedisPlugin"))
        .expect("RedisPlugin is registered")
}

async fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
