//! [`ObjectStoreClient`]：plugin 发布、各 handler 共用的对象存储句柄。所有请求都经 [`ObjectStoreClient::bounded`] 套上
//! `timeout`，存储挂起时调用方得到 [`ObjectStoreError::TimedOut`]，不会无限等待。

mod budget;
mod download;
mod error;
mod local_list;
mod range;
mod transfer;

pub use error::ObjectStoreError;
#[cfg(feature = "fuzz")]
pub use range::fuzz_entry;
pub use transfer::{ObjectReader, ObjectWriter};

use crate::settings::DEFAULT_BUFFER_BYTES;
use crate::LocalStoreConfig;
#[cfg(feature = "s3")]
use crate::S3Config;
use budget::BufferBudget;
use bytes::Bytes;
use futures_util::TryStreamExt;
#[cfg(feature = "s3")]
use kxed_core::ExposeSecret;
use kxed_core::{ConfigError, ConfigSection};
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::signer::{Method, Signer, Url};
use object_store::{ObjectMeta, ObjectStore, ObjectStoreExt, PutPayload, PutResult};
use std::collections::BTreeMap;
use std::future::Future;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// [`ObjectStoreClient::list`] 一页的上限，与 S3 单次列举的上限相同。
pub const MAX_LIST_PAGE: usize = 1000;

#[derive(Clone)]
pub struct ObjectStoreClient {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<dyn Signer>>,
    timeout: Duration,
    process_local: bool,
    /// 后端按 key 字典序列举时 `list` 读够一页即停；否则每页都要列完整个前缀。
    sorted_listing: bool,
    /// 本机目录的绝对根目录：`list` 自己按 key 字典序遍历它，`LocalFileSystem` 的列举无序。
    local_root: Option<PathBuf>,
    read_budget: BufferBudget,
    write_budget: BufferBudget,
}

/// [`ObjectStoreClient::list`] 的一页，与 Task 死信分页同形：`objects` 按 key 字典序，
/// `next` 原样作为下一次 `list` 的 `after`，为 `None` 时已列完。
#[derive(Clone, Debug)]
pub struct ObjectPage {
    pub objects: Vec<ObjectMeta>,
    pub next: Option<Path>,
}

impl std::fmt::Debug for ObjectStoreClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObjectStoreClient")
            .field("store", &self.store.to_string())
            .field("signs_urls", &self.signer.is_some())
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl ObjectStoreClient {
    /// 任意 `ObjectStore`，不能签名 URL；`ObjectStorePlugin::with_stores` 用它接入自建存储或测试替身。
    pub fn new(store: Arc<dyn ObjectStore>) -> Self {
        Self {
            store,
            signer: None,
            timeout: DEFAULT_TIMEOUT,
            process_local: false,
            sorted_listing: false,
            local_root: None,
            read_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
            write_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
        }
    }

    /// 进程内存里的存储，供本机开发与测试使用：对象随进程退出消失，多进程之间不共享，不能签名 URL。
    /// 集群里要经 `fabric.allow_process_local = ["object_store"]` 承认才能启动。
    pub fn memory() -> Self {
        Self {
            process_local: true,
            sorted_listing: true,
            ..Self::new(Arc::new(object_store::memory::InMemory::new()))
        }
    }

    /// 本机目录 `root` 下的存储，`object_store.local.root` 走这里：目录不存在时创建，每次写入 fsync 后才返回；建不成目录是配置错误。
    /// 对象只在这台机器上，不能签名 URL；集群里要经 `fabric.allow_process_local = ["object_store"]` 承认才能启动。
    pub fn local(root: impl AsRef<std::path::Path>) -> Result<Self, ConfigError> {
        let root = root.as_ref();
        let opened = std::fs::create_dir_all(root)
            .and_then(|()| std::fs::canonicalize(root))
            .and_then(|absolute| {
                let local =
                    LocalFileSystem::new_with_prefix(&absolute).map_err(std::io::Error::other)?;
                Ok((local, absolute))
            });
        let (local, absolute) = opened.map_err(|error| {
            ConfigError::section(
                LocalStoreConfig::NAMESPACE,
                format!(
                    "root {} cannot be used as the object directory: {error}",
                    root.display()
                ),
            )
        })?;
        Ok(Self {
            process_local: true,
            local_root: Some(absolute),
            ..Self::new(Arc::new(local.with_fsync(true)))
        })
    }

    /// 按 `object_store.s3.*` 建 S3 客户端，同一个客户端兼作 URL 签名器。
    #[cfg(feature = "s3")]
    pub fn s3(settings: &S3Config) -> Result<Self, ConfigError> {
        settings.validate()?;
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
            ConfigError::section(
                S3Config::NAMESPACE,
                "could not build an S3 client: check bucket, region and endpoint",
            )
        })?);
        Ok(Self {
            store: s3.clone(),
            signer: Some(s3),
            timeout: settings.timeout,
            process_local: false,
            sorted_listing: true,
            local_root: None,
            read_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
            write_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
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

    /// 只在 plugin 发布句柄之前调用：换额度会让此后的克隆与已有克隆各占一份。
    #[must_use]
    pub(crate) fn with_buffer_bytes(mut self, read: u64, write: u64) -> Self {
        self.read_budget = BufferBudget::new(read);
        self.write_budget = BufferBudget::new(write);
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

    /// 递归列出 `prefix`（按路径段匹配，`None` 为全部）下 key 排在 `after` 之后的对象，按 key 字典序取一页，
    /// `limit` 截到 `1..=MAX_LIST_PAGE`，整页受一次 `timeout` 约束。S3、内存存储与本机目录读够一页即停；
    /// `new` 接入的存储不保证列举顺序，每页都列完整个前缀再取最小的 `limit` 个，内存以一页为上限。
    pub async fn list(
        &self,
        prefix: Option<&Path>,
        after: Option<&Path>,
        limit: usize,
    ) -> Result<ObjectPage, ObjectStoreError> {
        let limit = limit.clamp(1, MAX_LIST_PAGE);
        if let Some(root) = &self.local_root {
            return self.list_local(root.clone(), prefix, after, limit).await;
        }
        let mut listing = match after {
            Some(after) => self.store.list_with_offset(prefix, after),
            None => self.store.list(prefix),
        };
        let sorted = self.sorted_listing;
        self.bounded(async move {
            let mut page = BTreeMap::new();
            let mut more = false;
            while let Some(meta) = listing.try_next().await? {
                page.insert(meta.location.clone(), meta);
                if page.len() > limit {
                    page.pop_last();
                    more = true;
                    if sorted {
                        break;
                    }
                }
            }
            let objects: Vec<ObjectMeta> = page.into_values().collect();
            let next = objects
                .last()
                .filter(|_| more)
                .map(|meta| meta.location.clone());
            Ok::<_, object_store::Error>(ObjectPage { objects, next })
        })
        .await
    }

    /// 复制到 `to`，已有的 `to` 被覆盖；源不存在时返回 `is_not_found` 的错误。S3 单次复制的对象上限是 5 GiB。
    pub async fn copy(&self, from: &Path, to: &Path) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.copy(from, to)).await
    }

    /// 移到 `to`，已有的 `to` 被覆盖。本机目录是一次原子改名；S3 与内存存储先复制再删源，
    /// 中途失败或超时后源与目标可能都在。
    pub async fn rename(&self, from: &Path, to: &Path) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.rename(from, to)).await
    }

    /// 分段读取：每段是一次带 `If-Match` 的 range 请求，单独受 `timeout` 约束；读进内存的段占本句柄的读缓冲额度（`object_store.read_buffer_bytes` 或 [`ObjectStorePlugin::with_read_buffer_bytes`](crate::ObjectStorePlugin::with_read_buffer_bytes)）。
    pub async fn reader(&self, path: &Path) -> Result<ObjectReader, ObjectStoreError> {
        let meta = self.head(path).await?;
        Ok(ObjectReader::new(self.clone(), meta))
    }

    /// 分片上传：内容按段并发上传，[`ObjectWriter::finish`] 之后对象才可见；第一次 `write` 按单个上传的峰值一次取足本句柄的写缓冲额度（`object_store.write_buffer_bytes` 或 [`ObjectStorePlugin::with_write_buffer_bytes`](crate::ObjectStorePlugin::with_write_buffer_bytes)）。
    pub async fn writer(&self, path: &Path) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(self.clone(), upload, None))
    }

    /// 同 [`Self::writer`]，调用方已知内容不超过 `max_bytes` 字节：准入额度按 `min(max_bytes, 40 MiB)` 取，10 MiB 的上传不占 40 MiB；
    /// 写入的字节累计超过 `max_bytes` 时 `write` 返回错误，调用方随后 [`ObjectWriter::abort`]。
    pub async fn writer_bounded(
        &self,
        path: &Path,
        max_bytes: u64,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(self.clone(), upload, Some(max_bytes)))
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
