use super::{section_error, DatabaseConfig, SqliteJournalMode, TiDbSessionPresetConfig};
use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use std::collections::BTreeMap;

const MAX_NAME_BYTES: usize = 64;

/// `database.connections.<name>` 的一项。只有 `url` 必填；池大小不写时沿用 `database.*`，期限、健康探测与慢语句设置一律沿用 `database.*`。
#[derive(Deserialize)]
#[non_exhaustive]
pub struct NamedConnection {
    pub url: SecretString,
    #[serde(default)]
    pub max_connections: Option<u32>,
    #[serde(default)]
    pub min_connections: Option<u32>,
    #[serde(default)]
    pub require_writable: bool,
    #[serde(default)]
    pub sqlite_journal_mode: Option<SqliteJournalMode>,
    #[serde(default)]
    pub tidb_session_preset: TiDbSessionPresetConfig,
}

impl DatabaseConfig {
    /// 具名连接 `name` 的完整配置，没有这一项时为 `None`；它的 `connect()` 与主连接走同一条建池路径。
    pub fn connection(&self, name: &str) -> Option<DatabaseConfig> {
        let entry = self.connections.get(name)?;
        let max_connections = entry.max_connections.unwrap_or(self.max_connections);
        Some(DatabaseConfig {
            url: entry.url.clone(),
            max_connections,
            min_connections: entry
                .min_connections
                .unwrap_or(self.min_connections.min(max_connections)),
            require_writable: entry.require_writable,
            sqlite_journal_mode: entry.sqlite_journal_mode,
            tidb_session_preset: entry.tidb_session_preset,
            connections: BTreeMap::new(),
            read_connection: None,
            ..*self
        })
    }
}

/// 环境变量的键被统一成小写，名字只允许小写字母、数字与下划线，`KXED__DATABASE__CONNECTIONS__<NAME>__URL` 才能对上。
pub(super) fn validate(config: &DatabaseConfig) -> Result<(), ConfigError> {
    for name in config.connections.keys() {
        let valid = !name.is_empty()
            && name.len() <= MAX_NAME_BYTES
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !valid {
            return Err(section_error(format!(
                "connection name `{name}` must be 1 to 64 lowercase letters, digits or underscores"
            )));
        }
        if let Some(resolved) = config.connection(name) {
            resolved
                .validate()
                .map_err(|error| section_error(format!("connections.{name}: {error}")))?;
        }
    }
    match &config.read_connection {
        Some(name) if !config.connections.contains_key(name) => Err(section_error(format!(
            "read_connection `{name}` is not a connection under database.connections"
        ))),
        _ => Ok(()),
    }
}
