use super::super::connection_rules;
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

/// 控制面最多占连接池的一半（至少 1 条，池大于 1 时始终留出至少 1 条给续租、领取与结算）。
pub(super) fn control_reads(max_connections: u32) -> usize {
    let reserved = (max_connections / 2).max(1);
    max_connections.saturating_sub(reserved).max(1) as usize
}

impl SqlTaskStoreConfig {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let url = self.url.expose_secret();
        connection_rules::validate(
            url,
            &self.namespace,
            self.max_connections,
            self.startup_timeout,
            self.connect_timeout,
        )?;
        match url.split_once(':').map(|(scheme, _)| scheme) {
            Some("sqlite") if cfg!(feature = "storage-sqlite") => {}
            Some("postgres" | "postgresql") if cfg!(feature = "storage-postgres") => {}
            Some("mysql") if cfg!(feature = "storage-mysql") => {}
            _ => return Err(TaskStoreError::UnsupportedBackend),
        }
        // 驱动在连接时做同样的解析，失败的错误文本带整条连接串（含密码），必须在这里先拒绝。
        url::Url::parse(url)
            .map(drop)
            .map_err(|_| TaskStoreError::InvalidConfig(connection_rules::URL_SYNTAX_RULE))
    }
}

impl SqlTaskStore {
    pub async fn connect(config: &SqlTaskStoreConfig) -> Result<Self, TaskStoreError> {
        Self::connect_tuned(config, |_| {}).await
    }

    async fn connect_tuned(
        config: &SqlTaskStoreConfig,
        tune: impl FnOnce(&mut ConnectOptions),
    ) -> Result<Self, TaskStoreError> {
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
        let mysql = config.url.expose_secret().starts_with("mysql:");
        if sqlite {
            super::driver::sqlite::connect_options(&mut options);
        } else if mysql {
            super::driver::mysql::connect_options(&mut options, config.connect_timeout);
        } else {
            super::driver::pgsql::connect_options(&mut options, config.connect_timeout);
        }
        tune(&mut options);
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
        let mut store = tokio::time::timeout_at(
            deadline,
            Self::new(database, &config.namespace, config.actor_id),
        )
        .await
        .map_err(crate::storage::backend::unavailable)??;
        store.sessions_limited = !sqlite;
        store.begin_limit = (!sqlite).then_some(config.connect_timeout);
        store.control_gate = Some(std::sync::Arc::new(tokio::sync::Semaphore::new(
            control_reads(config.max_connections),
        )));
        store.gate_background = config.max_connections > 1;
        store.admission_gate = (config.max_connections > 1).then(|| {
            std::sync::Arc::new(tokio::sync::Semaphore::new(
                config.max_connections as usize - 1,
            ))
        });
        let initialized = tokio::time::timeout_at(deadline, async {
            if super::driver::sqlite::is_memory(config.url.expose_secret()) {
                let keepalive = super::driver::sqlite::hold(&store.database).await?;
                store.keepalive = Some(std::sync::Arc::new(std::sync::Mutex::new(Some(keepalive))));
            }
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
        if let Some(keepalive) = &self.keepalive {
            keepalive
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
        }
        self.database
            .close_by_ref()
            .await
            .map_err(crate::storage::backend::unavailable)
    }
}

#[cfg(all(test, feature = "storage-sqlite"))]
mod tests {
    use super::*;
    use crate::storage::{TaskLease, TaskStore};
    use crate::TaskId;
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    #[test]
    fn control_reads_always_leave_a_connection_for_lease_writes() {
        assert_eq!(control_reads(4), 2);
        assert_eq!(control_reads(2), 1);
        assert_eq!(control_reads(1), 1);
        assert!((2..64).all(|max| control_reads(max) < max as usize));
    }

    /// 控制面读取占满闸门时排队等待，续租仍然直接执行。
    #[tokio::test]
    async fn saturated_control_reads_do_not_block_lease_writes() {
        let directory = tempfile::tempdir().unwrap();
        let config = SqlTaskStoreConfig {
            url: format!(
                "sqlite://{}?mode=rwc",
                directory.path().join("tasks.sqlite").display()
            )
            .into(),
            ..SqlTaskStoreConfig::default()
        };
        let store = SqlTaskStore::connect(&config).await.unwrap();
        let limit = control_reads(config.max_connections);
        let held = store
            .control_gate
            .clone()
            .unwrap()
            .acquire_many_owned(limit as u32)
            .await
            .unwrap();
        let id = TaskId::from_bytes([7; 16]);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), store.inspect(id))
                .await
                .is_err()
        );
        let lease = TaskLease {
            id,
            incarnation: [1; 16],
            owner: [2; 16],
            generation: 1,
        };
        assert_eq!(store.renew(lease, Duration::from_secs(1)).await, Ok(false));
        drop(held);
        assert!(store.inspect(id).await.unwrap().is_none());
        store.close().await.unwrap();
    }

    /// 后台读占满连接池的全部请求时，只有闸门许可数的读拿到连接，续租在 `control_deadline` 内返回。
    #[tokio::test]
    async fn saturated_background_reads_do_not_block_lease_writes() {
        let directory = tempfile::tempdir().unwrap();
        let config = SqlTaskStoreConfig {
            url: format!(
                "sqlite://{}?mode=rwc",
                directory.path().join("tasks.sqlite").display()
            )
            .into(),
            ..SqlTaskStoreConfig::default()
        };
        let store = SqlTaskStore::connect(&config).await.unwrap();
        let (ready, mut opened) = tokio::sync::mpsc::unbounded_channel();
        let release = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
        let readers: Vec<_> = (0..config.max_connections)
            .map(|_| {
                let (store, ready, release) = (store.clone(), ready.clone(), release.clone());
                tokio::spawn(async move {
                    let transaction = store.begin_read().await.unwrap();
                    ready.send(()).unwrap();
                    assert!(release.acquire().await.is_err());
                    transaction.rollback().await.unwrap();
                })
            })
            .collect();
        for _ in 0..control_reads(config.max_connections) {
            opened.recv().await.unwrap();
        }
        let id = TaskId::from_bytes([8; 16]);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), store.observe_lease(lease(id)))
                .await
                .is_err()
        );
        let control_deadline = Duration::from_secs(1);
        let renewed =
            tokio::time::timeout(control_deadline, store.renew(lease(id), control_deadline));
        assert_eq!(renewed.await, Ok(Ok(false)));
        release.close();
        for reader in readers {
            reader.await.unwrap();
        }
        store.close().await.unwrap();
    }

    fn lease(id: TaskId) -> TaskLease {
        TaskLease {
            id,
            incarnation: [1; 16],
            owner: [2; 16],
            generation: 1,
        }
    }

    /// 取消在闸门排队时到期就没有执行：返回确定未写入的 `Overloaded`，记录保持未终态。
    #[tokio::test]
    async fn a_cancel_that_expires_in_the_control_queue_is_not_applied() {
        let config = SqlTaskStoreConfig {
            url: "sqlite::memory:".to_owned().into(),
            ..SqlTaskStoreConfig::default()
        };
        let store = SqlTaskStore::connect(&config).await.unwrap();
        let input = bytes::Bytes::from_static(b"queued-cancel");
        let admission = crate::storage::TaskAdmission {
            id: TaskId::from_bytes([9; 16]),
            task_type: crate::storage::StoredTaskType {
                kind: 100,
                identity: "control_gate_test".into(),
                version: 1,
            },
            fingerprint: *blake3::hash(&input).as_bytes(),
            input,
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            actor: kxed_core::audit::Actor::system(),
        };
        let id = store.admit(admission).await.unwrap();
        let limit = control_reads(config.max_connections) as u32;
        let held = store
            .control_gate
            .clone()
            .unwrap()
            .acquire_many_owned(limit)
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(50);
        let actor = kxed_core::audit::Actor::system();
        let cancel = store.cancel_within(
            id,
            bytes::Bytes::new(),
            Duration::from_secs(1),
            actor,
            deadline,
        );
        assert_eq!(cancel.await, Err(TaskStoreError::Overloaded));
        drop(held);
        assert!(!store
            .inspect(id)
            .await
            .unwrap()
            .unwrap()
            .status
            .is_terminal());
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn memory_database_outlives_every_pooled_connection() {
        let config = SqlTaskStoreConfig {
            url: "sqlite::memory:".to_owned().into(),
            ..SqlTaskStoreConfig::default()
        };
        let store = SqlTaskStore::connect_tuned(&config, |options| {
            options
                .idle_timeout(Duration::from_secs(1))
                .max_lifetime(Duration::from_secs(1));
        })
        .await
        .expect("connect");
        tokio::time::sleep(Duration::from_secs(3)).await;
        let count =
            Statement::from_string(DbBackend::Sqlite, "SELECT COUNT(*) FROM kxed_task_records");
        store
            .database
            .query_one_raw(count)
            .await
            .expect("task table survives pool recycling");
        store.close().await.expect("close store");
    }
}
