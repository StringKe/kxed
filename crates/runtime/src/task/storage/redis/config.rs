use super::super::{connection_rules, TaskStoreError};
use fred::prelude::{Builder, Config, ReconnectPolicy};
use fred::socket2::TcpKeepalive;
use fred::types::config::UnresponsiveConfig;
use kxed_core::audit::ActorIdKind;
use kxed_core::{ExposeSecret, SecretString};
use std::time::Duration;

/// Redis 与 Valkey 持久化任务存储连接配置。
#[derive(Clone, serde::Deserialize)]
#[non_exhaustive]
pub struct RedisTaskStoreConfig {
    pub url: SecretString,
    pub namespace: String,
    pub max_connections: u32,
    #[serde(with = "kxed_duration")]
    pub startup_timeout: Duration,
    #[serde(with = "kxed_duration")]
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
    pub fn with_url(mut self, url: impl Into<SecretString>) -> Self {
        self.url = url.into();
        self
    }

    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    pub fn with_max_connections(mut self, max_connections: u32) -> Self {
        self.max_connections = max_connections;
        self
    }

    pub fn with_startup_timeout(mut self, startup_timeout: Duration) -> Self {
        self.startup_timeout = startup_timeout;
        self
    }

    pub fn with_connect_timeout(mut self, connect_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self
    }

    pub fn with_actor_id(mut self, actor_id: ActorIdKind) -> Self {
        self.actor_id = actor_id;
        self
    }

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

    /// 系统根证书在阻塞线程里只加载一次，受启动期限约束；URL 解析本身不读盘。
    pub(super) async fn pool(
        &self,
        deadline: tokio::time::Instant,
    ) -> Result<fred::clients::Pool, TaskStoreError> {
        self.validate()?;
        let (mut config, tls) = self.client_config()?;
        #[cfg(feature = "task-redis-tls")]
        if tls {
            config.tls = Some(root_certificates(deadline).await?);
        }
        #[cfg(not(feature = "task-redis-tls"))]
        let _ = (tls, deadline);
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

    /// Fred 解析 `rediss` 时会同步读取系统根证书，所以一律按明文 scheme 解析，另返回是否需要 TLS。
    fn client_config(&self) -> Result<(Config, bool), TaskStoreError> {
        let invalid_url = TaskStoreError::InvalidConfig(connection_rules::URL_SYNTAX_RULE);
        let url = self.url.expose_secret();
        let (scheme, rest) = url.split_once("://").ok_or(invalid_url)?;
        let tls = match scheme {
            "redis" | "valkey" => false,
            "rediss" | "valkeys" if cfg!(feature = "task-redis-tls") => true,
            "rediss" | "valkeys" => {
                return Err(TaskStoreError::FeatureDisabled {
                    feature: "task-redis-tls",
                    facade_feature: "task-redis-tls",
                })
            }
            _ => return Err(TaskStoreError::UnsupportedBackend),
        };
        let config = Config::from_url(&format!("redis://{rest}")).map_err(|_| invalid_url)?;
        Ok((config, tls))
    }
}

/// 证书加载超时后立即按启动期限返回错误，无需等待后台阻塞线程结束；复用 `kxed_core::tls_client` 统一根证书与显式 provider。
#[cfg(feature = "task-redis-tls")]
async fn root_certificates(
    deadline: tokio::time::Instant,
) -> Result<fred::types::config::TlsConfig, TaskStoreError> {
    use fred::types::config::TlsConnector;
    let load = tokio::task::spawn_blocking(|| {
        kxed_core::tls_client::build_client_config(None).map(TlsConnector::from)
    });
    match tokio::time::timeout_at(deadline, load).await {
        Ok(Ok(Ok(connector))) => Ok(connector.into()),
        Ok(Ok(Err(error))) => Err(crate::task::storage::backend::unavailable(error)),
        Ok(Err(error)) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Ok(Err(_)) => Err(TaskStoreError::Unavailable),
        Err(elapsed) => Err(crate::task::storage::backend::unavailable(elapsed)),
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

    #[cfg(feature = "task-redis-tls")]
    #[test]
    fn tls_urls_parse_without_loading_roots() {
        for url in ["rediss://localhost:6380/0", "valkeys://localhost:6380"] {
            let config = RedisTaskStoreConfig {
                url: url.to_owned().into(),
                ..RedisTaskStoreConfig::default()
            };
            let (parsed, tls) = config.client_config().unwrap();
            assert!(tls, "{url}");
            assert!(parsed.tls.is_none(), "{url}");
        }
    }

    #[cfg(not(feature = "task-redis-tls"))]
    #[test]
    fn tls_urls_without_the_tls_feature_name_the_feature() {
        for url in ["rediss://localhost:6380/0", "valkeys://localhost:6380"] {
            let config = RedisTaskStoreConfig {
                url: url.to_owned().into(),
                ..RedisTaskStoreConfig::default()
            };
            let error = config.client_config().unwrap_err();
            assert!(
                matches!(error, TaskStoreError::FeatureDisabled { .. }),
                "{url}"
            );
            assert!(error.to_string().contains("task-redis-tls"), "{error}");
        }
    }

    #[tokio::test]
    async fn pool_detects_black_holed_connections_within_the_command_timeout() {
        let config = RedisTaskStoreConfig {
            connect_timeout: Duration::from_millis(900),
            ..RedisTaskStoreConfig::default()
        };
        let deadline = tokio::time::Instant::now() + config.startup_timeout;
        let pool = config.pool(deadline).await.unwrap();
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
