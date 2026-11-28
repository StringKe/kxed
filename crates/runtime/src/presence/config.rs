use crate::presence::types::{DEFAULT_OWNER_ROUTES, MAX_OWNER_ROUTES};
use kxed_core::{ConfigError, ConfigSection, ProcessTopology};
use serde::Deserialize;

/// `presence` 配置段。
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct PresenceConfig {
    /// 单登录的集群级开关：每个进程在 `start` 时按它打开，同一份配置保证全部进程一致。
    pub single_connection: bool,
    /// 单进程持有的 canonical route 上限，也是接收端校验对端快照 count 的上限，集群内必须一致。
    pub max_owner_routes: u64,
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self {
            single_connection: false,
            max_owner_routes: DEFAULT_OWNER_ROUTES,
        }
    }
}

kxed_core::config_section!(
    PresenceConfig,
    cluster_consistent = ["single_connection", "max_owner_routes"]
);

impl ConfigSection for PresenceConfig {
    const NAMESPACE: &'static str = "presence";

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "single_connection": false,
            "max_owner_routes": DEFAULT_OWNER_ROUTES,
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if (1..=MAX_OWNER_ROUTES).contains(&self.max_owner_routes) {
            Ok(())
        } else {
            Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!("max_owner_routes must be in 1..={MAX_OWNER_ROUTES}"),
            })
        }
    }
}

/// 集群模式下若仅通过代码开启单点登录而未在配置中声明 `presence.single_connection = true`，输出一致性告警。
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
