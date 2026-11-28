use kxed::config::ConfigLoader;

/// loopback 临时端口与内存 SQLite Task 存储，不读工作目录的配置文件与进程环境变量。
pub(crate) fn config() -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .expect("ephemeral config overrides")
}
