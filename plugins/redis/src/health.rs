use crate::config::{fred_error, redis_error};
use crate::connections::ConnectionTasks;
use fred::clients::Pool;
use fred::prelude::ClientLike;
use kxed_core::plugin::{PluginHealth, PluginResult, PluginStopToken};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{sleep, timeout};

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
        .map_err(|error| fred_error("redis health check failed", &error))?;
    if pong == "PONG" {
        Ok(())
    } else {
        Err(redis_error(
            "redis health check returned an invalid response",
        ))
    }
}

pub(crate) struct HealthWatch {
    pub(crate) pool: Arc<Pool>,
    pub(crate) connections: ConnectionTasks,
    pub(crate) health: PluginHealth,
    pub(crate) stop: PluginStopToken,
    pub(crate) interval: Duration,
    pub(crate) probe_timeout: Duration,
    pub(crate) gate: HealthGate,
}

impl HealthWatch {
    pub(crate) async fn run(mut self) -> PluginResult {
        loop {
            // WHY: 重连次数耗尽后 router task 结束且不再重连，pool 永久失效；返回错误让 manager 走 fail 关闭 admission
            if self.connections.any_exited() && !self.stop.is_cancelled() {
                return Err(redis_error(
                    "redis connection task exited; the pool no longer reconnects",
                ));
            }
            // WHY: 先探测再等待，恢复不必先耗掉一个完整 health_check_interval
            let outcome = tokio::select! {
                _ = self.stop.cancelled() => return Ok(()),
                outcome = probe(&self.pool, self.probe_timeout) => outcome,
            };
            self.apply(outcome);
            tokio::select! {
                _ = self.stop.cancelled() => return Ok(()),
                _ = sleep(self.interval) => {}
            }
        }
    }

    fn apply(&mut self, outcome: PluginResult) {
        let was_degraded = self.gate.degraded;
        match (self.gate.record(outcome.is_ok()), outcome) {
            (Some(HealthVerdict::Ready), _) => {
                tracing::info!("redis health check recovered; plugin readiness restored");
                self.health.ready();
            }
            (Some(HealthVerdict::NotReady), Err(error)) => {
                tracing::warn!(error = %error, "redis health check reached the failure threshold; plugin readiness degraded");
                self.health.not_ready_soft(error.to_string());
            }
            (None, Err(error)) if was_degraded => {
                tracing::debug!(error = %error, "redis health check still failing");
            }
            (None, Err(error)) => tracing::warn!(error = %error, "redis health check failed"),
            (_, Ok(())) => {}
        }
    }
}
