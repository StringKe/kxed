//! 具名 disk 的两层包装：`prefix` 把全部 key 放到一个前缀之下，`read_only` 让底层存储拒绝一切写入、签名器只签 `GET` 与 `HEAD`，经 [`ObjectStoreClient::store`] 与 [`ObjectStoreClient::signer`] 直接取底层对象同样被拒。

use super::ObjectStoreClient;
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use object_store::path::Path;
use object_store::prefix::PrefixStore;
use object_store::signer::{Method, SignedUrlOptions, Signer, Url};
use object_store::{
    CopyOptions, GetOptions, GetResult, ListResult, MultipartUpload, ObjectMeta, ObjectStore,
    PutMultipartOptions, PutOptions, PutPayload, PutResult, RenameOptions, Result,
};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

impl ObjectStoreClient {
    /// 本机目录的前缀在打开目录时已并进 `root`（列举直接遍历目录），这里只给其余后端套前缀。
    pub(crate) fn scoped(mut self, prefix: &Path, read_only: bool) -> Self {
        if !prefix.as_ref().is_empty() && self.local_root.is_none() {
            self.store = Arc::new(PrefixStore::new(self.store, prefix.clone()));
            self.signer = self.signer.map(|inner| {
                let prefix = prefix.clone();
                Arc::new(PrefixedSigner { inner, prefix }) as Arc<dyn Signer>
            });
        }
        if read_only {
            self.store = Arc::new(ReadOnlyStore(self.store));
            self.signer = self
                .signer
                .map(|inner| Arc::new(ReadOnlySigner(inner)) as Arc<dyn Signer>);
        }
        self
    }
}

/// 只读 disk 拒绝写入时放进 `PermissionDenied` 的来源，`bounded` 据此报 `ObjectStoreError::ReadOnly`。
#[derive(Debug, thiserror::Error)]
#[error("this object store disk is read-only")]
struct Refused;

fn refused(path: &Path) -> object_store::Error {
    object_store::Error::PermissionDenied {
        path: path.to_string(),
        source: Box::new(Refused),
    }
}

pub(super) fn is_refused(error: &object_store::Error) -> bool {
    matches!(error, object_store::Error::PermissionDenied { source, .. } if source.is::<Refused>())
}

#[derive(Debug)]
struct ReadOnlyStore(Arc<dyn ObjectStore>);

impl std::fmt::Display for ReadOnlyStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ReadOnly({})", self.0)
    }
}

#[async_trait]
impl ObjectStore for ReadOnlyStore {
    async fn put_opts(&self, location: &Path, _: PutPayload, _: PutOptions) -> Result<PutResult> {
        Err(refused(location))
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        _: PutMultipartOptions,
    ) -> Result<Box<dyn MultipartUpload>> {
        Err(refused(location))
    }

    async fn get_opts(&self, location: &Path, options: GetOptions) -> Result<GetResult> {
        self.0.get_opts(location, options).await
    }

    async fn get_ranges(&self, location: &Path, ranges: &[Range<u64>]) -> Result<Vec<Bytes>> {
        self.0.get_ranges(location, ranges).await
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        locations
            .map(|location| location.and_then(|path| Err(refused(&path))))
            .boxed()
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, Result<ObjectMeta>> {
        self.0.list(prefix)
    }

    fn list_with_offset(
        &self,
        prefix: Option<&Path>,
        offset: &Path,
    ) -> BoxStream<'static, Result<ObjectMeta>> {
        self.0.list_with_offset(prefix, offset)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> Result<ListResult> {
        self.0.list_with_delimiter(prefix).await
    }

    async fn copy_opts(&self, _: &Path, to: &Path, _: CopyOptions) -> Result<()> {
        Err(refused(to))
    }

    async fn rename_opts(&self, from: &Path, _: &Path, _: RenameOptions) -> Result<()> {
        Err(refused(from))
    }
}

/// 签名的 key 要与 `PrefixStore` 实际写入的 key 一致，否则签出的 URL 指向前缀之外。
#[derive(Debug)]
struct PrefixedSigner {
    inner: Arc<dyn Signer>,
    prefix: Path,
}

#[async_trait]
impl Signer for PrefixedSigner {
    async fn signed_url(&self, method: Method, path: &Path, expires_in: Duration) -> Result<Url> {
        let full: Path = self.prefix.parts().chain(path.parts()).collect();
        self.inner.signed_url(method, &full, expires_in).await
    }

    async fn signed_url_opts(
        &self,
        method: Method,
        path: &Path,
        expires_in: Duration,
        options: &SignedUrlOptions,
    ) -> Result<Url> {
        let full: Path = self.prefix.parts().chain(path.parts()).collect();
        self.inner
            .signed_url_opts(method, &full, expires_in, options)
            .await
    }
}

/// 只读 disk 的签名 URL 同样不能写：持有者直连存储，不经过 [`ReadOnlyStore`]。
#[derive(Debug)]
struct ReadOnlySigner(Arc<dyn Signer>);

fn readable(method: &Method, path: &Path) -> Result<()> {
    match *method {
        Method::GET | Method::HEAD => Ok(()),
        _ => Err(refused(path)),
    }
}

#[async_trait]
impl Signer for ReadOnlySigner {
    async fn signed_url(&self, method: Method, path: &Path, expires_in: Duration) -> Result<Url> {
        readable(&method, path)?;
        self.0.signed_url(method, path, expires_in).await
    }

    async fn signed_url_opts(
        &self,
        method: Method,
        path: &Path,
        expires_in: Duration,
        options: &SignedUrlOptions,
    ) -> Result<Url> {
        readable(&method, path)?;
        self.0
            .signed_url_opts(method, path, expires_in, options)
            .await
    }
}

#[cfg(all(test, feature = "object-store-s3"))]
mod tests {
    use crate::object_store::{ObjectStoreClient, ObjectStoreError, S3Config};
    use kxed_core::ConfigSection;
    use object_store::path::Path;
    use object_store::signer::Method;
    use std::time::Duration;

    /// 签名在本地完成，不连端点：只读 disk 的签名器本身也拒绝写入方法，经 `signer()` 直接签同样被拒。
    #[tokio::test]
    async fn a_read_only_disk_signs_reads_but_not_writes() {
        let mut settings: S3Config = serde_json::from_value(S3Config::defaults()).unwrap();
        settings.bucket = "media".to_owned();
        settings.access_key_id = "AKIAEXAMPLE".into();
        settings.secret_access_key = "secret".into();
        let disk = ObjectStoreClient::s3(&settings)
            .unwrap()
            .scoped(&Path::from("archive"), true);
        let key = Path::from("2026/report.csv");
        let ttl = Duration::from_secs(60);
        let url = disk.signed_url(Method::GET, &key, ttl).await.unwrap();
        assert!(url.path().ends_with("/archive/2026/report.csv"), "{url}");
        disk.signed_url(Method::HEAD, &key, ttl).await.unwrap();
        for method in [Method::PUT, Method::POST, Method::DELETE] {
            let error = disk
                .signed_url(method.clone(), &key, ttl)
                .await
                .unwrap_err();
            assert!(
                matches!(error, ObjectStoreError::ReadOnly),
                "{method}: {error:?}"
            );
            let signer = disk.signer().expect("the S3 disk keeps a signer");
            assert!(signer.signed_url(method, &key, ttl).await.is_err());
        }
    }
}
