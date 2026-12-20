//! [`ObjectStoreClient`]：plugin 发布、各 handler 共用的对象存储句柄。所有请求都经 [`ObjectStoreClient::bounded`] 套上 `timeout`，存储挂起时调用方得到 [`ObjectStoreError::TimedOut`]，不会无限等待。

mod budget;
mod download;
mod error;
mod local_list;
mod mirror;
mod open;
mod ops;
mod range;
#[cfg(feature = "object-store-s3")]
mod s3_pool;
mod scope;
#[cfg(test)]
mod scope_tests;
mod shared_upload;
mod sign;
mod sniff;
#[cfg(test)]
mod tests;
mod transfer;
mod variant;
mod version;

pub(crate) use budget::Buffers;
pub use error::ObjectStoreError;
pub use mirror::ObjectStoreMirrorPolicy;
#[cfg(feature = "object-store-s3")]
pub use s3_pool::S3ClientPool;
pub use sniff::{classify_media_kind, probe_image_dimensions, sniff_media, MediaKind, MediaProbe};
pub use transfer::{ObjectReader, ObjectWriter};
pub use variant::{VariantFit, VariantSpec};

#[cfg(feature = "fuzz")]
pub mod fuzz_entry {
    pub use super::range::fuzz_entry::*;
    pub use super::variant::fuzz_entry::*;
}

use crate::object_store::settings::DEFAULT_BUFFER_BYTES;
use budget::BufferBudget;
use bytes::Bytes;
use object_store::multipart::MultipartStore;
use object_store::path::Path;
use object_store::signer::Signer;
use object_store::{
    Attribute, AttributeValue, Attributes, ObjectMeta, ObjectStore, ObjectStoreExt, PutMode,
    PutOptions, PutPayload, PutResult,
};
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
    variant_flights: variant::VariantFlights,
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
            variant_flights: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    value_builders! {
        #[must_use]
        with_signer(signer: Arc<dyn Signer>) => signer = Some(signer);
        /// 挂接底层分片上传接口，供自建后端或测试替身透传低阶 multipart 能力。
        #[must_use]
        with_multipart_store(multipart: Arc<dyn MultipartStore>) => multipart = Some(multipart);
        #[must_use]
        with_timeout(timeout: Duration) => timeout = timeout;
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
        self.mirror_put(path, payload, Attributes::new()).await?;
        Ok(written)
    }

    /// 写入对象并附带 HTTP 元数据头（`Content-Type`、`Cache-Control`），并按 disk 配置同步写入镜像。
    pub async fn put_with_headers(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
        content_type: Option<&str>,
        cache_control: Option<&str>,
    ) -> Result<PutResult, ObjectStoreError> {
        let mut attributes = Attributes::new();
        if let Some(content_type) = content_type {
            attributes.insert(
                Attribute::ContentType,
                AttributeValue::from(content_type.to_owned()),
            );
        }
        if let Some(cache_control) = cache_control {
            attributes.insert(
                Attribute::CacheControl,
                AttributeValue::from(cache_control.to_owned()),
            );
        }
        self.put_with_attributes(path, payload.into(), attributes)
            .await
    }

    pub(super) async fn put_with_attributes(
        &self,
        path: &Path,
        payload: PutPayload,
        attributes: Attributes,
    ) -> Result<PutResult, ObjectStoreError> {
        let options = PutOptions {
            attributes: attributes.clone(),
            ..Default::default()
        };
        let written = self
            .bounded(self.store.put_opts(path, payload.clone(), options))
            .await?;
        self.mirror_put(path, payload, attributes).await?;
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
        self.mirror_put(path, payload, Attributes::new()).await?;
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
        self.mirror_put(path, payload, Attributes::new()).await?;
        Ok(written)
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

    pub async fn bounded<T>(
        &self,
        operation: impl Future<Output = object_store::Result<T>>,
    ) -> Result<T, ObjectStoreError> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(outcome) => outcome.map_err(map_store_error),
            Err(_) => Err(ObjectStoreError::TimedOut),
        }
    }
}

fn map_store_error(error: object_store::Error) -> ObjectStoreError {
    if scope::is_refused(&error) {
        ObjectStoreError::ReadOnly
    } else {
        ObjectStoreError::Store(error)
    }
}
