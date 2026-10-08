use super::{config_error, ConfigError, ConfigSection};
use std::time::Duration;

const MIN_DISPATCH_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_DISPATCH_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// `#[dispatch]` 调用方期限与执行侧上限共用这一个值，集群内各进程必须一致：执行侧按本机值截断。
#[derive(serde::Deserialize)]
pub(crate) struct DispatchSection {
    #[serde(with = "humantime_serde")]
    timeout: Duration,
}

impl DispatchSection {
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }
}

kxed_core::config_section!(DispatchSection, cluster_consistent = ["timeout"]);

impl ConfigSection for DispatchSection {
    const NAMESPACE: &'static str = "dispatch";

    fn defaults() -> serde_json::Value {
        serde_json::json!({ "timeout": "5s" })
    }

    fn validate(&self) -> std::result::Result<(), ConfigError> {
        if (MIN_DISPATCH_TIMEOUT..=MAX_DISPATCH_TIMEOUT).contains(&self.timeout) {
            Ok(())
        } else {
            Err(config_error(
                Self::NAMESPACE,
                format!(
                    "timeout must be between {MIN_DISPATCH_TIMEOUT:?} and {MAX_DISPATCH_TIMEOUT:?}"
                ),
            ))
        }
    }
}
