use kxed_core::{ConfigSection, ProcessTopology};
use serde::Deserialize;

/// `presence` 配置段，缺省全部为 false。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PresenceConfig {
    /// 单登录的集群级开关：每个进程在 `start` 时按它打开，同一份配置保证全部进程一致。
    pub single_connection: bool,
}

impl ConfigSection for PresenceConfig {
    const NAMESPACE: &'static str = "presence";
}

/// 旧连接由它所在的进程按自己的开关摘下，只在部分进程用代码打开时，落在其他进程上的
/// 旧连接不会被抢占；`presence.single_connection` 是全部进程一致打开的声明。
pub(crate) fn check_single_connection(topology: &ProcessTopology, configured: bool, enabled: bool) {
    if enabled && !configured {
        topology.when_clustered(warn_code_only_single_connection);
    }
}

fn warn_code_only_single_connection() {
    tracing::warn!(
        "presence: this process is part of a cluster and single login was enabled only through \
         `PresenceRuntime::set_single_connection`; a superseded connection is closed by the process \
         that holds it, so any process that does not make the same call keeps its old connections. \
         Set `presence.single_connection = true` so every process enables single login at start."
    );
}
