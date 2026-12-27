use async_trait::async_trait;
use bytes::Bytes;
use object_store::path::Path;
use object_store::{GetOptions, ObjectMeta};
use std::time::Instant;

use super::{ObjectStoreClient, ObjectStoreError};
use crate::object_store::events::ObjectStoreOperation;

/// 原生支持按指定 `version_id` 原子删除对象版本的后端能力。
///
/// 实现必须直接向底层存储发出带版本号的删除请求，不得退化为「先查后删」普通路径删除。
#[async_trait]
pub trait VersionedDeleter: Send + Sync + std::fmt::Debug {
    async fn delete_version(&self, location: &Path, version_id: &str) -> object_store::Result<()>;
}

fn version_unsupported(message: impl Into<String>) -> ObjectStoreError {
    ObjectStoreError::Store(object_store::Error::NotSupported {
        source: message.into().into(),
    })
}

fn verify_returned_version(
    path: &Path,
    requested: &str,
    returned: Option<&str>,
) -> Result<(), ObjectStoreError> {
    match returned {
        Some(actual) if actual == requested => Ok(()),
        Some(actual) => Err(version_unsupported(format!(
            "object store returned version {actual:?} instead of requested {requested:?} for {path}"
        ))),
        None => Err(version_unsupported(format!(
            "object store did not confirm version {requested:?} for {path}"
        ))),
    }
}

impl ObjectStoreClient {
    fn ensure_versioned_read_supported(&self, version_id: &str) -> Result<(), ObjectStoreError> {
        if version_id.is_empty() {
            return Err(version_unsupported("version_id must not be empty"));
        }
        if self.process_local {
            return Err(version_unsupported(format!(
                "object store backend {:?} does not support versioned reads",
                self.backend
            )));
        }
        Ok(())
    }

    /// 按显式 `version_id` 读取对象元信息；后端不支持版本、未确认版本号或版本不存在时返回错误，绝不退回当前对象。
    pub async fn head_version(
        &self,
        path: &Path,
        version_id: &str,
    ) -> Result<ObjectMeta, ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            self.ensure_versioned_read_supported(version_id)?;
            let options = GetOptions {
                head: true,
                version: Some(version_id.to_owned()),
                ..Default::default()
            };
            let result = self.bounded(self.store.get_opts(path, options)).await?;
            verify_returned_version(path, version_id, result.meta.version.as_deref())?;
            Ok(result.meta)
        }
        .await;
        let bytes = outcome.as_ref().ok().map(|meta| meta.size);
        self.observe_read(
            "head_version",
            Some(path),
            bytes,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 按显式 `version_id` 读取对象完整字节；后端不支持版本、未确认版本号或版本不存在时返回错误，绝不返回当前对象字节。
    pub async fn get_version(
        &self,
        path: &Path,
        version_id: &str,
    ) -> Result<Bytes, ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            self.ensure_versioned_read_supported(version_id)?;
            let options = GetOptions {
                version: Some(version_id.to_owned()),
                ..Default::default()
            };
            let result = self.bounded(self.store.get_opts(path, options)).await?;
            verify_returned_version(path, version_id, result.meta.version.as_deref())?;
            self.bounded(result.bytes()).await
        }
        .await;
        let bytes = outcome.as_ref().ok().map(|data| data.len() as u64);
        self.observe_read(
            "get_version",
            Some(path),
            bytes,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 按显式 `version_id` 原生删除指定版本对象；未挂接原生版本删除能力时明确报 `NotSupported`，绝不「先查后删」或移除当前对象。
    pub async fn delete_version(
        &self,
        path: &Path,
        version_id: &str,
    ) -> Result<(), ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            if self.read_only {
                return Err(ObjectStoreError::ReadOnly);
            }
            if version_id.is_empty() {
                return Err(version_unsupported("version_id must not be empty"));
            }
            let deleter = self.version_deleter.as_ref().ok_or_else(|| {
                version_unsupported(format!(
                    "object store backend {:?} does not support native versioned delete",
                    self.backend
                ))
            })?;
            self.bounded(deleter.delete_version(path, version_id)).await
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Delete,
            path,
            None,
            None,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }
}
