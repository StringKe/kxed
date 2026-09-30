use crate::config::section_error;
use kxed_core::ConfigError;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatefulAuthConfig {
    pub token_lifetime_seconds: u64,
    pub session_lifetime_seconds: u64,
    pub session_idle_seconds: u64,
    pub max_sessions_per_subject: usize,
    pub operation_timeout_seconds: u64,
    pub cleanup_interval_seconds: u64,
    pub cleanup_batch_size: usize,
    /// 清理与存储探测连续失败达到该次数才让 readiness 转红，一次抖动不摘流量。
    pub health_failure_threshold: u32,
    /// 撤销的记录软删除后保留多久再物理删除；0 表示撤销时直接删除。
    pub revoked_retention_seconds: u64,
}

impl Default for StatefulAuthConfig {
    fn default() -> Self {
        Self {
            token_lifetime_seconds: 2_592_000,
            session_lifetime_seconds: 86_400,
            session_idle_seconds: 1_800,
            max_sessions_per_subject: 64,
            operation_timeout_seconds: 5,
            cleanup_interval_seconds: 300,
            cleanup_batch_size: 1_000,
            health_failure_threshold: 3,
            revoked_retention_seconds: 604_800,
        }
    }
}

impl StatefulAuthConfig {
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=31_536_000).contains(&self.token_lifetime_seconds)
            || !(1..=31_536_000).contains(&self.session_lifetime_seconds)
            || self.session_idle_seconds > self.session_lifetime_seconds
            || !(1..=1_024).contains(&self.max_sessions_per_subject)
            || !(1..=60).contains(&self.operation_timeout_seconds)
            || !(1..=3_600).contains(&self.cleanup_interval_seconds)
            || !(1..=10_000).contains(&self.cleanup_batch_size)
            || !(1..=100).contains(&self.health_failure_threshold)
            || self.revoked_retention_seconds > 31_536_000
        {
            return Err(section_error(
                "stateful authentication lifetime, idle timeout or capacity is out of range",
            ));
        }
        Ok(())
    }
}
