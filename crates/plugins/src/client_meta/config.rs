//! `client_meta.*`：统一请求画像配置段，按子特性组合 IP 地理库（`client_meta.ip.*`）与设备识别（`client_meta.device.*`）。

use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

/// 默认单条 User-Agent 最大解析字节数（防超长 Header 拖垮 CPU）。
pub const DEFAULT_MAX_UA_BYTES: usize = 1_024;
/// 允许配置的最小 UA 截断上限。
pub const MIN_MAX_UA_BYTES: usize = 64;
/// 允许配置的最大 UA 截断上限。
pub const MAX_MAX_UA_BYTES: usize = 16_384;
/// 默认 LRU 解析结果缓存容量。
pub const DEFAULT_CACHE_CAPACITY: usize = 16_384;
/// 允许配置的最大 LRU 缓存容量。
pub const MAX_CACHE_CAPACITY: usize = 1_000_000;
/// 默认单份外部规则快照字节上限（16 MiB）。
pub const DEFAULT_MAX_RULES_BYTES: usize = 16 * 1024 * 1024;
/// 允许配置的最小规则快照字节上限（1 KiB）。
pub const MIN_MAX_RULES_BYTES: usize = 1_024;
/// 默认后台规则热更新轮询间隔（24 小时）。
pub const DEFAULT_UPDATE_INTERVAL: Duration = Duration::from_secs(86_400);
/// 默认后台拉取外部规则快照的请求超时（30 秒）。
pub const DEFAULT_UPDATE_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(feature = "client-meta-device")]
const MAX_MAX_RULES_BYTES: usize = 64 * 1024 * 1024;
const MIN_UPDATE_INTERVAL: Duration = Duration::from_millis(10);
const MAX_UPDATE_INTERVAL: Duration = Duration::from_secs(365 * 86_400);
#[cfg(feature = "client-meta-device")]
const MIN_UPDATE_TIMEOUT: Duration = Duration::from_millis(100);
#[cfg(feature = "client-meta-device")]
const MAX_UPDATE_TIMEOUT: Duration = Duration::from_secs(300);

/// `client_meta` 统一配置段。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ClientMetaConfig {
    /// IP 地理与 ASN 查询子配置（`client-meta-ip` 特性启用）。
    #[cfg(feature = "client-meta-ip")]
    #[serde(default)]
    pub ip: IpConfig,
    /// User-Agent 与 Client Hints 设备识别子配置（`client-meta-device` 特性启用）。
    #[cfg(feature = "client-meta-device")]
    #[serde(default)]
    pub device: DeviceConfig,
}

#[cfg(all(feature = "client-meta-ip", feature = "client-meta-device"))]
kxed_core::config_section!(
    ClientMetaConfig,
    owners = [crate::client_meta::ClientMetaPlugin],
    secret_keys = ["ip.update.url", "device.update.url"]
);

#[cfg(all(feature = "client-meta-ip", not(feature = "client-meta-device")))]
kxed_core::config_section!(
    ClientMetaConfig,
    owners = [crate::client_meta::ClientMetaPlugin],
    secret_keys = ["ip.update.url"]
);

#[cfg(all(not(feature = "client-meta-ip"), feature = "client-meta-device"))]
kxed_core::config_section!(
    ClientMetaConfig,
    owners = [crate::client_meta::ClientMetaPlugin],
    secret_keys = ["device.update.url"]
);

impl ConfigSection for ClientMetaConfig {
    const NAMESPACE: &'static str = "client_meta";

    fn defaults() -> Value {
        let mut map = serde_json::Map::new();
        #[cfg(feature = "client-meta-ip")]
        map.insert(
            "ip".to_owned(),
            json!({
                "database": "",
                "update": {
                    "url": "",
                    "interval": "24h",
                },
            }),
        );
        #[cfg(feature = "client-meta-device")]
        map.insert(
            "device".to_owned(),
            json!({
                "rules_path": Value::Null,
                "max_ua_bytes": DEFAULT_MAX_UA_BYTES,
                "cache_capacity": DEFAULT_CACHE_CAPACITY,
                "builtin_fallback": true,
                "update": {
                    "url": "",
                    "interval": "24h",
                    "timeout": "30s",
                    "sha256": Value::Null,
                    "max_rules_bytes": DEFAULT_MAX_RULES_BYTES,
                },
            }),
        );
        Value::Object(map)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        #[cfg(feature = "client-meta-ip")]
        self.ip.validate(Self::NAMESPACE)?;
        #[cfg(feature = "client-meta-device")]
        self.device.validate(Self::NAMESPACE)?;
        Ok(())
    }
}

/// `client_meta.ip` 子配置：本地 MMDB 文件路径与后台自动更新参数。
#[cfg(feature = "client-meta-ip")]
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
#[cfg(feature = "client-meta-ip")]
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

#[cfg(feature = "client-meta-ip")]
impl Default for IpUpdateConfig {
    fn default() -> Self {
        Self {
            url: SecretString::default(),
            interval: DEFAULT_UPDATE_INTERVAL,
        }
    }
}

#[cfg(feature = "client-meta-ip")]
impl IpUpdateConfig {
    /// 去掉首尾空白后的 URL，空串表示不更新。
    pub fn url(&self) -> Option<&str> {
        Some(self.url.expose_secret().trim()).filter(|url| !url.is_empty())
    }
}

#[cfg(feature = "client-meta-ip")]
impl IpConfig {
    /// 是否配置了本地 MMDB 路径。
    pub fn is_enabled(&self) -> bool {
        !self.database.as_os_str().is_empty()
    }

    fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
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

/// `client_meta.device` 子配置：UA 截断护栏、LRU 缓存容量、外部规则文件与后台热更新参数。
#[cfg(feature = "client-meta-device")]
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig {
    /// 可选外部 Matomo 兼容 JSON 规则快照路径；未配置时仅使用内置默认规则。
    #[serde(default)]
    pub rules_path: Option<PathBuf>,
    /// 单条 User-Agent 送入正则匹配前的最大字节截断上限，默认 1024 字节。
    #[serde(default = "default_max_ua_bytes")]
    pub max_ua_bytes: usize,
    /// 进程内有界 LRU 缓存容量（以 UA 与 Client Hints 组合为键）；设为 0 关闭缓存，默认 16384。
    #[serde(default = "default_cache_capacity")]
    pub cache_capacity: usize,
    /// 加载外部规则后，对外部规则未命中的维度是否回退内置默认规则，默认 `true`。
    #[serde(default = "default_builtin_fallback")]
    pub builtin_fallback: bool,
    /// 后台拉取外部规则快照的热更新配置。
    #[serde(default)]
    pub update: DeviceUpdateConfig,
}

#[cfg(feature = "client-meta-device")]
impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            rules_path: None,
            max_ua_bytes: DEFAULT_MAX_UA_BYTES,
            cache_capacity: DEFAULT_CACHE_CAPACITY,
            builtin_fallback: true,
            update: DeviceUpdateConfig::default(),
        }
    }
}

/// 外部设备规则后台原子热更新配置；`url` 为空时不启用后台更新，且按敏感凭据脱敏保护。
#[cfg(feature = "client-meta-device")]
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceUpdateConfig {
    /// 外部 JSON 规则快照下载地址（可含鉴权参数，日志与 `config show` 不回显）。
    #[serde(default)]
    pub url: SecretString,
    /// 后台轮询拉取间隔，默认 `24h`。
    #[serde(with = "kxed_duration", default = "default_update_interval")]
    pub interval: Duration,
    /// 单次拉取外部规则快照的 HTTP 超时上限，默认 `30s`。
    #[serde(with = "kxed_duration", default = "default_update_timeout")]
    pub timeout: Duration,
    /// 可选 64 位十六进制 SHA-256 校验值；配置后不匹配的快照将被拒绝。
    #[serde(default)]
    pub sha256: Option<String>,
    /// 远程规则快照允许的最大响应体字节数，默认 `16 MiB`。
    #[serde(default = "default_max_rules_bytes")]
    pub max_rules_bytes: usize,
}

#[cfg(feature = "client-meta-device")]
impl Default for DeviceUpdateConfig {
    fn default() -> Self {
        Self {
            url: SecretString::default(),
            interval: DEFAULT_UPDATE_INTERVAL,
            timeout: DEFAULT_UPDATE_TIMEOUT,
            sha256: None,
            max_rules_bytes: DEFAULT_MAX_RULES_BYTES,
        }
    }
}

#[cfg(feature = "client-meta-device")]
impl DeviceUpdateConfig {
    /// 去掉首尾空白后的更新 URL；空串表示不启用后台更新。
    pub fn url(&self) -> Option<&str> {
        Some(self.url.expose_secret().trim()).filter(|url| !url.is_empty())
    }

    /// 规范化后的小写 SHA-256 期望值；空串返回 `None`。
    pub fn sha256(&self) -> Option<String> {
        self.sha256
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase)
    }
}

#[cfg(feature = "client-meta-device")]
impl DeviceConfig {
    fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
        if !(MIN_MAX_UA_BYTES..=MAX_MAX_UA_BYTES).contains(&self.max_ua_bytes) {
            return Err(ConfigError::section(
                namespace,
                format!(
                    "device.max_ua_bytes must be between {MIN_MAX_UA_BYTES} and {MAX_MAX_UA_BYTES}"
                ),
            ));
        }
        if self.cache_capacity > MAX_CACHE_CAPACITY {
            return Err(ConfigError::section(
                namespace,
                format!("device.cache_capacity must not exceed {MAX_CACHE_CAPACITY}"),
            ));
        }
        if let Some(path) = &self.rules_path {
            if path.as_os_str().is_empty() {
                return Err(ConfigError::section(
                    namespace,
                    "device.rules_path must not be an empty path",
                ));
            }
        }
        if let Some(url) = self.update.url() {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(ConfigError::section(
                    namespace,
                    "device.update.url must start with https:// or http://",
                ));
            }
        }
        ConfigError::ensure_duration_range(
            namespace,
            "device.update.interval",
            self.update.interval,
            MIN_UPDATE_INTERVAL,
            MAX_UPDATE_INTERVAL,
        )?;
        ConfigError::ensure_duration_range(
            namespace,
            "device.update.timeout",
            self.update.timeout,
            MIN_UPDATE_TIMEOUT,
            MAX_UPDATE_TIMEOUT,
        )?;
        if !(MIN_MAX_RULES_BYTES..=MAX_MAX_RULES_BYTES).contains(&self.update.max_rules_bytes) {
            return Err(ConfigError::section(
                namespace,
                format!(
                    "device.update.max_rules_bytes must be between {MIN_MAX_RULES_BYTES} and {MAX_MAX_RULES_BYTES}"
                ),
            ));
        }
        if let Some(digest) = self.update.sha256() {
            let valid = digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
            if !valid {
                return Err(ConfigError::section(
                    namespace,
                    "device.update.sha256 must be a 64-character hexadecimal SHA-256 digest",
                ));
            }
        }
        Ok(())
    }
}

fn default_update_interval() -> Duration {
    DEFAULT_UPDATE_INTERVAL
}

#[cfg(feature = "client-meta-device")]
fn default_update_timeout() -> Duration {
    DEFAULT_UPDATE_TIMEOUT
}

#[cfg(feature = "client-meta-device")]
fn default_max_ua_bytes() -> usize {
    DEFAULT_MAX_UA_BYTES
}

#[cfg(feature = "client-meta-device")]
fn default_cache_capacity() -> usize {
    DEFAULT_CACHE_CAPACITY
}

#[cfg(feature = "client-meta-device")]
fn default_builtin_fallback() -> bool {
    true
}

#[cfg(feature = "client-meta-device")]
fn default_max_rules_bytes() -> usize {
    DEFAULT_MAX_RULES_BYTES
}
