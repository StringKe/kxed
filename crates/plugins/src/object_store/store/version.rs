use bytes::Bytes;
use object_store::path::Path;
use object_store::{GetOptions, ObjectMeta};

use super::{ObjectStoreClient, ObjectStoreError};

impl ObjectStoreClient {
    /// 按显式 `version_id` 读取对象元信息；后端不支持版本或版本不存在时返回错误。
    pub async fn head_version(
        &self,
        path: &Path,
        version_id: &str,
    ) -> Result<ObjectMeta, ObjectStoreError> {
        let options = GetOptions {
            head: true,
            version: Some(version_id.to_owned()),
            ..Default::default()
        };
        let result = self.bounded(self.store.get_opts(path, options)).await?;
        Ok(result.meta)
    }

    /// 按显式 `version_id` 读取对象完整字节；后端不支持版本或版本不存在时返回错误。
    pub async fn get_version(
        &self,
        path: &Path,
        version_id: &str,
    ) -> Result<Bytes, ObjectStoreError> {
        let options = GetOptions {
            version: Some(version_id.to_owned()),
            ..Default::default()
        };
        let result = self.bounded(self.store.get_opts(path, options)).await?;
        self.bounded(result.bytes()).await
    }

    /// 按 `version_id` 校验并删除匹配版本对象：若当前对象版本与 `version_id` 不符则拒绝误删并返回 `NotFound`。
    pub async fn delete_version(
        &self,
        path: &Path,
        version_id: &str,
    ) -> Result<(), ObjectStoreError> {
        if self.read_only {
            return Err(ObjectStoreError::ReadOnly);
        }
        let meta = self.head(path).await?;
        if let Some(current) = meta.version.as_deref() {
            if current != version_id {
                return Err(ObjectStoreError::Store(object_store::Error::NotFound {
                    path: path.to_string(),
                    source: format!("version mismatch: expected {version_id}, found {current}")
                        .into(),
                }));
            }
        }
        self.delete(path).await
    }
}
