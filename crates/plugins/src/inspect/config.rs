use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

/// `inspect.max_entries` 的上限：每条记录至多约 40 KiB（见 README 的容量一节），一万条约 400 MiB。
pub const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct InspectConfig {
    /// 不设时 debug 构建记录、release 构建不记录；release 要记录必须写 `true`。
    pub enabled: Option<bool>,
    /// 环形缓冲保留的请求条数，满了淘汰最旧的一条，1..=10000。
    pub max_entries: usize,
}

kxed_core::config_section!(InspectConfig, owners = [crate::inspect::InspectPlugin]);

impl ConfigSection for InspectConfig {
    const NAMESPACE: &'static str = "inspect";

    fn defaults() -> Value {
        json!({ "max_entries": 1000 })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=MAX_ENTRIES).contains(&self.max_entries) {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!("max_entries must be between 1 and {MAX_ENTRIES}"),
            });
        }
        Ok(())
    }
}

impl InspectConfig {
    /// 请求记录可能带出 SQL 形状与告警原文，release 构建只在显式开启时记录。
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(cfg!(debug_assertions))
    }
}
