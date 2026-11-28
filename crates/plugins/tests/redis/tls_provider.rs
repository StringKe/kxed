#![cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]

use kxed_core::plugin::{PluginError, PluginManager, PluginPhase};
use kxed_core::ConfigLoader;
use kxed_plugins::redis::RedisPlugin;

// 独立 test binary：进程里从未安装 rustls 默认 provider，all-features 下 aws-lc-rs 与 ring 同时编入。
#[tokio::test]
async fn tls_start_does_not_depend_on_a_process_wide_crypto_provider() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "rediss://127.0.0.1:1")
        .unwrap()
        .with_override("redis.startup_timeout", "2s")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(RedisPlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err();
    assert!(
        matches!(
            error,
            PluginError::Lifecycle {
                phase: PluginPhase::Start,
                ..
            }
        ),
        "{error}"
    );
    let message = error.to_string();
    assert!(message.contains("redis"), "{message}");
    assert!(!message.contains("panicked"), "{message}");
    assert!(!message.contains("URL"), "{message}");
}
