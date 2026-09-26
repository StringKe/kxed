use super::super::TaskStoreError;
use fred::prelude::{Builder, Config, ReconnectPolicy};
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
        let url = self.url.expose_secret();
        if url.is_empty()
            || url.len() > 8192
            || url.trim() != url
            || url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
            || self.namespace.is_empty()
            || self.namespace.len() > 128
            || !self
                .namespace
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            || !(1..=256).contains(&self.max_connections)
            || [self.startup_timeout, self.connect_timeout]
                .iter()
                .any(|duration| duration.is_zero() || *duration > Duration::from_secs(300))
        {
            return Err(TaskStoreError::InvalidRecord);
        }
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
            })
            .with_performance_config(|performance| {
                performance.default_command_timeout = self.connect_timeout
            })
            .set_policy(ReconnectPolicy::new_exponential(0, 100, 1000, 2))
            .build_pool(self.max_connections as usize)
            .map_err(|_| TaskStoreError::InvalidRecord)
    }

    fn client_config(&self) -> Result<Config, TaskStoreError> {
        let url = self.url.expose_secret();
        let (scheme, rest) = url.split_once("://").ok_or(TaskStoreError::InvalidRecord)?;
        let scheme = match scheme {
            "redis" | "valkey" => "redis",
            "rediss" | "valkeys" if cfg!(feature = "storage-redis-rustls") => "rediss",
            _ => return Err(TaskStoreError::UnsupportedBackend),
        };
        Config::from_url(&format!("{scheme}://{rest}")).map_err(|_| TaskStoreError::InvalidRecord)
    }
}
