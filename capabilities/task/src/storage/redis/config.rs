use super::super::{connection_rules, TaskStoreError};
use fred::prelude::{Builder, Config, ReconnectPolicy};
use fred::socket2::TcpKeepalive;
use fred::types::config::UnresponsiveConfig;
use kxed_core::audit::ActorIdKind;
use kxed_core::{ExposeSecret, SecretString};
use std::time::Duration;

#[derive(Clone, serde::Deserialize)]
pub struct RedisTaskStoreConfig {
    pub url: SecretString,
    pub namespace: String,
    pub max_connections: u32,
    #[serde(with = "humantime_serde")]
    pub startup_timeout: Duration,
    #[serde(with = "humantime_serde")]
    pub connect_timeout: Duration,
    /// 由 `[audit]` 注入，不属于 `tasks.storage` 配置。
    #[serde(skip, default = "default_actor_id")]
    pub actor_id: ActorIdKind,
}

fn default_actor_id() -> ActorIdKind {
    ActorIdKind::BigInt
}

impl Default for RedisTaskStoreConfig {
    fn default() -> Self {
        Self {
            url: "redis://127.0.0.1:6379/0".to_owned().into(),
            namespace: "kxed".into(),
            max_connections: 4,
            startup_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(5),
            actor_id: default_actor_id(),
        }
    }
}

impl RedisTaskStoreConfig {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        connection_rules::validate(
            self.url.expose_secret(),
            &self.namespace,
            self.max_connections,
            self.startup_timeout,
            self.connect_timeout,
        )?;
        self.client_config().map(drop)
    }

    pub(super) fn pool(&self) -> Result<fred::clients::Pool, TaskStoreError> {
        self.validate()?;
        let mut config = self.client_config()?;
        config.fail_fast = false;
        Builder::from_config(config)
            .with_connection_config(|connection| {
                connection.connection_timeout = self.connect_timeout;
                connection.internal_command_timeout = self.connect_timeout;
                // 断线后的自动重发会把一次 claim 变成两次，失去第一次租约的确认。
                connection.max_command_attempts = 1;
                connection.max_command_buffer_len = 1024;
                connection.tcp.nodelay = Some(true);
                // 命令超时不会断开连接；只有 unresponsive 检查会强制重连，黑洞主节点才不必等内核重传耗尽。
                connection.unresponsive = unresponsive(self.connect_timeout);
                connection.tcp.keepalive = Some(tcp_keepalive());
                // unresponsive 按最近一次写入计时，持续写入的连接靠内核在未确认数据超时后断开。
                #[cfg(any(target_os = "android", target_os = "fuchsia", target_os = "linux"))]
                {
                    connection.tcp.user_timeout = Some(self.connect_timeout);
                }
            })
            .with_performance_config(|performance| {
                performance.default_command_timeout = self.connect_timeout
            })
            .set_policy(ReconnectPolicy::new_exponential(0, 100, 1000, 2))
            .build_pool(self.max_connections as usize)
            .map_err(|_| {
                TaskStoreError::InvalidConfig("url and max_connections cannot build a Redis pool")
            })
    }

    fn client_config(&self) -> Result<Config, TaskStoreError> {
        let invalid_url = TaskStoreError::InvalidConfig(connection_rules::URL_SYNTAX_RULE);
        let url = self.url.expose_secret();
        let (scheme, rest) = url.split_once("://").ok_or(invalid_url)?;
        let scheme = match scheme {
            "redis" | "valkey" => "redis",
            "rediss" | "valkeys" if cfg!(feature = "storage-redis-rustls") => "rediss",
            _ => return Err(TaskStoreError::UnsupportedBackend),
        };
        Config::from_url(&format!("{scheme}://{rest}")).map_err(|_| invalid_url)
    }
}

const KEEPALIVE_IDLE: Duration = Duration::from_secs(15);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);

fn unresponsive(command_timeout: Duration) -> UnresponsiveConfig {
    UnresponsiveConfig {
        max_timeout: Some(command_timeout),
        interval: (command_timeout / 3).max(Duration::from_millis(10)),
    }
}

fn tcp_keepalive() -> TcpKeepalive {
    TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_INTERVAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fred::interfaces::ClientLike;

    #[test]
    fn pool_detects_black_holed_connections_within_the_command_timeout() {
        let config = RedisTaskStoreConfig {
            connect_timeout: Duration::from_millis(900),
            ..RedisTaskStoreConfig::default()
        };
        let pool = config.pool().unwrap();
        for client in pool.clients() {
            let connection = client.connection_config();
            assert_eq!(
                connection.unresponsive.max_timeout,
                Some(Duration::from_millis(900))
            );
            assert_eq!(connection.unresponsive.interval, Duration::from_millis(300));
            assert_eq!(connection.max_command_attempts, 1);
            assert!(connection.tcp.keepalive.is_some());
            #[cfg(target_os = "linux")]
            assert_eq!(
                connection.tcp.user_timeout,
                Some(Duration::from_millis(900))
            );
        }
    }
}
