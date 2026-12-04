//! `ledger` 配置段：存储后端选择、本地 WAL 路径、攒批参数、热窗口上限与原子链上限。

use std::time::Duration;

use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ledger::runtime::LedgerRuntimeConfig;

const MAX_BATCH_SIZE: usize = 4_096;
const MAX_BATCH_WAIT: Duration = Duration::from_secs(5);
const MAX_HOT_WINDOW_LIMIT: usize = 10_000_000;
const MAX_LINKED_CHAIN: usize = 1_024;

/// 账本持久化后端类型。
#[derive(Copy, Clone, Debug, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LedgerBackendKind {
    #[default]
    Memory,
    Wal,
    #[serde(alias = "database")]
    Sql,
}

/// `ledger` 插件配置段。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[non_exhaustive]
pub struct LedgerConfig {
    pub backend: LedgerBackendKind,
    pub wal_dir: String,
    pub batch_size: usize,
    #[serde(with = "kxed_duration")]
    pub batch_wait: Duration,
    pub hot_window_limit: usize,
    pub max_linked_chain: usize,
}

impl Default for LedgerConfig {
    fn default() -> Self {
        Self {
            backend: LedgerBackendKind::Memory,
            wal_dir: "./data/ledger-wal".to_owned(),
            batch_size: 64,
            batch_wait: Duration::from_millis(2),
            hot_window_limit: 100_000,
            max_linked_chain: 64,
        }
    }
}

impl LedgerConfig {
    /// 转换为运行时引擎参数。
    pub const fn runtime_config(&self) -> LedgerRuntimeConfig {
        LedgerRuntimeConfig::from_parts(
            self.batch_size,
            self.batch_wait,
            self.hot_window_limit,
            self.max_linked_chain,
        )
    }
}

kxed_core::config_section!(LedgerConfig, owners = [crate::ledger::LedgerPlugin]);

impl ConfigSection for LedgerConfig {
    const NAMESPACE: &'static str = "ledger";

    fn defaults() -> Value {
        json!({
            "backend": "memory",
            "wal_dir": "./data/ledger-wal",
            "batch_size": 64,
            "batch_wait": "2ms",
            "hot_window_limit": 100_000,
            "max_linked_chain": 64
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if matches!(self.backend, LedgerBackendKind::Wal) && self.wal_dir.trim().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "wal_dir must be non-empty when ledger.backend = \"wal\"".to_owned(),
            });
        }
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "batch_size",
            self.batch_size as u64,
            1,
            MAX_BATCH_SIZE as u64,
        )?;
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "batch_wait",
            self.batch_wait,
            Duration::ZERO,
            MAX_BATCH_WAIT,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "hot_window_limit",
            self.hot_window_limit as u64,
            0,
            MAX_HOT_WINDOW_LIMIT as u64,
        )?;
        ConfigError::ensure_range(
            Self::NAMESPACE,
            "max_linked_chain",
            self.max_linked_chain as u64,
            1,
            MAX_LINKED_CHAIN as u64,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{LedgerBackendKind, LedgerConfig};
    use kxed_core::ConfigLoader;

    #[test]
    fn backend_kind_accepts_database_alias_for_sql() {
        for value in ["sql", "database"] {
            let loaded = ConfigLoader::testing()
                .with_override("ledger.backend", value)
                .unwrap()
                .load()
                .unwrap()
                .config::<LedgerConfig>()
                .unwrap();
            assert_eq!(loaded.backend, LedgerBackendKind::Sql, "value={value}");
        }
    }
}
