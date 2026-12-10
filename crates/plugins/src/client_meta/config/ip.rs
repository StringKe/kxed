use super::{
    default_update_interval, DEFAULT_UPDATE_INTERVAL, MAX_UPDATE_INTERVAL, MIN_UPDATE_INTERVAL,
};
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

/// `client_meta.ip` 子配置：本地 MMDB 文件路径与后台自动更新参数。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct IpConfig {
    /// 本地 MMDB 文件路径；相对路径按进程工作目录解析。
    #[serde(default)]
    pub database: PathBuf,
    /// 后台下载更新配置。
    #[serde(default)]
    pub update: IpUpdateConfig,
}

/// MMDB 后台自动下载配置；`url` 为空时不启用后台更新，且按敏感凭据脱敏保护。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct IpUpdateConfig {
    /// 数据库镜像下载地址（可含 license key，日志与 `config show` 不回显）。
    #[serde(default)]
    pub url: SecretString,
    /// 轮询下载间隔。
    #[serde(with = "kxed_duration", default = "default_update_interval")]
    pub interval: Duration,
}

impl Default for IpUpdateConfig {
    fn default() -> Self {
        Self {
            url: SecretString::default(),
            interval: DEFAULT_UPDATE_INTERVAL,
        }
    }
}

impl IpUpdateConfig {
    /// 去掉首尾空白后的 URL，空串表示不更新。
    pub fn url(&self) -> Option<&str> {
        Some(self.url.expose_secret().trim()).filter(|url| !url.is_empty())
    }
}

impl IpConfig {
    /// 是否配置了本地 MMDB 路径。
    pub fn is_enabled(&self) -> bool {
        !self.database.as_os_str().is_empty()
    }

    pub(super) fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
        let has_db = self.is_enabled();
        let has_url = self.update.url().is_some();
        #[cfg(not(feature = "client-meta-device"))]
        if !has_db {
            return Err(ConfigError::section(
                namespace,
                "ip.database must name a local MMDB file",
            ));
        }
        if !has_db && has_url {
            return Err(ConfigError::section(
                namespace,
                "ip.database must name a local MMDB file when ip.update.url is set",
            ));
        }
        if let Some(url) = self.update.url() {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(ConfigError::section(
                    namespace,
                    "ip.update.url must start with https:// or http://",
                ));
            }
        }
        ConfigError::ensure_duration_range(
            namespace,
            "ip.update.interval",
            self.update.interval,
            MIN_UPDATE_INTERVAL,
            MAX_UPDATE_INTERVAL,
        )
    }
}
