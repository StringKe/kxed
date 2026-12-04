mod durable_event;
mod keyed_delivery;

mod support {
    /// 子进程节点从这个变量继承父进程的集群名。
    pub(crate) const CLUSTER_ENV: &str = "KXED_TEST_FABRIC_CHILD_CLUSTER_ID";

    /// 同机并发的测试进程都在 127.0.0.1 的临时端口上组网，共用缺省集群名时会经复用的端口互相入网。
    pub(crate) fn cluster_id() -> String {
        std::env::var(CLUSTER_ENV).unwrap_or_else(|_| format!("kxed-test-{}", std::process::id()))
    }
}
