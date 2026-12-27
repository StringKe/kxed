//! [`ObjectStoreClient`]：plugin 发布、各 handler 共用的对象存储句柄。所有请求都经 [`ObjectStoreClient::bounded`] 套上 `timeout`，存储挂起时调用方得到 [`ObjectStoreError::TimedOut`]，不会无限等待。

mod budget;
mod download;
mod error;
mod local_list;
mod mirror;
mod observe;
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
mod write;

pub(crate) use budget::Buffers;
pub use error::ObjectStoreError;
pub use mirror::ObjectStoreMirrorPolicy;
#[cfg(feature = "object-store-s3")]
pub use s3_pool::S3ClientPool;
pub use sniff::{MediaKind, MediaProbe, classify_media_kind, probe_image_dimensions, sniff_media};
pub use transfer::{ObjectReader, ObjectWriter};
pub use variant::{VariantFit, VariantSpec};
pub use version::VersionedDeleter;

#[cfg(feature = "fuzz")]
pub mod fuzz_entry {
    pub use super::range::fuzz_entry::*;
    pub use super::variant::fuzz_entry::*;
}

use crate::object_store::events::{ObjectStoreEventBus, ObjectStoreOperation};
use crate::object_store::settings::DEFAULT_BUFFER_BYTES;
use budget::BufferBudget;
use bytes::Bytes;
use object_store::multipart::MultipartStore;
use object_store::path::Path;
use object_store::signer::Signer;
use object_store::{ObjectMeta, ObjectStore, ObjectStoreExt};
use std::future::Future;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// [`ObjectStoreClient::list`] 一页的上限，与 S3 单次列举的上限相同。
pub const MAX_LIST_PAGE: usize = 1000;

#[derive(Clone)]
pub struct ObjectStoreClient {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<dyn Signer>>,
    multipart: Option<Arc<dyn MultipartStore>>,
    version_deleter: Option<Arc<dyn VersionedDeleter>>,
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
    backend: &'static str,
    bucket: Arc<str>,
    event_bus: ObjectStoreEventBus,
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
            .field("supports_version_delete", &self.version_deleter.is_some())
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
            version_deleter: None,
            timeout: DEFAULT_TIMEOUT,
            process_local: false,
            read_only: false,
            sorted_listing: false,
            local_root: None,
            mirror: None,
            read_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
            write_budget: BufferBudget::new(DEFAULT_BUFFER_BYTES),
            variant_flights: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            backend: "custom",
            bucket: Arc::from("custom"),
            event_bus: ObjectStoreEventBus::new(),
        }
    }

    value_builders! {
        #[must_use]
        with_signer(signer: Arc<dyn Signer>) => signer = Some(signer);
        /// 挂接底层分片上传接口，供自建后端或测试替身透传低阶 multipart 能力。
        #[must_use]
        with_multipart_store(multipart: Arc<dyn MultipartStore>) => multipart = Some(multipart);
        /// 挂接原生按版本删除接口，供支持对象版本控制的后端或测试替身透传指定版本删除能力。
        #[must_use]
        with_version_deleter(version_deleter: Arc<dyn VersionedDeleter>) => version_deleter = Some(version_deleter);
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

    /// 原生支持按指定 `version_id` 删除对象版本的存储才有。
    pub fn version_deleter(&self) -> Option<&Arc<dyn VersionedDeleter>> {
        self.version_deleter.as_ref()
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

    /// 整个对象读进内存，请求与读完 body 各受一次 `timeout`；大对象用 [`Self::reader`] 或 [`Self::signed_url`]。
    pub async fn get(&self, path: &Path) -> Result<Bytes, ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            let result = self.bounded(self.store.get(path)).await?;
            self.bounded(result.bytes()).await
        }
        .await;
        let bytes = outcome.as_ref().ok().map(|data| data.len() as u64);
        self.observe_read("get", Some(path), bytes, started, outcome.as_ref().err());
        outcome
    }

    pub async fn get_range(
        &self,
        path: &Path,
        range: Range<u64>,
    ) -> Result<Bytes, ObjectStoreError> {
        let started = Instant::now();
        let outcome = self.bounded(self.store.get_range(path, range)).await;
        let bytes = outcome.as_ref().ok().map(|data| data.len() as u64);
        self.observe_read(
            "get_range",
            Some(path),
            bytes,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    pub async fn head(&self, path: &Path) -> Result<ObjectMeta, ObjectStoreError> {
        let started = Instant::now();
        let outcome = self.bounded(self.store.head(path)).await;
        let bytes = outcome.as_ref().ok().map(|meta| meta.size);
        self.observe_read("head", Some(path), bytes, started, outcome.as_ref().err());
        outcome
    }

    /// 主存储里已没有这个对象时仍删镜像再返回 NotFound：上一次删除可能停在主存储已删、镜像失败之后，重试要能补删镜像。
    pub async fn delete(&self, path: &Path) -> Result<(), ObjectStoreError> {
        let started = Instant::now();
        let outcome = match self.bounded(self.store.delete(path)).await {
            Err(error) if error.is_not_found() => {
                self.mirror_delete(path).await?;
                Err(error)
            }
            outcome => {
                outcome?;
                self.mirror_delete(path).await
            }
        };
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

    /// 非幂等提交类写操作的限时封装：超时后请求可能已在存储端生效，映射为 [`ObjectStoreError::CommitUnknown`]（`FailureClass::Indeterminate`），防止调用方按未执行自动重试。
    pub(crate) async fn bounded_commit<T>(
        &self,
        operation: impl Future<Output = object_store::Result<T>>,
    ) -> Result<T, ObjectStoreError> {
        match self.bounded(operation).await {
            Err(ObjectStoreError::TimedOut) => Err(ObjectStoreError::CommitUnknown),
            other => other,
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
