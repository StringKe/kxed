//! [`ObjectStores`]：进程共享的对象存储句柄。所有请求都经 [`ObjectStores::bounded`] 套上
//! `timeout`，存储挂起时调用方得到 [`ObjectStoreError::TimedOut`]，不会无限等待。

mod download;
mod error;
mod transfer;

pub use error::ObjectStoreError;
pub use transfer::{ObjectReader, ObjectWriter};

use crate::S3Settings;
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use kxed_core::ExposeSecret;
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::signer::{Method, Signer, Url};
use object_store::{ObjectMeta, ObjectStore, ObjectStoreExt, PutPayload, PutResult};
use std::future::Future;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct ObjectStores {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<dyn Signer>>,
    timeout: Duration,
    process_local: bool,
}

impl std::fmt::Debug for ObjectStores {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObjectStores")
            .field("store", &self.store.to_string())
            .field("signs_urls", &self.signer.is_some())
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl ObjectStores {
    /// 任意 `ObjectStore`，不能签名 URL；`ObjectStorePlugin::stores` 用它接入自建存储或测试替身。
    pub fn new(store: Arc<dyn ObjectStore>) -> Self {
        Self {
            store,
            signer: None,
            timeout: DEFAULT_TIMEOUT,
            process_local: false,
        }
    }

    /// 进程内存里的存储，供本机开发与测试使用：对象随进程退出消失，多进程之间不共享，不能签名 URL。
    /// 集群里要经 `fabric.allow_process_local = ["object_store"]` 承认才能启动。
    pub fn memory() -> Self {
        Self {
            process_local: true,
            ..Self::new(Arc::new(object_store::memory::InMemory::new()))
        }
    }

    /// 本机目录 `root` 下的存储，`object_store.local.root` 走这里：目录不存在时创建，每次写入 fsync 后才返回。
    /// 对象只在这台机器上，不能签名 URL；集群里要经 `fabric.allow_process_local = ["object_store"]` 承认才能启动。
    pub fn local(root: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let root = root.as_ref();
        let opened = std::fs::create_dir_all(root)
            .and_then(|()| LocalFileSystem::new_with_prefix(root).map_err(std::io::Error::other));
        let local = opened.map_err(|error| {
            format!(
                "object_store.local.root {} cannot be used as the object directory: {error}",
                root.display()
            )
        })?;
        Ok(Self {
            process_local: true,
            ..Self::new(Arc::new(local.with_fsync(true)))
        })
    }

    /// 按 `object_store.s3.*` 建 S3 客户端，同一个客户端兼作 URL 签名器。
    pub fn s3(settings: &S3Settings) -> Result<Self, String> {
        kxed_core::ConfigSection::validate(settings).map_err(|error| error.to_string())?;
        // with_client_options 整体替换客户端选项，allow_http 也存在其中，必须排在它之后设置。
        let mut builder = object_store::aws::AmazonS3Builder::new()
            .with_client_options(object_store::ClientOptions::new().with_timeout(settings.timeout))
            .with_bucket_name(&settings.bucket)
            .with_region(&settings.region)
            .with_allow_http(settings.allow_http)
            .with_virtual_hosted_style_request(settings.virtual_hosted_style);
        if !settings.endpoint.is_empty() {
            builder = builder.with_endpoint(&settings.endpoint);
        }
        let key_id = settings.access_key_id.expose_secret();
        let secret = settings.secret_access_key.expose_secret();
        if !key_id.is_empty() || !secret.is_empty() {
            builder = builder
                .with_access_key_id(key_id)
                .with_secret_access_key(secret);
        }
        // 构建错误可能带上配置值，只报类别，不回显凭据。
        let s3 = Arc::new(builder.build().map_err(|_| {
            "object_store.s3 could not build an S3 client: check bucket, region and endpoint"
                .to_string()
        })?);
        Ok(Self {
            store: s3.clone(),
            signer: Some(s3),
            timeout: settings.timeout,
            process_local: false,
        })
    }

    #[must_use]
    pub fn with_signer(mut self, signer: Arc<dyn Signer>) -> Self {
        self.signer = Some(signer);
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 底层存储，用于本句柄没有包装的操作；调用方自己用 [`Self::bounded`] 限时。
    pub fn store(&self) -> &Arc<dyn ObjectStore> {
        &self.store
    }

    /// 能签名限时下载 URL 的存储才有。
    pub fn signer(&self) -> Option<&Arc<dyn Signer>> {
        self.signer.as_ref()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// [`Self::memory`] 与 [`Self::local`] 为真；`new` 传入的存储由调用方负责是否全集群共享。
    pub fn is_process_local(&self) -> bool {
        self.process_local
    }

    pub async fn put(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
    ) -> Result<PutResult, ObjectStoreError> {
        self.bounded(self.store.put(path, payload.into())).await
    }

    /// 整个对象读进内存，请求与读完 body 各受一次 `timeout`；大对象用 [`Self::reader`] 或 [`Self::signed_url`]。
    pub async fn get(&self, path: &Path) -> Result<Bytes, ObjectStoreError> {
        let result = self.bounded(self.store.get(path)).await?;
        self.bounded(result.bytes()).await
    }

    pub async fn get_range(
        &self,
        path: &Path,
        range: Range<u64>,
    ) -> Result<Bytes, ObjectStoreError> {
        self.bounded(self.store.get_range(path, range)).await
    }

    pub async fn head(&self, path: &Path) -> Result<ObjectMeta, ObjectStoreError> {
        self.bounded(self.store.head(path)).await
    }

    pub async fn delete(&self, path: &Path) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.delete(path)).await
    }

    /// 对象不存在返回 `Ok(false)`；超时与存储错误照常返回 `Err`，不当作不存在。
    pub async fn exists(&self, path: &Path) -> Result<bool, ObjectStoreError> {
        match self.head(path).await {
            Ok(_) => Ok(true),
            Err(error) if error.is_not_found() => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// 递归列出 `prefix`（按路径段匹配，`None` 为全部）下的对象，至多 `limit` 个，整次列举受一次 `timeout` 约束。
    /// 顺序由后端决定：S3 按 key 字典序，本机目录不保证顺序。
    pub async fn list(
        &self,
        prefix: Option<&Path>,
        limit: usize,
    ) -> Result<Vec<ObjectMeta>, ObjectStoreError> {
        self.bounded(self.store.list(prefix).take(limit).try_collect())
            .await
    }

    /// 分段读取：每段是一次带 `If-Match` 的 range 请求，单独受 `timeout` 约束，内存以段为上限。
    pub async fn reader(&self, path: &Path) -> Result<ObjectReader, ObjectStoreError> {
        let meta = self.head(path).await?;
        Ok(ObjectReader::new(self.clone(), meta))
    }

    /// 分片上传：内容按段并发上传，[`ObjectWriter::finish`] 之后对象才可见。
    pub async fn writer(&self, path: &Path) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(self.clone(), upload))
    }

    /// 限时 URL：持有者在 `expires_in` 内直接向存储发 `method` 请求，不经过本进程，也不受 `timeout` 约束。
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

    pub async fn bounded<T>(
        &self,
        operation: impl Future<Output = object_store::Result<T>>,
    ) -> Result<T, ObjectStoreError> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(outcome) => outcome.map_err(ObjectStoreError::Store),
            Err(_) => Err(ObjectStoreError::TimedOut),
        }
    }

    /// 只列根目录一层：证明端点可达、凭据有效、bucket 存在，不读对象内容。
    pub(crate) async fn probe(&self) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.list_with_delimiter(None))
            .await
            .map(|_| ())
    }
}
