//! `device.*`：单条 UA 截断上限、LRU 缓存容量、外部规则文件路径与可选后台热更新配置。

use crate::device::DevicePlugin;
use kxed_core::{ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, Serializer};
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

const MAX_MAX_RULES_BYTES: usize = 64 * 1024 * 1024;
const MIN_UPDATE_INTERVAL: Duration = Duration::from_millis(10);
const MAX_UPDATE_INTERVAL: Duration = Duration::from_secs(365 * 86_400);
const MIN_UPDATE_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_UPDATE_TIMEOUT: Duration = Duration::from_secs(300);

/// `[device]` 强类型配置段，声明 UA 截断护栏、LRU 缓存容量、外部规则文件与后台热更新参数。
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(
    namespace = "device",
    owners = [DevicePlugin],
    secret_keys = ["update.url"],
    check = check_config
)]
pub struct DeviceConfig {
    /// 可选外部 Matomo 兼容 JSON 规则快照路径；未配置时仅使用内置默认规则。
    #[config(default = None)]
    pub rules_path: Option<PathBuf>,
    /// 单条 User-Agent 送入正则匹配前的最大字节截断上限，默认 1024 字节。
    #[config(default = DEFAULT_MAX_UA_BYTES)]
    pub max_ua_bytes: usize,
    /// 进程内有界 LRU 缓存容量（以 UA 与 Client Hints 组合为键）；设为 0 关闭缓存，默认 16384。
    #[config(default = DEFAULT_CACHE_CAPACITY)]
    pub cache_capacity: usize,
    /// 加载外部规则后，对外部规则未命中的维度是否回退内置默认规则，默认 `true`。
    #[config(default = true)]
    pub builtin_fallback: bool,
    /// 后台拉取外部规则快照的热更新配置。
    #[serde(default, serialize_with = "serialize_update_defaults")]
    #[config(default = DeviceUpdateConfig::default())]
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

fn default_update_interval() -> Duration {
    DEFAULT_UPDATE_INTERVAL
}

fn default_update_timeout() -> Duration {
    DEFAULT_UPDATE_TIMEOUT
}

fn default_max_rules_bytes() -> usize {
    DEFAULT_MAX_RULES_BYTES
}

#[derive(Serialize)]
struct UpdateDefaults<'a> {
    url: &'a str,
    #[serde(with = "kxed_duration")]
    interval: Duration,
    #[serde(with = "kxed_duration")]
    timeout: Duration,
    sha256: Option<&'a str>,
    max_rules_bytes: usize,
}

fn serialize_update_defaults<S: Serializer>(
    config: &DeviceUpdateConfig,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    UpdateDefaults {
        url: "",
        interval: config.interval,
        timeout: config.timeout,
        sha256: None,
        max_rules_bytes: config.max_rules_bytes,
    }
    .serialize(serializer)
}

fn check_config(config: &DeviceConfig) -> Result<(), String> {
    if !(MIN_MAX_UA_BYTES..=MAX_MAX_UA_BYTES).contains(&config.max_ua_bytes) {
        return Err(format!(
            "max_ua_bytes must be between {MIN_MAX_UA_BYTES} and {MAX_MAX_UA_BYTES}"
        ));
    }
    if config.cache_capacity > MAX_CACHE_CAPACITY {
        return Err(format!(
            "cache_capacity must not exceed {MAX_CACHE_CAPACITY}"
        ));
    }
    if let Some(path) = &config.rules_path {
        if path.as_os_str().is_empty() {
            return Err("rules_path must not be an empty path".to_owned());
        }
    }
    if let Some(url) = config.update.url() {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("update.url must start with https:// or http://".to_owned());
        }
    }
    if !(MIN_UPDATE_INTERVAL..=MAX_UPDATE_INTERVAL).contains(&config.update.interval) {
        return Err("update.interval must be between 10ms and 365d".to_owned());
    }
    if !(MIN_UPDATE_TIMEOUT..=MAX_UPDATE_TIMEOUT).contains(&config.update.timeout) {
        return Err("update.timeout must be between 100ms and 5m".to_owned());
    }
    if !(MIN_MAX_RULES_BYTES..=MAX_MAX_RULES_BYTES).contains(&config.update.max_rules_bytes) {
        return Err(format!(
            "update.max_rules_bytes must be between {MIN_MAX_RULES_BYTES} and {MAX_MAX_RULES_BYTES}"
        ));
    }
    if let Some(digest) = config.update.sha256() {
        let valid = digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !valid {
            return Err(
                "update.sha256 must be a 64-character hexadecimal SHA-256 digest".to_owned(),
            );
        }
    }
    Ok(())
}
