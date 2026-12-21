use crate::event::{DEFAULT_MAX_EVENT_HOPS, MAX_ALLOWED_EVENT_HOPS};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn default_max_hops() -> u8 {
    DEFAULT_MAX_EVENT_HOPS
}

/// `event` 配置段：控制进程内事件订阅处理器的执行时限与级联跳数上限。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct EventConfig {
    /// 单次普通事件订阅回调的执行超时；超时后取消当前调用并释放队列配额。
    #[serde(with = "kxed_duration")]
    pub handler_timeout: Duration,
    /// 事件级联触发的最大跳数上限，防止订阅者互相发射形成循环放大。
    #[serde(default = "default_max_hops")]
    pub max_hops: u8,
}

kxed_core::config_section!(EventConfig, owners = [crate::event::EventPlugin]);

impl ConfigSection for EventConfig {
    const NAMESPACE: &'static str = "event";

    fn defaults() -> Value {
        json!({
            "handler_timeout": "30s",
            "max_hops": DEFAULT_MAX_EVENT_HOPS,
        })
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
        if self.max_hops == 0 || self.max_hops > MAX_ALLOWED_EVENT_HOPS {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!("max_hops must be in 1..={MAX_ALLOWED_EVENT_HOPS}"),
            });
        }
        Ok(())
    }
}

impl EventConfig {
    pub(crate) fn handler_timeout(&self) -> Duration {
        self.handler_timeout
    }

    pub(crate) fn max_hops(&self) -> u8 {
        self.max_hops
    }
}

#[cfg(test)]
mod tests;
