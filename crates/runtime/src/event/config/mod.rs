use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// `event` 配置段：控制进程内事件订阅处理器的执行时限。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct EventConfig {
    /// 单次普通事件订阅回调的执行超时；超时后取消当前调用并释放队列配额。
    #[serde(with = "kxed_duration")]
    pub handler_timeout: Duration,
}

kxed_core::config_section!(EventConfig, owners = [crate::event::EventPlugin]);

impl ConfigSection for EventConfig {
    const NAMESPACE: &'static str = "event";

    fn defaults() -> Value {
        json!({ "handler_timeout": "30s" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.handler_timeout.is_zero()
            || Instant::now().checked_add(self.handler_timeout).is_none()
        {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "handler_timeout must be positive and fit the runtime clock".to_owned(),
            });
        }
        Ok(())
    }
}

impl EventConfig {
    pub(crate) fn handler_timeout(&self) -> Duration {
        self.handler_timeout
    }
}

#[cfg(test)]
mod tests;
