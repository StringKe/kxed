#![cfg(any(feature = "redis-tls", feature = "redis-tls-ring"))]

use kxed_core::ConfigLoader;
use kxed_core::plugin::{PluginError, PluginManager, PluginPhase};
use kxed_plugins::redis::{RedisConfig, RedisPlugin};

// 独立 test binary：改写进程环境变量不能影响其他用例。
// 配置校验不读证书库，所以能加载成功；证书库只在 start 读一次，读取失败按 TLS 配置错误 fail closed。
#[tokio::test]
#[allow(unsafe_code)]
async fn an_unreadable_certificate_store_fails_start_as_a_tls_error() {
    // SAFETY: 独立集成测试二进制仅此单个用例，启动业务前设置 SSL_CERT_FILE 无并发读。
    unsafe {
        std::env::set_var("SSL_CERT_FILE", "/nonexistent/kxed-redis-roots.pem");
    }
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "rediss://alice:super-secret@localhost:6380")
        .unwrap()
        .load()
        .unwrap();
    repository
        .config::<RedisConfig>()
        .expect("validation must not read the certificate store");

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
    assert!(message.contains("TLS"), "{message}");
    assert!(!message.contains("URL is invalid"), "{message}");
    assert!(!message.contains("super-secret"), "{message}");
}
