use super::connections::{connect_single, ConnectionTasks, PROBE};
use crate::redis::config::{fred_error, redis_error};
use crate::redis::RedisConfig;
use fred::clients::Client;
use fred::error::Error;
use fred::prelude::{ClientLike, Config};
use fred::types::config::Server;
use fred::types::{ClusterHash, ConnectHandle, CustomCommand, InfoKind};
use kxed_core::plugin::{HealthGate, HealthVerdict, PluginHealth, PluginResult, PluginStopToken};
use std::time::Duration;
use tokio::sync::broadcast::error::TryRecvError;
use tokio::sync::broadcast::Receiver;
use tokio::time::{sleep, timeout};

/// 探测独占的连接。业务命令排满 pool 的队列时，共用 pool 的探测会先超时，把繁忙误报为不可用。
pub(crate) struct ProbeClient {
    client: Client,
    task: ConnectHandle,
}

impl ProbeClient {
    pub(crate) async fn connect(config: &RedisConfig, client: Config) -> PluginResult<Self> {
        let client = config.build_probe(client)?;
        let task = connect_single(
            client.connect(),
            client.wait_for_connect(),
            config.startup_timeout,
            &PROBE,
        )
        .await?;
        Ok(Self { client, task })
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

pub(super) async fn probe(probe: &ProbeClient, duration: Duration) -> PluginResult {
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
        return check_cluster_state(client).await;
    }
    // 主节点被 REPLICAOF 降级后 PING 照常成功而写入全部 READONLY；INFO 被 ACL/改名禁用时退回 PING。
    match client.info::<String>(Some(InfoKind::Replication)).await {
        Ok(info) if replica_role(&info) => {
            // 旧主节点降级后不断开普通连接，探测只发 PING/INFO 收不到 READONLY；只有重连才会重新解析 DNS 找到新主节点。
            client.force_reconnection().await.map_err(|error| {
                fred_error(
                    "redis endpoint is a replica; probe reconnect failed",
                    &error,
                )
            })?;
            Err(redis_error(
                "redis endpoint is a replica; writes fail with READONLY",
            ))
        }
        Ok(_) => Ok(()),
        Err(error) if is_command_disabled(&error) => Ok(()),
        Err(error) => Err(fred_error("redis health check failed", &error)),
    }
}

async fn check_cluster_state(client: &Client) -> PluginResult {
    let cmd = CustomCommand::new_static("CLUSTER", ClusterHash::Random, false);
    match client.custom::<String, _>(cmd, vec!["INFO"]).await {
        Ok(info) if cluster_state_failed(&info) => Err(redis_error("redis cluster state is fail")),
        Ok(_) => Ok(()),
        Err(error) if is_command_disabled(&error) => Ok(()),
        Err(error) => Err(fred_error("redis cluster health check failed", &error)),
    }
}

fn replica_role(info: &str) -> bool {
    info.lines()
        .any(|line| matches!(line.trim(), "role:slave" | "role:replica"))
}

fn cluster_state_failed(info: &str) -> bool {
    info.lines().any(|line| {
        line.trim()
            .strip_prefix("cluster_state:")
            .is_some_and(|state| state.trim() != "ok")
    })
}

fn is_command_disabled(error: &Error) -> bool {
    let details = error.details();
    details.starts_with("NOPERM")
        || details.contains("unknown command")
        || details.contains("unknown subcommand")
}

pub(super) struct HealthWatch {
    pub(super) probe: ProbeClient,
    pub(super) connections: ConnectionTasks,
    pub(super) pool_errors: Vec<Receiver<(Error, Option<Server>)>>,
    pub(super) health: PluginHealth,
    pub(super) stop: PluginStopToken,
    pub(super) interval: Duration,
    pub(super) probe_timeout: Duration,
    pub(super) gate: HealthGate,
}

impl HealthWatch {
    pub(super) async fn run(mut self) -> PluginResult {
        loop {
            // 重连次数耗尽后 router task 退出，连接池永久失效；返回错误驱动 manager 关闭准入
            if (self.connections.any_exited() || self.probe.exited()) && !self.stop.is_cancelled() {
                return Err(redis_error(
                    "redis connection task exited; the pool no longer reconnects",
                ));
            }
            // 先探测再等待，恢复不必先耗掉一个完整 health_check_interval
            let outcome = tokio::select! {
                _ = self.stop.cancelled() => return Ok(()),
                outcome = probe(&self.probe, self.probe_timeout) => outcome,
            };
            self.apply(outcome);
            self.report_pool_errors();
            tokio::select! {
                _ = self.stop.cancelled() => return Ok(()),
                _ = sleep(self.interval) => {}
            }
        }
    }

    fn apply(&mut self, outcome: PluginResult) {
        let was_degraded = self.gate.is_degraded();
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

    /// 按探测周期汇总一次业务客户端重连错误（如认证失败或连接数满）并输出 warn 日志。
    fn report_pool_errors(&mut self) {
        let mut failures = 0u64;
        let mut last = None;
        for errors in &mut self.pool_errors {
            loop {
                match errors.try_recv() {
                    Ok((error, _)) => {
                        failures += 1;
                        last = Some(fred_error("redis pool connection failed", &error));
                    }
                    Err(TryRecvError::Lagged(missed)) => failures += missed,
                    Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                }
            }
        }
        if failures > 0 {
            let error = last.map(|error| error.to_string()).unwrap_or_default();
            tracing::warn!(failures, error = %error, "redis pool connections failed since the last health check");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cluster_state_failed, is_command_disabled, replica_role};
    use fred::error::{Error, ErrorKind};

    #[test]
    fn replica_role_matches_slave_and_replica_only() {
        assert!(replica_role("# Replication\r\nrole:slave\r\n"));
        assert!(replica_role("role:replica\n"));
        assert!(!replica_role("# Replication\r\nrole:master\r\n"));
    }

    #[test]
    fn cluster_state_failed_detects_non_ok_states() {
        assert!(!cluster_state_failed(
            "cluster_state:ok\r\ncluster_slots_assigned:16384\r\n"
        ));
        assert!(cluster_state_failed(
            "cluster_state:fail\r\ncluster_slots_assigned:10922\r\n"
        ));
        assert!(cluster_state_failed("cluster_state:degraded\n"));
        assert!(!cluster_state_failed(""));
    }

    #[test]
    fn is_command_disabled_only_ignores_acl_or_unknown_command() {
        assert!(is_command_disabled(&Error::new(
            ErrorKind::Unknown,
            "NOPERM this user has no permissions to run the 'cluster|info' command"
        )));
        assert!(is_command_disabled(&Error::new(
            ErrorKind::Unknown,
            "ERR unknown command 'INFO'"
        )));
        assert!(is_command_disabled(&Error::new(
            ErrorKind::Unknown,
            "ERR unknown subcommand 'INFO'"
        )));
        assert!(!is_command_disabled(&Error::new(
            ErrorKind::Config,
            "ERR This instance has cluster support disabled"
        )));
        assert!(!is_command_disabled(&Error::new(
            ErrorKind::IO,
            "connection reset"
        )));
        assert!(!is_command_disabled(&Error::new(
            ErrorKind::Cluster,
            "CLUSTERDOWN The cluster is down"
        )));
    }
}
