use crate::config::redis_error;
use fred::clients::Pool;
use fred::prelude::ClientLike;
use kxed_core::plugin::PluginResult;
use std::time::Duration;
use tokio::time::timeout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HealthVerdict {
    Ready,
    NotReady,
}

// WHY: 依赖探测抖动只该让 readiness 转红，所以降级要求连续失败达到阈值、恢复只要一次成功，
// 并且走 not_ready_soft 不触碰 admission，避免一次抖动把本机踢出 Resident 放置候选集。
pub(crate) struct HealthGate {
    threshold: u32,
    consecutive_failures: u32,
    degraded: bool,
}

impl HealthGate {
    pub(crate) fn new(threshold: u32) -> Self {
        Self {
            threshold: threshold.max(1),
            consecutive_failures: 0,
            degraded: false,
        }
    }

    pub(crate) fn record(&mut self, healthy: bool) -> Option<HealthVerdict> {
        if healthy {
            self.consecutive_failures = 0;
            if !self.degraded {
                return None;
            }
            self.degraded = false;
            return Some(HealthVerdict::Ready);
        }
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.degraded || self.consecutive_failures < self.threshold {
            return None;
        }
        self.degraded = true;
        Some(HealthVerdict::NotReady)
    }
}

pub(crate) async fn probe(pool: &Pool, duration: Duration) -> PluginResult {
    let pong = timeout(duration, pool.ping::<String>(None))
        .await
        .map_err(|_| redis_error("redis health check timed out"))?
        .map_err(|_| redis_error("redis health check failed"))?;
    if pong == "PONG" {
        Ok(())
    } else {
        Err(redis_error(
            "redis health check returned an invalid response",
        ))
    }
}
