//! [`ObjectStoreClient`]：plugin 发布、各 handler 共用的对象存储句柄。所有请求都经 [`ObjectStoreClient::bounded`] 套上 `timeout`，存储挂起时调用方得到 [`ObjectStoreError::TimedOut`]，不会无限等待。

mod budget;
mod download;
mod error;
mod local_list;
mod mirror;
mod open;
mod range;
mod scope;
#[cfg(test)]
mod scope_tests;
mod shared_upload;
mod sign;
mod transfer;
mod variant;

pub(crate) use budget::Buffers;
pub use error::ObjectStoreError;
pub use mirror::ObjectStoreMirrorPolicy;
pub use transfer::{ObjectReader, ObjectWriter};
pub use variant::VariantSpec;

#[cfg(feature = "fuzz")]
pub mod fuzz_entry {
    pub use super::range::fuzz_entry::*;
    pub use super::variant::fuzz_entry::*;
}

use crate::object_store::settings::DEFAULT_BUFFER_BYTES;
use budget::BufferBudget;
use bytes::Bytes;
use futures_util::TryStreamExt;
use object_store::multipart::MultipartStore;
use object_store::path::Path;
use object_store::signer::Signer;
use object_store::{
    ObjectMeta, ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, PutResult,
};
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
    multipart: Option<Arc<dyn MultipartStore>>,
    timeout: Duration,
    process_local: bool,
    read_only: bool,
    /// 后端按 key 字典序列举时 `list` 读够一页即停；否则每页都要列完整个前缀。
    sorted_listing: bool,
    /// 本机目录的绝对根目录：`list` 自己按 key 字典序遍历它，`LocalFileSystem` 的列举无序。
    local_root: Option<PathBuf>,
    /// 具名 disk 配了 `mirror_to` 时，写入成功后同步写到镜像。
    mirror: Option<Arc<mirror::Mirror>>,
    read_budget: BufferBudget,
    write_budget: BufferBudget,
}

/// [`ObjectStoreClient::list`] 的一页，与 Task 死信分页同形：`objects` 按 key 字典序，`next` 原样作为下一次 `list` 的 `after`，为 `None` 时已列完。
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
            .field("supports_multipart", &self.multipart.is_some())
            .field("read_only", &self.read_only)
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
            multipart: None,
            timeout: DEFAULT_TIMEOUT,
            process_local: false,
            read_only: false,
            sorted_listing: false,
            local_root: None,
            mirror: None,
            read_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
            write_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
        }
    }

    #[must_use]
    pub fn with_signer(mut self, signer: Arc<dyn Signer>) -> Self {
        self.signer = Some(signer);
        self
    }

    /// 挂接底层分片上传接口，供自建后端或测试替身透传低阶 multipart 能力。
    #[must_use]
    pub fn with_multipart_store(mut self, multipart: Arc<dyn MultipartStore>) -> Self {
        self.multipart = Some(multipart);
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 只在 plugin 发布句柄之前调用：换额度会让此后的克隆与已有克隆各占一份。
    #[must_use]
    pub(crate) fn with_buffers(mut self, buffers: &Buffers) -> Self {
        self.read_budget = buffers.read.clone();
        self.write_budget = buffers.write.clone();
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

    /// 支持低阶 S3 风格分片接口的存储才有；调用方自己用 [`Self::bounded`] 限时并映射只读错误。
    pub fn multipart_store(&self) -> Option<&Arc<dyn MultipartStore>> {
        self.multipart.as_ref()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// [`Self::memory`] 与 [`Self::local`] 为真；`new` 传入的存储由调用方负责是否全集群共享。
    pub fn is_process_local(&self) -> bool {
        self.process_local
    }

    /// 只读 disk 为真，拒绝一切写入、分片操作与写方法 URL 签名。
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    #[cfg(feature = "object-store-tus")]
    pub(crate) fn local_root(&self) -> Option<&std::path::Path> {
        self.local_root.as_deref()
    }

    /// 具名 disk 配了 `mirror_to` 时，主存储写成功后再写镜像，失败按 `mirror_policy` 处理，见 [`ObjectStoreMirrorPolicy`]；`delete`、`copy`、`rename`、`writer` 与 `writer_bounded` 同理。
    pub async fn put(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
    ) -> Result<PutResult, ObjectStoreError> {
        let payload = payload.into();
        let written = self.bounded(self.store.put(path, payload.clone())).await?;
        self.mirror_put(path, payload).await?;
        Ok(written)
    }

    /// 仅当对象尚不存在时写入（`PutMode::Create`），并按 disk 配置同步写入镜像。
    pub async fn put_create(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
    ) -> Result<PutResult, ObjectStoreError> {
        let payload = payload.into();
        let options = PutOptions {
            mode: PutMode::Create,
            ..Default::default()
        };
        let written = self
            .bounded(self.store.put_opts(path, payload.clone(), options))
            .await?;
        self.mirror_put(path, payload).await?;
        Ok(written)
    }

    /// 由调用方自行施加超时并托管迟到落盘清理的 `PutMode::Create` 写入（含镜像同步）。
    #[cfg(feature = "livecell-object-store")]
    pub(crate) async fn put_create_unbounded(
        &self,
        path: &Path,
        payload: PutPayload,
    ) -> Result<PutResult, ObjectStoreError> {
        let options = PutOptions {
            mode: PutMode::Create,
            ..Default::default()
        };
        let written = self
            .store
            .put_opts(path, payload.clone(), options)
            .await
            .map_err(map_store_error)?;
        self.mirror_put(path, payload).await?;
        Ok(written)
    }

    /// 由调用方自行施加超时并托管迟到落盘清理的复制操作（含镜像同步）。
    #[cfg(feature = "livecell-object-store")]
    pub(crate) async fn copy_unbounded(
        &self,
        from: &Path,
        to: &Path,
    ) -> Result<(), ObjectStoreError> {
        self.store
            .copy(from, to)
            .await
            .map_err(map_store_error)?;
        self.mirror_object(to).await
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

    /// 主存储里已没有这个对象时仍删镜像再返回 NotFound：上一次删除可能停在主存储已删、镜像失败之后，重试要能补删镜像。
    pub async fn delete(&self, path: &Path) -> Result<(), ObjectStoreError> {
        match self.bounded(self.store.delete(path)).await {
            Err(error) if error.is_not_found() => {
                self.mirror_delete(path).await?;
                Err(error)
            }
            outcome => {
                outcome?;
                self.mirror_delete(path).await
            }
        }
    }

    /// 对象不存在返回 `Ok(false)`；超时与存储错误照常返回 `Err`，不当作不存在。
    pub async fn exists(&self, path: &Path) -> Result<bool, ObjectStoreError> {
        match self.head(path).await {
            Ok(_) => Ok(true),
            Err(error) if error.is_not_found() => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// 递归列出 `prefix`（按路径段匹配，`None` 为全部）下 key 排在 `after` 之后的对象，按 key 字典序取一页，`limit` 截到 `1..=MAX_LIST_PAGE`，整页受一次 `timeout` 约束。S3、内存存储与本机目录读够一页即停；`new` 接入的存储不保证列举顺序，每页都列完整个前缀再取最小的 `limit` 个，内存以一页为上限。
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
        self.bounded(self.store.copy(from, to)).await?;
        self.mirror_object(to).await
    }

    /// 移到 `to`，已有的 `to` 被覆盖。本机目录是一次原子改名；S3 与内存存储先复制再删源，中途失败或超时后源与目标可能都在。
    pub async fn rename(&self, from: &Path, to: &Path) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.rename(from, to)).await?;
        self.mirror_rename(from, to).await
    }

    /// 分段读取：每段是一次带 `If-Match` 的 range 请求，单独受 `timeout` 约束；读进内存的段占本句柄的读缓冲额度（`object_store.read_buffer_bytes` 或 [`ObjectStorePlugin::with_read_buffer_bytes`](crate::object_store::ObjectStorePlugin::with_read_buffer_bytes)）。
    pub async fn reader(&self, path: &Path) -> Result<ObjectReader, ObjectStoreError> {
        let meta = self.head(path).await?;
        Ok(ObjectReader::new(self.clone(), meta))
    }

    /// 分片上传：内容按段并发上传，[`ObjectWriter::finish`] 之后对象才可见；第一次 `write` 按单个上传的峰值一次取足本句柄的写缓冲额度（`object_store.write_buffer_bytes` 或 [`ObjectStorePlugin::with_write_buffer_bytes`](crate::object_store::ObjectStorePlugin::with_write_buffer_bytes)）。
    pub async fn writer(&self, path: &Path) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(self.clone(), path.clone(), upload, None))
    }

    /// 同 [`Self::writer`]，调用方已知内容不超过 `max_bytes` 字节：准入额度按 `min(max_bytes, 40 MiB)` 取，10 MiB 的上传不占 40 MiB；写入的字节累计超过 `max_bytes` 时 `write` 返回错误，调用方随后 [`ObjectWriter::abort`]。
    pub async fn writer_bounded(
        &self,
        path: &Path,
        max_bytes: u64,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(
            self.clone(),
            path.clone(),
            upload,
            Some(max_bytes),
        ))
    }

    pub async fn bounded<T>(
        &self,
        operation: impl Future<Output = object_store::Result<T>>,
    ) -> Result<T, ObjectStoreError> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(outcome) => outcome.map_err(map_store_error),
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

fn map_store_error(error: object_store::Error) -> ObjectStoreError {
    if scope::is_refused(&error) {
        ObjectStoreError::ReadOnly
    } else {
        ObjectStoreError::Store(error)
    }
}
