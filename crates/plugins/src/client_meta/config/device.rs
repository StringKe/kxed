use super::{
    default_update_interval, DEFAULT_CACHE_CAPACITY, DEFAULT_MAX_RULES_BYTES, DEFAULT_MAX_UA_BYTES,
    DEFAULT_UPDATE_INTERVAL, DEFAULT_UPDATE_TIMEOUT, MAX_CACHE_CAPACITY, MAX_MAX_UA_BYTES,
    MAX_UPDATE_INTERVAL, MIN_MAX_RULES_BYTES, MIN_MAX_UA_BYTES, MIN_UPDATE_INTERVAL,
};
use kxed_core::{ConfigError, ExposeSecret, SecretString};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

const MAX_MAX_RULES_BYTES: usize = 64 * 1024 * 1024;
const MIN_UPDATE_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_UPDATE_TIMEOUT: Duration = Duration::from_secs(300);

/// `client_meta.device` 子配置：UA 截断护栏、LRU 缓存容量、外部规则文件与后台热更新参数。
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

impl DeviceConfig {
    pub(super) fn validate(&self, namespace: &'static str) -> Result<(), ConfigError> {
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

fn default_update_timeout() -> Duration {
    DEFAULT_UPDATE_TIMEOUT
}

fn default_max_ua_bytes() -> usize {
    DEFAULT_MAX_UA_BYTES
}

fn default_cache_capacity() -> usize {
    DEFAULT_CACHE_CAPACITY
}

fn default_builtin_fallback() -> bool {
    true
}

fn default_max_rules_bytes() -> usize {
    DEFAULT_MAX_RULES_BYTES
}
