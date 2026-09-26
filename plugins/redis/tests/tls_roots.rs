#![cfg(any(feature = "rustls", feature = "rustls-ring"))]

use kxed_core::ConfigLoader;
use kxed_plugin_redis::RedisConfig;

// 独立 test binary：改写进程环境变量不能影响其他用例。
#[test]
fn an_unreadable_certificate_store_is_not_reported_as_an_invalid_url() {
    std::env::set_var("SSL_CERT_FILE", "/nonexistent/kxed-redis-roots.pem");
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "rediss://alice:super-secret@localhost:6380")
        .unwrap()
        .load()
        .unwrap();
    let message = repository
        .section::<RedisConfig>()
        .err()
        .expect("an unreadable certificate store must fail closed")
        .to_string();
    assert!(message.contains("TLS"), "{message}");
    assert!(!message.contains("URL is invalid"), "{message}");
    assert!(!message.contains("super-secret"), "{message}");
}
