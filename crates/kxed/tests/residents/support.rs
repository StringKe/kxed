use kxed::config::ConfigLoader;

/// 回环临时端口与内存 SQLite Task 存储，不读工作目录的配置文件与进程环境变量。
pub(crate) fn ephemeral() -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    for path in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    loader
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
}

/// 加入 `seeds` 所在集群的单个 App：不开公开连接，quorum 2 让隔离的节点不会自认 owner。
pub(crate) fn clustered(seeds: Vec<String>) -> ConfigLoader {
    ephemeral()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("fabric.seeds", seeds)
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
}
