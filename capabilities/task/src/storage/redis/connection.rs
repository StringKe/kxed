use super::{scripts, Inner, RedisTaskStore, RedisTaskStoreConfig, TaskStoreError};
use fred::interfaces::{ClientLike, KeysInterface};
use fred::types::InfoKind;
use std::sync::{atomic::AtomicUsize, Arc};
use std::time::Duration;
use tokio::sync::Mutex;

impl RedisTaskStore {
    pub async fn connect(config: RedisTaskStoreConfig) -> Result<Self, TaskStoreError> {
        let pool = config.pool()?;
        let drivers = pool.connect_pool();
        let store = Self {
            inner: Arc::new(Inner {
                pool,
                base: format!("kxed:task:{{{}}}", config.namespace),
                timeout: config.connect_timeout,
                drivers: Mutex::new(drivers),
                turn: AtomicUsize::new(0),
                actor_id: config.actor_id,
            }),
        };
        let initialized = tokio::time::timeout(config.startup_timeout, async {
            store
                .inner
                .pool
                .wait_for_connect()
                .await
                .map_err(scripts::error)?;
            store.backend_health().await?;
            let _: bool = store
                .inner
                .pool
                .setnx(format!("{}:format", store.inner.base), "1")
                .await
                .map_err(scripts::error)?;
            store
                .eval(&scripts::CLOCK, "clock", serde_json::json!({}), &[])
                .await?;
            Ok(())
        })
        .await
        .unwrap_or_else(|elapsed| Err(crate::storage::backend::unavailable(elapsed)));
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
        // WHY: 重连中的 router 错过 QUIT 的 close 广播且不读命令队列，等它只会耗尽期限，直接 abort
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
        let mut result = tokio::time::timeout_at(deadline, self.inner.pool.quit())
            .await
            .map_err(crate::storage::backend::unavailable)
            .and_then(|result| result.map_err(scripts::error));
        for driver in drivers.iter_mut() {
            match tokio::time::timeout_at(deadline, &mut *driver).await {
                Ok(Ok(Ok(()))) => {}
                Ok(_) => result = Err(TaskStoreError::Unavailable),
                Err(_) => {
                    driver.abort();
                    let _ = driver.await;
                    result = Err(TaskStoreError::Unavailable);
                }
            }
        }
        drivers.clear();
        result
    }

    pub(super) async fn backend_health(&self) -> Result<(), TaskStoreError> {
        let client = self.inner.pool.next();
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
        Ok(())
    }
}
