use crate::config::{fred_error, redis_error};
use crate::connections::ConnectionTasks;
use fred::clients::Pool;
use fred::prelude::ClientLike;
use fred::types::InfoKind;
use kxed_core::plugin::{HealthGate, HealthVerdict, PluginHealth, PluginResult, PluginStopToken};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{sleep, timeout};

pub(crate) async fn probe(pool: &Pool, duration: Duration) -> PluginResult {
    timeout(duration, check(pool))
        .await
        .map_err(|_| redis_error("redis health check timed out"))?
}

async fn check(pool: &Pool) -> PluginResult {
    let pong = pool
        .ping::<String>(None)
        .await
        .map_err(|error| fred_error("redis health check failed", &error))?;
    if pong != "PONG" {
        return Err(redis_error(
            "redis health check returned an invalid response",
        ));
    }
    if pool.client_config().server.is_clustered() {
        return Ok(());
    }
    // 主节点被 REPLICAOF 降级后 PING 照常成功而写入全部 READONLY；INFO 被禁用时只能退回 PING。
    match pool.info::<String>(Some(InfoKind::Replication)).await {
        Ok(info) if replica_role(&info) => Err(redis_error(
            "redis endpoint is a replica; writes fail with READONLY",
        )),
        _ => Ok(()),
    }
}

fn replica_role(info: &str) -> bool {
    info.lines()
        .any(|line| matches!(line.trim(), "role:slave" | "role:replica"))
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
        let was_degraded = self.gate.degraded();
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
