use super::config::TusConfig;
use super::hooks::{TusCompletedUpload, TusCreateRequest, TusHooks};
use super::protocol::{generate_upload_id, is_valid_upload_id, now_unix_ms};
use super::router;
use super::session::{
    storage_retention, CacheTusSessionStore, TusSession, TusSessionLock, TusSessionStore,
};
use super::storage::{abort_storage, commit_empty, init_storage};
use super::TusError;
use crate::cache::Cache;
use crate::object_store::{ObjectPath, ObjectStoreClient};
use axum::http::HeaderMap;
use axum::Router;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) struct CreatedUpload {
    pub(crate) upload_id: String,
    pub(crate) offset: u64,
    pub(crate) expires_at_secs: Option<u64>,
}

pub(crate) struct UploadStatus {
    pub(crate) offset: u64,
    pub(crate) upload_length: u64,
    pub(crate) expires_at_secs: u64,
}

pub(crate) struct PatchOutcome {
    pub(crate) offset: u64,
    pub(crate) expires_at_secs: Option<u64>,
}

struct TusServiceInner {
    store: ObjectStoreClient,
    sessions: Arc<dyn TusSessionStore>,
    hooks: Arc<dyn TusHooks>,
    config: TusConfig,
}

/// 标准 TUS 1.0 断点续传服务：跨节点无状态、兼容 S3 (>= 5 MiB) 与 R2 (等长分片) 及本机目录后端。
#[derive(Clone)]
pub struct TusService {
    inner: Arc<TusServiceInner>,
}

impl std::fmt::Debug for TusService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TusService")
            .field("store", &self.inner.store)
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl TusService {
    /// 使用自定义 [`TusSessionStore`] 构造服务并校验配置。
    pub fn new(
        store: ObjectStoreClient,
        sessions: Arc<dyn TusSessionStore>,
        hooks: Arc<dyn TusHooks>,
        config: TusConfig,
    ) -> Result<Self, TusError> {
        config.validate()?;
        Ok(Self {
            inner: Arc::new(TusServiceInner {
                store,
                sessions,
                hooks,
                config,
            }),
        })
    }

    /// 使用基于 [`Cache`] 的默认会话与分布式锁存储构造服务。
    pub fn with_cache(
        store: ObjectStoreClient,
        cache: Cache,
        hooks: Arc<dyn TusHooks>,
        config: TusConfig,
    ) -> Result<Self, TusError> {
        Self::new(
            store,
            Arc::new(CacheTusSessionStore::new(cache)),
            hooks,
            config,
        )
    }

    /// 测试专用构造：允许小 `part_size`（>= 1 KiB）以便快速覆盖多分片与 R2 等长分片逻辑。
    #[cfg(test)]
    pub(crate) fn new_for_test(
        store: ObjectStoreClient,
        sessions: Arc<dyn TusSessionStore>,
        hooks: Arc<dyn TusHooks>,
        config: TusConfig,
    ) -> Result<Self, TusError> {
        config.validate_with_min_part(1024)?;
        Ok(Self {
            inner: Arc::new(TusServiceInner {
                store,
                sessions,
                hooks,
                config,
            }),
        })
    }

    pub fn config(&self) -> &TusConfig {
        &self.inner.config
    }

    pub fn store(&self) -> &ObjectStoreClient {
        &self.inner.store
    }

    pub(crate) fn sessions(&self) -> &Arc<dyn TusSessionStore> {
        &self.inner.sessions
    }

    pub(crate) fn hooks(&self) -> &Arc<dyn TusHooks> {
        &self.inner.hooks
    }

    /// 返回可直接挂载的 Axum 路由（如 `router.nest("/uploads", tus.router())`）。
    pub fn router(&self) -> Router {
        router::build(self.clone())
    }

    pub(crate) async fn create_upload(
        &self,
        upload_length: u64,
        metadata: BTreeMap<String, String>,
        headers: HeaderMap,
    ) -> Result<CreatedUpload, TusError> {
        let config = &self.inner.config;
        if upload_length > config.max_size {
            return Err(TusError::TooLarge {
                max_bytes: config.max_size,
            });
        }
        if self.inner.store.is_read_only() {
            return Err(TusError::ReadOnly);
        }
        let upload_id = generate_upload_id()?;
        let request = TusCreateRequest {
            upload_id: upload_id.clone(),
            upload_length,
            metadata: metadata.clone(),
            headers,
        };
        let target_path = self.inner.hooks.authorize_create(&request).await?;
        if target_path.as_ref().is_empty() {
            return Err(TusError::Rejected(
                "target object path must not be empty".to_owned(),
            ));
        }
        // TUS 客户端对 0 字节文件在创建收到 201 + Upload-Offset: 0 后不再发 PATCH，此处直接落盘并通知。
        if upload_length == 0 {
            let result = commit_empty(&self.inner.store, &target_path).await?;
            self.inner
                .hooks
                .on_complete(&TusCompletedUpload {
                    upload_id: upload_id.clone(),
                    path: target_path,
                    size: 0,
                    metadata,
                    e_tag: result.e_tag,
                    version: result.version,
                })
                .await?;
            return Ok(CreatedUpload {
                upload_id,
                offset: 0,
                expires_at_secs: None,
            });
        }

        let storage = init_storage(
            &self.inner.store,
            &config.staging_prefix,
            &upload_id,
            &target_path,
            upload_length,
            config.part_size,
        )
        .await?;
        let now_ms = now_unix_ms();
        let lifetime_ms = u64::try_from(config.session_lifetime.as_millis()).unwrap_or(u64::MAX);
        let session = TusSession {
            upload_id: upload_id.clone(),
            target_path: target_path.to_string(),
            upload_length,
            offset: 0,
            version: 0,
            metadata,
            created_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(lifetime_ms),
            storage: storage.clone(),
            snapshot: Vec::new(),
        };
        let retention = storage_retention(config.session_lifetime);
        match self.inner.sessions.create(&session, retention).await {
            Ok(true) => Ok(CreatedUpload {
                upload_id,
                offset: 0,
                expires_at_secs: Some(session.expires_at_secs()),
            }),
            Ok(false) => {
                let _ = abort_storage(
                    &self.inner.store,
                    &config.staging_prefix,
                    &target_path,
                    &storage,
                )
                .await;
                Err(TusError::SessionFailed("upload_id collision".to_owned()))
            }
            Err(error) => {
                let _ = abort_storage(
                    &self.inner.store,
                    &config.staging_prefix,
                    &target_path,
                    &storage,
                )
                .await;
                Err(error)
            }
        }
    }

    pub(crate) async fn head_upload(&self, upload_id: &str) -> Result<UploadStatus, TusError> {
        if !is_valid_upload_id(upload_id) {
            return Err(TusError::NotFound);
        }
        let session = self
            .inner
            .sessions
            .get(upload_id)
            .await?
            .ok_or(TusError::NotFound)?;
        if session.is_expired_at(now_unix_ms()) {
            return Err(TusError::NotFound);
        }
        Ok(UploadStatus {
            offset: session.offset,
            upload_length: session.upload_length,
            expires_at_secs: session.expires_at_secs(),
        })
    }

    pub(crate) async fn delete_upload(&self, upload_id: &str) -> Result<(), TusError> {
        if !is_valid_upload_id(upload_id) {
            return Err(TusError::NotFound);
        }
        let config = &self.inner.config;
        let lock = self
            .inner
            .sessions
            .lock(upload_id, config.lock_lease, config.lock_wait)
            .await?;
        let outcome = self.delete_locked(upload_id).await;
        release_lock(lock).await;
        outcome
    }

    async fn delete_locked(&self, upload_id: &str) -> Result<(), TusError> {
        let session = self
            .inner
            .sessions
            .get(upload_id)
            .await?
            .ok_or(TusError::NotFound)?;
        let target_path = ObjectPath::parse(&session.target_path).map_err(|error| {
            TusError::SessionFailed(format!("stored target_path is invalid: {error}"))
        })?;
        abort_storage(
            &self.inner.store,
            &self.inner.config.staging_prefix,
            &target_path,
            &session.storage,
        )
        .await?;
        self.inner.sessions.delete(upload_id).await?;
        Ok(())
    }
}

pub(crate) async fn release_lock(lock: Box<dyn TusSessionLock>) {
    if let Err(error) = lock.release().await {
        tracing::warn!(error = %error, "object_store: failed to release tus session lock");
    }
}
