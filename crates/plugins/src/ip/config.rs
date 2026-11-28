//! `ip.*`：本地 MMDB 文件路径与可选的后台更新。

use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

const MIN_INTERVAL: Duration = Duration::from_millis(10);
const MAX_INTERVAL: Duration = Duration::from_secs(365 * 86_400);

/// `ip` 配置段：本地 MMDB 文件路径与后台自动更新参数。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct IpConfig {
    /// 本地 MMDB 文件路径；相对路径按进程工作目录解析。
    pub database: PathBuf,
    /// 后台下载更新配置。
    pub update: IpUpdateConfig,
}

/// MMDB 后台自动下载配置；`url` 为空时不启用后台更新，且按敏感凭据脱敏保护。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct IpUpdateConfig {
    /// 数据库镜像下载地址（可含 license key，日志与 `config show` 不回显）。
    pub url: SecretString,
    /// 轮询下载间隔。
    #[serde(with = "kxed_duration")]
    pub interval: Duration,
}

kxed_core::config_section!(
    IpConfig,
    owners = [crate::ip::IpPlugin],
    secret_keys = ["update.url"]
);

impl ConfigSection for IpConfig {
    const NAMESPACE: &'static str = "ip";

    fn defaults() -> Value {
        json!({
            "database": "",
            "update": {
                "url": "",
                "interval": "24h",
            },
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.database.as_os_str().is_empty() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "database must name a local MMDB file",
            ));
        }
        if let Some(url) = self.update.url() {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "update.url must start with https:// or http://",
                ));
            }
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "update.interval",
            self.update.interval,
            MIN_INTERVAL,
            MAX_INTERVAL,
        )
    }
}

impl IpUpdateConfig {
    /// 去掉首尾空白后的 URL，空串表示不更新。
    pub fn url(&self) -> Option<&str> {
        Some(self.url.expose_secret().trim()).filter(|url| !url.is_empty())
    }
}
