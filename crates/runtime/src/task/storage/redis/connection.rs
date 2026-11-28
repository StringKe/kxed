use super::{scripts, Inner, RedisTaskStore, RedisTaskStoreConfig, TaskStoreError};
use fred::interfaces::{ClientLike, ConfigInterface, KeysInterface, LuaInterface};
use fred::types::InfoKind;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

const SCAN_PAGE: &str = "return redis.call('SCAN', ARGV[1], 'MATCH', ARGV[2], 'COUNT', 1000)";

fn persistence_warnings(info: &str, appendfsync: Option<&str>) -> Vec<&'static str> {
    let mut warnings = Vec::new();
    if info.lines().any(|line| line == "aof_enabled:0") {
        warnings.push("aof_disabled");
    }
    if appendfsync.is_some_and(|value| value != "always") {
        warnings.push("appendfsync_not_always");
    }
    warnings
}

impl RedisTaskStore {
    pub async fn connect(config: RedisTaskStoreConfig) -> Result<Self, TaskStoreError> {
        let deadline = tokio::time::Instant::now() + config.startup_timeout;
        let pool = config.pool(deadline).await?;
        let drivers = pool.connect_pool();
        let store = Self {
            inner: Arc::new(Inner {
                pool,
                base: format!("kxed:task:{{{}}}", config.namespace),
                timeout: config.connect_timeout,
                drivers: Mutex::new(drivers),
                turn: AtomicUsize::new(0),
                nonce: AtomicU64::new(uuid::Uuid::new_v4().as_u64_pair().0),
                actor_id: config.actor_id,
                due_skew_ms: Default::default(),
            }),
        };
        let initialized = tokio::time::timeout_at(deadline, async {
            store
                .inner
                .pool
                .wait_for_connect()
                .await
                .map_err(scripts::error)?;
            store.backend_health().await?;
            store.warn_persistence().await?;
            store.initialize_format().await?;
            store
                .eval(&scripts::CLOCK, "clock", serde_json::json!({}), &[])
                .await?;
            Ok(())
        })
        .await
        .unwrap_or_else(|elapsed| Err(crate::task::storage::backend::unavailable(elapsed)));
        if let Err(error) = initialized {
            let _ = store.close().await;
            return Err(error);
        }
        Ok(store)
    }

    pub async fn close(&self) -> Result<(), TaskStoreError> {
        self.close_for(self.inner.timeout).await
    }

    pub(crate) async fn close_for(&self, budget: Duration) -> Result<(), TaskStoreError> {
        let deadline = tokio::time::Instant::now() + budget;
        let mut drivers = self.inner.drivers.lock().await;
        if drivers.is_empty() {
            return Ok(());
        }
        // 重连中的 router 错过 QUIT 的 close 广播且不读命令队列，等它只会耗尽期限，直接 abort
        if !self
            .inner
            .pool
            .clients()
            .iter()
            .all(|client| client.is_connected())
        {
            for driver in drivers.iter() {
                driver.abort();
            }
            for driver in drivers.drain(..) {
                let _ = driver.await;
            }
            return Ok(());
        }
        // Fred 先等在途命令全部回复才写出 QUIT，网络黑洞下期限内完成不了；abort 即关闭连接，属于正常完成
        let quit = tokio::time::timeout_at(deadline, self.inner.pool.quit()).await;
        if !matches!(quit, Ok(Ok(()))) {
            tracing::warn!(
                ?quit,
                "redis quit did not finish; closing the connections without it"
            );
            for driver in drivers.iter() {
                driver.abort();
            }
        }
        let mut result = Ok(());
        for driver in drivers.iter_mut() {
            match tokio::time::timeout_at(deadline, &mut *driver).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) if error.is_panic() => result = Err(TaskStoreError::Unavailable),
                Ok(Err(_)) => {}
                Err(_) => {
                    tracing::warn!(
                        "redis connection did not close within the shutdown budget; aborting it"
                    );
                    driver.abort();
                    if let Err(error) = (&mut *driver).await {
                        if error.is_panic() {
                            result = Err(TaskStoreError::Unavailable);
                        }
                    }
                }
            }
        }
        drivers.clear();
        result
    }

    /// 格式标记仅在命名空间尚无任何键时写入（逐页 `SCAN` 判定空库以避免大实例长时间阻塞）；已有业务键却缺失标记时按损坏拒绝。
    async fn initialize_format(&self) -> Result<(), TaskStoreError> {
        let client = self.inner.pool.next_connected();
        let marker = format!("{}:format", self.inner.base);
        let pattern = format!("{}:*", self.inner.base);
        let present: u32 = client
            .exists(marker.as_str())
            .await
            .map_err(scripts::error)?;
        if present == 1 {
            return Ok(());
        }
        let mut cursor = "0".to_owned();
        loop {
            let (next, keys): (String, Vec<String>) = client
                .eval(
                    SCAN_PAGE,
                    Vec::<String>::new(),
                    vec![cursor, pattern.clone()],
                )
                .await
                .map_err(scripts::error)?;
            if keys.iter().any(|key| *key != marker) {
                // 并发启动的进程先写标记再写数据；重读标记把这种情况与标记丢失区分开。
                let present: u32 = client
                    .exists(marker.as_str())
                    .await
                    .map_err(scripts::error)?;
                if present == 1 {
                    return Ok(());
                }
                return Err(TaskStoreError::CorruptRecord);
            }
            cursor = next;
            if cursor == "0" {
                break;
            }
        }
        let _: bool = client
            .setnx(marker.as_str(), "1")
            .await
            .map_err(scripts::error)?;
        Ok(())
    }

    async fn warn_persistence(&self) -> Result<(), TaskStoreError> {
        let client = self.inner.pool.next_connected();
        let persistence: String = client
            .info(Some(InfoKind::Persistence))
            .await
            .map_err(scripts::error)?;
        // 托管服务可能禁用 CONFIG，读取失败不能阻止应用选择自己的持久化策略。
        let settings: Option<std::collections::HashMap<String, String>> =
            client.config_get("appendfsync").await.ok();
        let appendfsync = settings
            .as_ref()
            .and_then(|settings| settings.get("appendfsync"))
            .map(String::as_str);
        for reason in persistence_warnings(&persistence, appendfsync) {
            tracing::warn!(
                reason,
                "Redis/Valkey restart may lose acknowledged Task commits and Cron cursors; see capabilities/task/docs/REDIS.md section 持久化边界"
            );
        }
        Ok(())
    }

    pub(super) async fn backend_health(&self) -> Result<(), TaskStoreError> {
        let client = self.inner.pool.next_connected();
        let memory: String = client
            .info(Some(InfoKind::Memory))
            .await
            .map_err(scripts::error)?;
        let server: String = client
            .info(Some(InfoKind::Server))
            .await
            .map_err(scripts::error)?;
        if !memory
            .lines()
            .any(|line| line == "maxmemory_policy:noeviction")
        {
            return Err(TaskStoreError::BackendMisconfigured(
                "maxmemory-policy must be noeviction",
            ));
        }
        if !server
            .lines()
            .any(|line| matches!(line, "redis_mode:standalone" | "server_mode:standalone"))
        {
            return Err(TaskStoreError::UnsupportedBackend);
        }
        // 只拒绝确认低于下限的版本，认不出来的形态放行并记日志。
        kxed_core::server_version::Server::Redis
            .ensure(&server)
            .map_err(|message| {
                tracing::error!(%message, "task storage server version is below the supported floor");
                TaskStoreError::BackendMisconfigured("the Redis/Valkey server is older than the supported floor: Redis 6.2 or Valkey 7.2 (the error log names the version)")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::persistence_warnings;

    #[test]
    fn persistence_warnings_report_disabled_aof_even_when_config_is_unavailable() {
        assert_eq!(
            persistence_warnings("# Persistence\r\naof_enabled:0\r\n", None),
            ["aof_disabled"]
        );
    }

    #[test]
    fn persistence_warnings_report_each_weaker_fsync_policy() {
        for policy in ["everysec", "no"] {
            assert_eq!(
                persistence_warnings("aof_enabled:1\n", Some(policy)),
                ["appendfsync_not_always"]
            );
        }
        assert_eq!(
            persistence_warnings("aof_enabled:0\n", Some("everysec")),
            ["aof_disabled", "appendfsync_not_always"]
        );
    }

    #[test]
    fn persistence_warnings_accept_always_and_do_not_guess_unavailable_settings() {
        assert!(persistence_warnings("aof_enabled:1\n", Some("always")).is_empty());
        assert!(persistence_warnings("aof_enabled:1\n", None).is_empty());
        assert!(persistence_warnings("# Persistence\n", None).is_empty());
        assert!(persistence_warnings("other_aof_enabled:0\n", None).is_empty());
    }
}
