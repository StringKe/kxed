use kxed::config::ConfigLoader;

/// 子进程节点从这个变量继承父进程的集群名。
pub(crate) const CLUSTER_ENV: &str = "KXED_TEST_FABRIC_CHILD_CLUSTER_ID";

/// 同机并发的测试进程都在 127.0.0.1 的临时端口上组网，共用缺省集群名时会经复用的端口互相入网。
/// nextest 每个用例一个进程，集群名带进程号即每个用例一个集群；App、对端与子进程节点都读这里。
pub(crate) fn cluster_id() -> String {
    std::env::var(CLUSTER_ENV).unwrap_or_else(|_| format!("kxed-test-{}", std::process::id()))
}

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
        .with_override("fabric.cluster.id", cluster_id())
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
