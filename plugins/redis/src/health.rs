use crate::config::{fred_error, redis_error};
use crate::connections::ConnectionTasks;
use crate::RedisConfig;
use fred::clients::Client;
use fred::prelude::ClientLike;
use fred::types::{ConnectHandle, InfoKind};
use kxed_core::plugin::{HealthGate, HealthVerdict, PluginHealth, PluginResult, PluginStopToken};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// 探测独占的连接。业务命令排满 pool 的队列时，共用 pool 的探测会先超时，把繁忙误报为不可用。
pub(crate) struct ProbeClient {
    client: Client,
    task: ConnectHandle,
}

impl ProbeClient {
    pub(crate) async fn connect(config: &RedisConfig) -> PluginResult<Self> {
        let client = config.build_probe()?;
        let task = client.connect();
        let probe = Self { client, task };
        timeout(config.startup_timeout(), probe.client.wait_for_connect())
            .await
            .map_err(|_| redis_error("redis probe connection timed out"))?
            .map_err(|error| fred_error("redis health check failed", &error))?;
        Ok(probe)
    }

    fn exited(&self) -> bool {
        self.task.is_finished()
    }
}

impl Drop for ProbeClient {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) async fn probe(probe: &ProbeClient, duration: Duration) -> PluginResult {
    timeout(duration, check(&probe.client))
        .await
        .map_err(|_| redis_error("redis health check timed out"))?
}

async fn check(client: &Client) -> PluginResult {
    let pong = client
        .ping::<String>(None)
        .await
        .map_err(|error| fred_error("redis health check failed", &error))?;
    if pong != "PONG" {
        return Err(redis_error(
            "redis health check returned an invalid response",
        ));
    }
    if client.client_config().server.is_clustered() {
        return Ok(());
    }
    // 主节点被 REPLICAOF 降级后 PING 照常成功而写入全部 READONLY；INFO 被禁用时只能退回 PING。
    match client.info::<String>(Some(InfoKind::Replication)).await {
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
    pub(crate) probe: ProbeClient,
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
            if (self.connections.any_exited() || self.probe.exited()) && !self.stop.is_cancelled() {
                return Err(redis_error(
                    "redis connection task exited; the pool no longer reconnects",
                ));
            }
            // WHY: 先探测再等待，恢复不必先耗掉一个完整 health_check_interval
            let outcome = tokio::select! {
                _ = self.stop.cancelled() => return Ok(()),
                outcome = probe(&self.probe, self.probe_timeout) => outcome,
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
