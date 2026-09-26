use super::{SqlTaskStore, TaskStoreError};
use kxed_core::audit::ActorIdKind;
use kxed_core::{ExposeSecret, SecretString};
use sea_orm::{ConnectOptions, Database};
use std::time::Duration;

#[derive(Clone, serde::Deserialize)]
pub struct SqlTaskStoreConfig {
    pub url: SecretString,
    pub namespace: String,
    pub max_connections: u32,
    #[serde(with = "humantime_serde")]
    pub startup_timeout: Duration,
    #[serde(with = "humantime_serde")]
    pub connect_timeout: Duration,
    /// 来自全应用的 `[audit]` 配置，不属于 `tasks.storage`；TaskPlugin 在连接前覆盖。
    #[serde(skip, default = "bigint")]
    pub actor_id: ActorIdKind,
}

impl Default for SqlTaskStoreConfig {
    fn default() -> Self {
        Self {
            url: "sqlite://kxed-tasks.sqlite?mode=rwc".to_owned().into(),
            namespace: "kxed".to_owned(),
            max_connections: 4,
            startup_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(5),
            actor_id: bigint(),
        }
    }
}

fn bigint() -> ActorIdKind {
    ActorIdKind::BigInt
}

impl SqlTaskStoreConfig {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let url = self.url.expose_secret();
        if url.is_empty()
            || url.len() > 8192
            || url.trim() != url
            || url.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
            || !valid_namespace(&self.namespace)
            || !(1..=256).contains(&self.max_connections)
            || [self.startup_timeout, self.connect_timeout]
                .iter()
                .any(|duration| duration.is_zero() || *duration > Duration::from_secs(300))
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        match url.split_once(':').map(|(scheme, _)| scheme) {
            Some("sqlite") if cfg!(feature = "storage-sqlite") => {}
            Some("postgres" | "postgresql") if cfg!(feature = "storage-postgres") => {}
            Some("mysql") if cfg!(feature = "storage-mysql") => {}
            _ => return Err(TaskStoreError::UnsupportedBackend),
        }
        // 驱动在连接时做同样的解析，失败的错误文本带整条连接串（含密码），必须在这里先拒绝。
        url::Url::parse(url)
            .map(drop)
            .map_err(|_| TaskStoreError::InvalidRecord)
    }
}

pub(super) fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= 128
        && namespace
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

impl SqlTaskStore {
    pub async fn connect(config: &SqlTaskStoreConfig) -> Result<Self, TaskStoreError> {
        config.validate()?;
        let deadline = tokio::time::Instant::now() + config.startup_timeout;
        let mut options = ConnectOptions::new(config.url.expose_secret().to_owned());
        options
            .max_connections(config.max_connections)
            .min_connections(1)
            .connect_timeout(config.connect_timeout)
            .acquire_timeout(config.connect_timeout)
            .sqlx_logging(false);
        let sqlite = config.url.expose_secret().starts_with("sqlite:");
        if sqlite {
            super::driver::sqlite::connect_options(&mut options);
        }
        let database = tokio::time::timeout_at(deadline, async {
            loop {
                match Database::connect(options.clone()).await {
                    Ok(database) => return Ok(database),
                    Err(error) if sqlite && super::driver::sqlite::busy(&error) => {
                        // 首次切换 WAL 的锁升级可能直接返回 BUSY，不经过 SQLite busy handler。
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(error) => return Err(crate::storage::backend::unavailable(error)),
                }
            }
        })
        .await
        .map_err(crate::storage::backend::unavailable)??;
        let store = Self::new(database, &config.namespace, config.actor_id)?;
        let initialized = tokio::time::timeout_at(deadline, async {
            Self::migrate(&store.database, config.actor_id).await?;
            store.check_health().await
        })
        .await
        .unwrap_or_else(|elapsed| Err(crate::storage::backend::unavailable(elapsed)));
        if let Err(error) = initialized {
            tokio::time::timeout(config.connect_timeout, store.close())
                .await
                .map_err(crate::storage::backend::unavailable)??;
            return Err(error);
        }
        Ok(store)
    }

    pub async fn close(&self) -> Result<(), TaskStoreError> {
        self.database
            .close_by_ref()
            .await
            .map_err(crate::storage::backend::unavailable)
    }
}
