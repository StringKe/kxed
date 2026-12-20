use super::values::bounded_duration;
use super::ConfigError;
use std::time::Duration;

const MIN_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_DRAIN_DELAY: Duration = Duration::from_secs(120);
const MAX_DRAIN_WINDOW: Duration = Duration::from_secs(300);

/// `server.shutdown`：SIGTERM 后的摘流等待、plugin 停机总预算与各排空窗口。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShutdownBudget {
    pub(crate) drain_delay: Duration,
    pub(crate) timeout: Duration,
    pub(crate) http_drain: Duration,
    pub(crate) connection_drain: Duration,
    pub(crate) task_drain: Duration,
}

impl ShutdownBudget {
    pub(crate) const DEFAULT: Self = Self {
        drain_delay: Duration::from_secs(5),
        timeout: crate::plugin::PLUGIN_SHUTDOWN_DEADLINE,
        http_drain: Duration::from_secs(5),
        connection_drain: Duration::from_secs(3),
        task_drain: Duration::from_secs(3),
    };
}

#[derive(serde::Deserialize)]
pub(super) struct ShutdownSection {
    #[serde(with = "kxed_duration")]
    drain_delay: Duration,
    #[serde(with = "kxed_duration")]
    timeout: Duration,
    #[serde(with = "kxed_duration")]
    http_drain: Duration,
    #[serde(with = "kxed_duration")]
    connection_drain: Duration,
    #[serde(with = "kxed_duration")]
    task_drain: Duration,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "drain_delay": "5s",
        "timeout": "12s",
        "http_drain": "5s",
        "connection_drain": "3s",
        "task_drain": "3s",
    })
}

impl ShutdownSection {
    pub(super) fn budget(&self) -> Result<ShutdownBudget, ConfigError> {
        Ok(ShutdownBudget {
            drain_delay: bounded_duration(
                "shutdown.drain_delay",
                self.drain_delay,
                Duration::ZERO,
                MAX_DRAIN_DELAY,
            )?,
            timeout: bounded_duration(
                "shutdown.timeout",
                self.timeout,
                MIN_SHUTDOWN_TIMEOUT,
                MAX_SHUTDOWN_TIMEOUT,
            )?,
            http_drain: bounded_duration(
                "shutdown.http_drain",
                self.http_drain,
                Duration::from_millis(100),
                MAX_DRAIN_WINDOW,
            )?,
            connection_drain: bounded_duration(
                "shutdown.connection_drain",
                self.connection_drain,
                Duration::ZERO,
                MAX_DRAIN_WINDOW,
            )?,
            task_drain: bounded_duration(
                "shutdown.task_drain",
                self.task_drain,
                Duration::ZERO,
                MAX_DRAIN_WINDOW,
            )?,
        })
    }
}
