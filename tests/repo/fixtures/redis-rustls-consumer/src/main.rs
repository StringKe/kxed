use kxed::plugins::redis::RedisPlugin;
use kxed::{App, ConfigLoader, RuntimeConfig};

// facade 固定编入 ring（sea-orm），redis-rustls 再编入 aws-lc-rs；start 必须报连接错误而不是 rustls panic。
#[tokio::main]
async fn main() {
    let repository = ConfigLoader::testing()
        .with_override("redis.url", "rediss://127.0.0.1:1")
        .and_then(|loader| loader.with_override("redis.startup_timeout_ms", 2_000))
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| loader.load())
        .expect("config repository");
    let started = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(RedisPlugin::new())
        .start()
        .await;
    let Err(error) = started else {
        panic!("redis start against a closed port must fail");
    };
    let message = error.to_string();
    assert!(!message.contains("panicked"), "{message}");
    assert!(message.contains("redis"), "{message}");
    println!("PASS: redis-rustls start fails as a connection error without a process-wide CryptoProvider");
}
