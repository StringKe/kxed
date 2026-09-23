use super::{SqlTaskStore, TaskStoreError};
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
}

impl Default for SqlTaskStoreConfig {
    fn default() -> Self {
        Self {
            url: "sqlite://kxed-tasks.sqlite?mode=rwc".to_owned().into(),
            namespace: "kxed".to_owned(),
            max_connections: 4,
            startup_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(5),
        }
    }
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
            Some("sqlite") if cfg!(feature = "storage-sqlite") => Ok(()),
            Some("postgres" | "postgresql") if cfg!(feature = "storage-postgres") => Ok(()),
            Some("mysql") if cfg!(feature = "storage-mysql") => Ok(()),
            _ => Err(TaskStoreError::UnsupportedBackend),
        }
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
        #[cfg(feature = "storage-sqlite")]
        options.map_sqlx_sqlite_opts(|options| {
            options
                .journal_mode(sea_orm::sqlx::sqlite::SqliteJournalMode::Wal)
                .synchronous(sea_orm::sqlx::sqlite::SqliteSynchronous::Full)
        });
        let sqlite = config.url.expose_secret().starts_with("sqlite:");
        let database = tokio::time::timeout_at(deadline, async {
            loop {
                match Database::connect(options.clone()).await {
                    Ok(database) => return Ok(database),
                    Err(error) if sqlite && sqlite_busy(&error) => {
                        // 首次切换 WAL 的锁升级可能直接返回 BUSY，不经过 SQLite busy handler。
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(_) => return Err(TaskStoreError::Unavailable),
                }
            }
        })
        .await
        .map_err(|_| TaskStoreError::Unavailable)??;
        let store = Self::new(database, &config.namespace)?;
        let initialized = tokio::time::timeout_at(deadline, async {
            Self::migrate(&store.database).await?;
            store.check_health().await
        })
        .await
        .unwrap_or(Err(TaskStoreError::Unavailable));
        if let Err(error) = initialized {
            tokio::time::timeout(config.connect_timeout, store.close())
                .await
                .map_err(|_| TaskStoreError::Unavailable)??;
            return Err(error);
        }
        Ok(store)
    }

    pub async fn close(&self) -> Result<(), TaskStoreError> {
        self.database
            .close_by_ref()
            .await
            .map_err(|_| TaskStoreError::Unavailable)
    }
}

fn sqlite_busy(error: &sea_orm::DbErr) -> bool {
    match error {
        sea_orm::DbErr::Conn(sea_orm::RuntimeErr::SqlxError(error)) => error
            .as_database_error()
            .and_then(|error| error.code())
            .and_then(|code| code.parse::<u32>().ok())
            .is_some_and(|code| matches!(code & 0xff, 5 | 6)),
        _ => false,
    }
}
