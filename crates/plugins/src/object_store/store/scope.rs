//! 具名 disk 的两层包装：`prefix` 把全部 key 放到一个前缀之下，`read_only` 让底层存储拒绝一切写入、分片操作与写方法签名，经 [`ObjectStoreClient::store`]、[`ObjectStoreClient::signer`] 与 [`ObjectStoreClient::multipart_store`] 直接取底层对象同样被拒。

use super::{ObjectStoreClient, VersionedDeleter};
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use object_store::multipart::{MultipartStore, PartId};
use object_store::path::Path;
use object_store::prefix::PrefixStore;
use object_store::signer::{Method, SignedUrlOptions, Signer, Url};
use object_store::{
    CopyOptions, GetOptions, GetResult, ListResult, MultipartId, MultipartUpload, ObjectMeta,
    ObjectStore, PutMultipartOptions, PutOptions, PutPayload, PutResult, RenameOptions, Result,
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
            self.multipart = self.multipart.map(|inner| {
                let prefix = prefix.clone();
                Arc::new(PrefixedMultipartStore { inner, prefix }) as Arc<dyn MultipartStore>
            });
            self.version_deleter = self.version_deleter.map(|inner| {
                let prefix = prefix.clone();
                Arc::new(PrefixedVersionedDeleter { inner, prefix }) as Arc<dyn VersionedDeleter>
            });
        }
        if read_only {
            self.read_only = true;
            self.store = Arc::new(ReadOnlyStore(self.store));
            self.signer = self
                .signer
                .map(|inner| Arc::new(ReadOnlySigner(inner)) as Arc<dyn Signer>);
            self.multipart = self
                .multipart
                .map(|_| Arc::new(ReadOnlyMultipartStore) as Arc<dyn MultipartStore>);
            self.version_deleter = self
                .version_deleter
                .map(|_| Arc::new(ReadOnlyVersionedDeleter) as Arc<dyn VersionedDeleter>);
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

/// 低阶分片操作同样要落在前缀之下，否则与 `PrefixStore` 写入的 key 不一致。
struct PrefixedMultipartStore {
    inner: Arc<dyn MultipartStore>,
    prefix: Path,
}

impl PrefixedMultipartStore {
    fn full(&self, path: &Path) -> Path {
        self.prefix.parts().chain(path.parts()).collect()
    }
}

#[async_trait]
impl MultipartStore for PrefixedMultipartStore {
    async fn create_multipart(&self, path: &Path) -> Result<MultipartId> {
        self.inner.create_multipart(&self.full(path)).await
    }

    async fn create_multipart_opts(
        &self,
        path: &Path,
        opts: PutMultipartOptions,
    ) -> Result<MultipartId> {
        self.inner
            .create_multipart_opts(&self.full(path), opts)
            .await
    }

    async fn put_part(
        &self,
        path: &Path,
        id: &MultipartId,
        part_idx: usize,
        data: PutPayload,
    ) -> Result<PartId> {
        self.inner
            .put_part(&self.full(path), id, part_idx, data)
            .await
    }

    async fn complete_multipart(
        &self,
        path: &Path,
        id: &MultipartId,
        parts: Vec<PartId>,
    ) -> Result<PutResult> {
        self.inner
            .complete_multipart(&self.full(path), id, parts)
            .await
    }

    async fn abort_multipart(&self, path: &Path, id: &MultipartId) -> Result<()> {
        self.inner.abort_multipart(&self.full(path), id).await
    }
}

/// 只读 disk 拒绝所有低阶分片创建、上传、合并与中止。
struct ReadOnlyMultipartStore;

#[async_trait]
impl MultipartStore for ReadOnlyMultipartStore {
    async fn create_multipart(&self, path: &Path) -> Result<MultipartId> {
        Err(refused(path))
    }

    async fn create_multipart_opts(
        &self,
        path: &Path,
        _: PutMultipartOptions,
    ) -> Result<MultipartId> {
        Err(refused(path))
    }

    async fn put_part(
        &self,
        path: &Path,
        _: &MultipartId,
        _: usize,
        _: PutPayload,
    ) -> Result<PartId> {
        Err(refused(path))
    }

    async fn complete_multipart(
        &self,
        path: &Path,
        _: &MultipartId,
        _: Vec<PartId>,
    ) -> Result<PutResult> {
        Err(refused(path))
    }

    async fn abort_multipart(&self, path: &Path, _: &MultipartId) -> Result<()> {
        Err(refused(path))
    }
}

/// 按版本删除同样落在前缀之下，与 `PrefixStore` 的真实 key 保持一致。
#[derive(Debug)]
struct PrefixedVersionedDeleter {
    inner: Arc<dyn VersionedDeleter>,
    prefix: Path,
}

#[async_trait]
impl VersionedDeleter for PrefixedVersionedDeleter {
    async fn delete_version(&self, location: &Path, version_id: &str) -> Result<()> {
        let full: Path = self.prefix.parts().chain(location.parts()).collect();
        self.inner.delete_version(&full, version_id).await
    }
}

/// 只读 disk 拒绝所有按版本删除。
#[derive(Debug)]
struct ReadOnlyVersionedDeleter;

#[async_trait]
impl VersionedDeleter for ReadOnlyVersionedDeleter {
    async fn delete_version(&self, location: &Path, _: &str) -> Result<()> {
        Err(refused(location))
    }
}
