//! 全可配置 Web / App / Guest 会话策略（`0 < idle_ttl <= absolute_ttl` 硬校验、并发溢出、单机互斥与 Cookie 安全参数）。

use crate::identity::error::IdentityError;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// 会话令牌传输方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionTransport {
    Cookie,
    Bearer,
    #[default]
    CookieOrBearer,
}

/// Cookie `SameSite` 属性。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CookieSameSite {
    Strict,
    #[default]
    Lax,
    None,
}

/// 并发会话超出 `max_concurrent` 时的处理策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverflowPolicy {
    Reject,
    #[default]
    EvictOldest,
    ReplaceAll,
}

/// Web Cookie 安全参数（多 Realm 自动按 Realm 派发独立 Cookie 名，严禁误调共享 `flush()`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookiePolicy {
    #[serde(default = "default_cookie_name")]
    pub name: String,
    #[serde(default = "default_cookie_path")]
    pub path: String,
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub same_site: CookieSameSite,
    #[serde(default = "default_true")]
    pub secure: bool,
    #[serde(default = "default_true")]
    pub http_only: bool,
    #[serde(default)]
    pub partitioned: bool,
}

fn default_cookie_name() -> String {
    "kxed_sid".to_owned()
}
fn default_cookie_path() -> String {
    "/".to_owned()
}
fn default_true() -> bool {
    true
}

impl Default for CookiePolicy {
    fn default() -> Self {
        Self {
            name: default_cookie_name(),
            path: default_cookie_path(),
            domain: None,
            same_site: CookieSameSite::Lax,
            secure: true,
            http_only: true,
            partitioned: false,
        }
    }
}

impl CookiePolicy {
    /// 生成指定 Realm 独立的 Cookie 名称，防止同浏览器多 Realm 串号。
    pub fn cookie_name_for_realm(&self, realm_id: &str) -> String {
        if realm_id == "default" || realm_id.is_empty() {
            self.name.clone()
        } else {
            format!("{}_{realm_id}", self.name)
        }
    }
}

/// Web 浏览器会话配置。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSessionConfig {
    #[serde(default)]
    pub transport: SessionTransport,
    #[serde(default = "default_web_idle_secs")]
    pub idle_ttl_secs: u64,
    #[serde(default = "default_web_abs_secs")]
    pub absolute_ttl_secs: u64,
    #[serde(default = "default_renew_pct")]
    pub sliding_renew_percent: u8,
    #[serde(default = "default_last_seen_throttle")]
    pub last_seen_throttle_secs: u64,
    #[serde(default)]
    pub max_concurrent: Option<usize>,
    #[serde(default)]
    pub overflow_policy: OverflowPolicy,
    #[serde(default)]
    pub single_device_exclusive: bool,
    #[serde(default)]
    pub cookie: CookiePolicy,
}

fn default_web_idle_secs() -> u64 {
    7 * 86_400
}
fn default_web_abs_secs() -> u64 {
    30 * 86_400
}
fn default_renew_pct() -> u8 {
    50
}
fn default_last_seen_throttle() -> u64 {
    60
}

impl Default for WebSessionConfig {
    fn default() -> Self {
        Self {
            transport: SessionTransport::CookieOrBearer,
            idle_ttl_secs: default_web_idle_secs(),
            absolute_ttl_secs: default_web_abs_secs(),
            sliding_renew_percent: default_renew_pct(),
            last_seen_throttle_secs: default_last_seen_throttle(),
            max_concurrent: None,
            overflow_policy: OverflowPolicy::EvictOldest,
            single_device_exclusive: false,
            cookie: CookiePolicy::default(),
        }
    }
}

impl WebSessionConfig {
    pub fn idle_ttl(&self) -> Duration {
        Duration::from_secs(self.idle_ttl_secs)
    }

    pub fn absolute_ttl(&self) -> Duration {
        Duration::from_secs(self.absolute_ttl_secs)
    }

    pub fn validate(&self) -> Result<(), IdentityError> {
        if self.idle_ttl_secs == 0 || self.idle_ttl_secs > self.absolute_ttl_secs {
            return Err(IdentityError::Configuration(
                "web session requires 0 < idle_ttl_secs <= absolute_ttl_secs".to_owned(),
            ));
        }
        if self.sliding_renew_percent > 100 {
            return Err(IdentityError::Configuration(
                "sliding_renew_percent must be 0..=100".to_owned(),
            ));
        }
        if self.cookie.partitioned && !self.cookie.secure {
            return Err(IdentityError::Configuration(
                "partitioned cookie requires secure = true".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 移动/桌面 App 设备会话配置（支持 `single_device_exclusive` 与 `device_id` 强校验）。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSessionConfig {
    #[serde(default = "default_app_idle_secs")]
    pub idle_ttl_secs: u64,
    #[serde(default = "default_app_abs_secs")]
    pub absolute_ttl_secs: u64,
    #[serde(default = "default_renew_pct")]
    pub sliding_renew_percent: u8,
    #[serde(default)]
    pub max_concurrent: Option<usize>,
    #[serde(default)]
    pub overflow_policy: OverflowPolicy,
    #[serde(default)]
    pub single_device_exclusive: bool,
    #[serde(default = "default_true")]
    pub bind_device_id: bool,
    #[serde(default = "default_device_header")]
    pub device_id_header: String,
}

fn default_app_idle_secs() -> u64 {
    30 * 86_400
}
fn default_app_abs_secs() -> u64 {
    180 * 86_400
}
fn default_device_header() -> String {
    "x-device-id".to_owned()
}

impl Default for AppSessionConfig {
    fn default() -> Self {
        Self {
            idle_ttl_secs: default_app_idle_secs(),
            absolute_ttl_secs: default_app_abs_secs(),
            sliding_renew_percent: default_renew_pct(),
            max_concurrent: None,
            overflow_policy: OverflowPolicy::EvictOldest,
            single_device_exclusive: false,
            bind_device_id: true,
            device_id_header: default_device_header(),
        }
    }
}

impl AppSessionConfig {
    pub fn idle_ttl(&self) -> Duration {
        Duration::from_secs(self.idle_ttl_secs)
    }

    pub fn absolute_ttl(&self) -> Duration {
        Duration::from_secs(self.absolute_ttl_secs)
    }

    pub fn validate(&self) -> Result<(), IdentityError> {
        if self.idle_ttl_secs == 0 || self.idle_ttl_secs > self.absolute_ttl_secs {
            return Err(IdentityError::Configuration(
                "app session requires 0 < idle_ttl_secs <= absolute_ttl_secs".to_owned(),
            ));
        }
        if self.device_id_header.trim().is_empty() {
            return Err(IdentityError::Configuration(
                "device_id_header must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 匿名游客（`guest`）惰性建号、IP 限流、原地转正与过期清理策略。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSessionConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_guest_idle_secs")]
    pub idle_ttl_secs: u64,
    #[serde(default = "default_guest_abs_secs")]
    pub absolute_ttl_secs: u64,
    #[serde(default = "default_true")]
    pub allow_upgrade_in_place: bool,
    /// 同源 IP 每分钟允许新建游客主体的上限（防爬虫灌库）。
    #[serde(default = "default_guest_ip_rpm")]
    pub max_creations_per_ip_per_min: u32,
    /// 未转正过期游客在超过该天数后由后台定时任务分批清理。
    #[serde(default = "default_guest_cleanup_days")]
    pub expire_cleanup_days: u64,
}

fn default_guest_idle_secs() -> u64 {
    30 * 86_400
}
fn default_guest_abs_secs() -> u64 {
    365 * 86_400
}
fn default_guest_ip_rpm() -> u32 {
    20
}
fn default_guest_cleanup_days() -> u64 {
    30
}

impl Default for GuestSessionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_ttl_secs: default_guest_idle_secs(),
            absolute_ttl_secs: default_guest_abs_secs(),
            allow_upgrade_in_place: true,
            max_creations_per_ip_per_min: default_guest_ip_rpm(),
            expire_cleanup_days: default_guest_cleanup_days(),
        }
    }
}

impl GuestSessionConfig {
    pub fn validate(&self) -> Result<(), IdentityError> {
        if self.idle_ttl_secs == 0 || self.idle_ttl_secs > self.absolute_ttl_secs {
            return Err(IdentityError::Configuration(
                "guest session requires 0 < idle_ttl_secs <= absolute_ttl_secs".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 会话策略总集。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPolicy {
    #[serde(default)]
    pub web: WebSessionConfig,
    #[serde(default)]
    pub app_device: AppSessionConfig,
    #[serde(default)]
    pub guest: GuestSessionConfig,
    #[serde(default = "default_revoked_retention")]
    pub revoked_retention_days: u64,
    #[serde(default = "default_ticket_ttl")]
    pub session_ticket_ttl_secs: u64,
    #[serde(default = "default_recent_auth_ttl")]
    pub recent_auth_ttl_secs: u64,
}

fn default_revoked_retention() -> u64 {
    7
}
fn default_ticket_ttl() -> u64 {
    30
}
fn default_recent_auth_ttl() -> u64 {
    600
}

impl Default for SessionPolicy {
    fn default() -> Self {
        Self {
            web: WebSessionConfig::default(),
            app_device: AppSessionConfig::default(),
            guest: GuestSessionConfig::default(),
            revoked_retention_days: default_revoked_retention(),
            session_ticket_ttl_secs: default_ticket_ttl(),
            recent_auth_ttl_secs: default_recent_auth_ttl(),
        }
    }
}

impl SessionPolicy {
    pub fn validate(&self) -> Result<(), IdentityError> {
        self.web.validate()?;
        self.app_device.validate()?;
        self.guest.validate()?;
        if self.session_ticket_ttl_secs == 0 || self.session_ticket_ttl_secs > 300 {
            return Err(IdentityError::Configuration(
                "session_ticket_ttl_secs must be 1..=300".to_owned(),
            ));
        }
        Ok(())
    }
}
