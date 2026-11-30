use super::{ObjectStoreClient, ObjectStoreError};
use object_store::path::Path;
use object_store::signer::{Method, SignedUrlOptions, Url};
use std::time::Duration;

impl ObjectStoreClient {
    /// 限时 URL：持有者在 `expires_in` 内直接向存储发 `method` 请求，不经过本进程，也不受 `timeout` 约束。
    /// 只读 disk 的签名器只签 `GET` 与 `HEAD`，其余方法返回 [`ObjectStoreError::ReadOnly`]。
    pub async fn signed_url(
        &self,
        method: Method,
        path: &Path,
        expires_in: Duration,
    ) -> Result<Url, ObjectStoreError> {
        let signer = self.signer.as_ref().ok_or(ObjectStoreError::Unsigned)?;
        self.bounded(signer.signed_url(method, path, expires_in))
            .await
    }

    /// 带额外签名头与查询参数的限时 URL，适合直传 `PUT` 绑定 `Content-Type`、`Content-Length`、`Content-MD5` 或分片参数。
    /// 只读 disk 同样只允许 `GET` 与 `HEAD`，其余方法返回 [`ObjectStoreError::ReadOnly`]。
    pub async fn signed_url_opts(
        &self,
        method: Method,
        path: &Path,
        expires_in: Duration,
        options: &SignedUrlOptions,
    ) -> Result<Url, ObjectStoreError> {
        let signer = self.signer.as_ref().ok_or(ObjectStoreError::Unsigned)?;
        self.bounded(signer.signed_url_opts(method, path, expires_in, options))
            .await
    }
}
