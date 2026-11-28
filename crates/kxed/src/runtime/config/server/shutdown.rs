use super::values::bounded_duration;
use super::ConfigError;
use std::time::Duration;

const MAX_SHUTDOWN_WINDOW: Duration = Duration::from_secs(60);

/// `server.shutdown`：SIGTERM 后的摘流等待与各传输面的收尾窗口，都受 plugin 停机总预算约束。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShutdownBudget {
    pub(crate) drain_delay: Duration,
    pub(crate) http_drain: Duration,
    pub(crate) connection_drain: Duration,
}

impl ShutdownBudget {
    pub(crate) const DEFAULT: Self = Self {
        drain_delay: Duration::from_secs(5),
        http_drain: Duration::from_secs(5),
        connection_drain: Duration::from_secs(3),
    };
}

#[derive(serde::Deserialize)]
pub(super) struct ShutdownSection {
    #[serde(with = "kxed_duration")]
    drain_delay: Duration,
    #[serde(with = "kxed_duration")]
    http_drain: Duration,
    #[serde(with = "kxed_duration")]
    connection_drain: Duration,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({ "drain_delay": "5s", "http_drain": "5s", "connection_drain": "3s" })
}

impl ShutdownSection {
    pub(super) fn budget(&self) -> Result<ShutdownBudget, ConfigError> {
        Ok(ShutdownBudget {
            drain_delay: bounded_duration(
                "shutdown.drain_delay",
                self.drain_delay,
                Duration::ZERO,
                MAX_SHUTDOWN_WINDOW,
            )?,
            http_drain: bounded_duration(
                "shutdown.http_drain",
                self.http_drain,
                Duration::from_millis(100),
                MAX_SHUTDOWN_WINDOW,
            )?,
            connection_drain: bounded_duration(
                "shutdown.connection_drain",
                self.connection_drain,
                Duration::ZERO,
                MAX_SHUTDOWN_WINDOW,
            )?,
        })
    }
}
