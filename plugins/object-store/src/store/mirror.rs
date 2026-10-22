//! 具名 disk 的镜像：写入先落主存储，成功后再同步写到 `mirror_to` 指向的 disk；读只走主存储。
//! 主存储失败时直接返回，不碰镜像；主存储成功而镜像失败时不回滚主存储，按 [`ObjectStoreMirrorPolicy`] 处理。

use super::{ObjectStoreClient, ObjectStoreError};
use bytes::Bytes;
use object_store::path::Path;
use serde::Deserialize;

/// 镜像写失败时的处理，对应 `object_store.disks.<name>.mirror_policy`。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ObjectStoreMirrorPolicy {
    /// 返回 [`ObjectStoreError::Mirror`]（500 `object_store_mirror_failed`），主存储已写入。
    #[default]
    Fail,
    /// 只写一条 warn，调用方得到成功；镜像缺这次写入，不会自动补齐。
    Warn,
}

#[derive(Clone, Debug)]
pub(crate) struct Mirror {
    disk: String,
    target: ObjectStoreClient,
    policy: ObjectStoreMirrorPolicy,
}

/// 小于等于这个字节数的对象整个读进内存再 `put`，空对象与单片对象不走分片上传。
const WHOLE_OBJECT: u64 = 8 * 1024 * 1024;

impl ObjectStoreClient {
    /// `target` 必须没有自己的镜像，镜像不串联。
    #[must_use]
    pub(crate) fn with_mirror(
        mut self,
        disk: &str,
        target: ObjectStoreClient,
        policy: ObjectStoreMirrorPolicy,
    ) -> Self {
        self.mirror = Some(std::sync::Arc::new(Mirror {
            disk: disk.to_owned(),
            target,
            policy,
        }));
        self
    }

    pub(super) async fn mirror_put(
        &self,
        path: &Path,
        payload: object_store::PutPayload,
    ) -> Result<(), ObjectStoreError> {
        let Some(mirror) = &self.mirror else {
            return Ok(());
        };
        let outcome = Box::pin(mirror.target.put(path, payload)).await.map(drop);
        self.settle(outcome)
    }

    pub(super) async fn mirror_delete(&self, path: &Path) -> Result<(), ObjectStoreError> {
        let Some(mirror) = &self.mirror else {
            return Ok(());
        };
        let outcome = mirror_delete(&mirror.target, path).await;
        self.settle(outcome)
    }

    /// 把主存储里 `path` 的当前内容复制到镜像；`copy` 与分片上传 `finish` 之后都用它，镜像不必有源 key。
    pub(super) async fn mirror_object(&self, path: &Path) -> Result<(), ObjectStoreError> {
        let Some(mirror) = &self.mirror else {
            return Ok(());
        };
        let outcome = Box::pin(self.replicate(&mirror.target, path)).await;
        self.settle(outcome)
    }

    /// 主存储改名后，镜像里写入新 key 并删除旧 key。
    pub(super) async fn mirror_rename(
        &self,
        from: &Path,
        to: &Path,
    ) -> Result<(), ObjectStoreError> {
        let Some(mirror) = &self.mirror else {
            return Ok(());
        };
        let outcome = async {
            Box::pin(self.replicate(&mirror.target, to)).await?;
            mirror_delete(&mirror.target, from).await
        }
        .await;
        self.settle(outcome)
    }

    fn settle(&self, outcome: Result<(), ObjectStoreError>) -> Result<(), ObjectStoreError> {
        let (Some(mirror), Err(error)) = (&self.mirror, outcome) else {
            return Ok(());
        };
        metrics::counter!("kxed_object_store_mirror_failure_total", "disk" => mirror.disk.clone())
            .increment(1);
        match mirror.policy {
            ObjectStoreMirrorPolicy::Fail => Err(ObjectStoreError::Mirror {
                disk: mirror.disk.clone(),
                source: Box::new(error),
            }),
            ObjectStoreMirrorPolicy::Warn => {
                tracing::warn!(disk = %mirror.disk, error = %error, "object_store: mirror write failed, the primary store was written");
                Ok(())
            }
        }
    }

    async fn replicate(
        &self,
        target: &ObjectStoreClient,
        path: &Path,
    ) -> Result<(), ObjectStoreError> {
        let size = self.head(path).await?.size;
        if size <= WHOLE_OBJECT {
            let bytes: Bytes = self.get(path).await?;
            return target.put(path, bytes).await.map(drop);
        }
        let mut reader = self.reader(path).await?;
        let mut writer = target.writer_bounded(path, size).await?;
        loop {
            let step = match reader.next_chunk().await {
                Ok(Some(chunk)) => writer.write(chunk).await,
                Ok(None) => break,
                Err(error) => Err(error),
            };
            if let Err(error) = step {
                if let Err(abort) = writer.abort().await {
                    tracing::warn!(error = %abort, "object_store: aborting the mirror upload failed");
                }
                return Err(error);
            }
        }
        writer.finish().await.map(drop)
    }
}

/// 镜像里已经没有这个对象时按已删除处理。
async fn mirror_delete(target: &ObjectStoreClient, path: &Path) -> Result<(), ObjectStoreError> {
    match Box::pin(target.delete(path)).await {
        Err(error) if error.is_not_found() => Ok(()),
        other => other,
    }
}
