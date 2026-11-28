use crate::auth::config::{section_error, whole_seconds, AuthConfig};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use std::time::Duration;

const MAX_LIFETIME: Duration = Duration::from_secs(31_536_000);

/// 有状态认证记录的生命周期、容量、操作超时、清理批次与软删除保留期配置。
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct StatefulAuthConfig {
    #[serde(with = "kxed_duration")]
    pub token_lifetime: Duration,
    #[serde(with = "kxed_duration")]
    pub session_lifetime: Duration,
    #[serde(with = "kxed_duration")]
    pub session_idle_timeout: Duration,
    /// 「记住我」登录的 cookie 认证记录有效期，期间不按 `session_idle_timeout` 闲置过期，浏览器重启后仍保持登录。
    #[serde(with = "kxed_duration")]
    pub remember_lifetime: Duration,
    pub max_sessions_per_subject: usize,
    #[serde(with = "kxed_duration")]
    pub operation_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub cleanup_interval: Duration,
    pub cleanup_batch_size: usize,
    /// 清理与存储探测连续失败达到该次数才让 readiness 转红，一次抖动不摘流量。
    pub health_check_failure_threshold: u32,
    /// 撤销的记录软删除后保留多久再物理删除；0 表示撤销时直接删除。
    #[serde(with = "kxed_duration")]
    pub revoked_retention: Duration,
}

impl Default for StatefulAuthConfig {
    fn default() -> Self {
        Self {
            token_lifetime: Duration::from_secs(604_800),
            session_lifetime: Duration::from_secs(86_400),
            session_idle_timeout: Duration::from_secs(1_800),
            remember_lifetime: Duration::from_secs(2_592_000),
            max_sessions_per_subject: 64,
            operation_timeout: Duration::from_secs(5),
            cleanup_interval: Duration::from_secs(300),
            cleanup_batch_size: 1_000,
            health_check_failure_threshold: 3,
            revoked_retention: Duration::from_secs(604_800),
        }
    }
}

impl StatefulAuthConfig {
    pub fn with_token_lifetime(mut self, token_lifetime: Duration) -> Self {
        self.token_lifetime = token_lifetime;
        self
    }

    pub fn with_session_lifetime(mut self, session_lifetime: Duration) -> Self {
        self.session_lifetime = session_lifetime;
        self
    }

    pub fn with_session_idle_timeout(mut self, session_idle_timeout: Duration) -> Self {
        self.session_idle_timeout = session_idle_timeout;
        self
    }

    pub fn with_remember_lifetime(mut self, remember_lifetime: Duration) -> Self {
        self.remember_lifetime = remember_lifetime;
        self
    }

    pub fn with_max_sessions_per_subject(mut self, max_sessions_per_subject: usize) -> Self {
        self.max_sessions_per_subject = max_sessions_per_subject;
        self
    }

    pub fn with_operation_timeout(mut self, operation_timeout: Duration) -> Self {
        self.operation_timeout = operation_timeout;
        self
    }

    pub fn with_cleanup_interval(mut self, cleanup_interval: Duration) -> Self {
        self.cleanup_interval = cleanup_interval;
        self
    }

    pub fn with_cleanup_batch_size(mut self, cleanup_batch_size: usize) -> Self {
        self.cleanup_batch_size = cleanup_batch_size;
        self
    }

    pub fn with_health_check_failure_threshold(mut self, threshold: u32) -> Self {
        self.health_check_failure_threshold = threshold;
        self
    }

    pub fn with_revoked_retention(mut self, revoked_retention: Duration) -> Self {
        self.revoked_retention = revoked_retention;
        self
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        let range = |name: &str, value, min, max| {
            ConfigError::ensure_duration_range(AuthConfig::NAMESPACE, name, value, min, max)
        };
        let second = Duration::from_secs(1);
        range(
            "stateful.token_lifetime",
            self.token_lifetime,
            second,
            MAX_LIFETIME,
        )?;
        range(
            "stateful.session_lifetime",
            self.session_lifetime,
            second,
            MAX_LIFETIME,
        )?;
        range(
            "stateful.session_idle_timeout",
            self.session_idle_timeout,
            Duration::ZERO,
            self.session_lifetime,
        )?;
        range(
            "stateful.remember_lifetime",
            self.remember_lifetime,
            self.session_lifetime,
            MAX_LIFETIME,
        )?;
        range(
            "stateful.operation_timeout",
            self.operation_timeout,
            second,
            Duration::from_secs(60),
        )?;
        range(
            "stateful.cleanup_interval",
            self.cleanup_interval,
            second,
            Duration::from_secs(3_600),
        )?;
        range(
            "stateful.revoked_retention",
            self.revoked_retention,
            Duration::ZERO,
            MAX_LIFETIME,
        )?;
        // 有效期、闲置期限与保留期按整秒写入认证记录，小数秒会被静默截断。
        whole_seconds("stateful.token_lifetime", self.token_lifetime)?;
        whole_seconds("stateful.session_lifetime", self.session_lifetime)?;
        whole_seconds("stateful.session_idle_timeout", self.session_idle_timeout)?;
        whole_seconds("stateful.remember_lifetime", self.remember_lifetime)?;
        whole_seconds("stateful.revoked_retention", self.revoked_retention)?;
        if !(1..=1_024).contains(&self.max_sessions_per_subject)
            || !(1..=10_000).contains(&self.cleanup_batch_size)
            || !(1..=100).contains(&self.health_check_failure_threshold)
        {
            return Err(section_error(
                "stateful authentication capacity is out of range",
            ));
        }
        Ok(())
    }
}
