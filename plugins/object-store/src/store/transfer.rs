//! 大对象的分段读写。S3 客户端的 `timeout` 覆盖一次请求从连接到读完 body，整对象读写的大小因此受它限制；
//! 拆成多次请求后每段单独计时，对象大小不再受单次请求上限约束。读从 256 KiB 起逐段翻倍到 8 MiB；写至多 4 片在途加 1 片缓冲，约 40 MiB。

use super::{ObjectStoreError, ObjectStores};
use bytes::Bytes;
use object_store::{
    GetOptions, MultipartUpload, ObjectMeta, ObjectStore, PutResult, WriteMultipart,
};

const READ_CHUNK: u64 = 8 * 1024 * 1024;
/// 首段小，下载的首字节不用等一整段读完；之后翻倍，大对象的请求数仍与固定 8 MiB 同一量级。
const FIRST_READ_CHUNK: u64 = 256 * 1024;
/// S3 要求除最后一片外每片至少 5 MiB。
const PART_SIZE: usize = 8 * 1024 * 1024;
const PARTS_IN_FLIGHT: usize = 4;

#[derive(Debug)]
pub struct ObjectReader {
    stores: ObjectStores,
    meta: ObjectMeta,
    offset: u64,
    end: u64,
    chunk: u64,
    step: u64,
}

impl ObjectReader {
    pub(super) fn new(stores: ObjectStores, meta: ObjectMeta) -> Self {
        Self {
            stores,
            offset: 0,
            end: meta.size,
            meta,
            chunk: READ_CHUNK,
            step: FIRST_READ_CHUNK,
        }
    }

    /// 只读 `range` 这一段，供 `download` 与 `inline` 应答 `Range` 请求。
    pub(super) fn within(mut self, range: std::ops::Range<u64>) -> Self {
        self.offset = range.start;
        self.end = range.end.min(self.meta.size);
        self
    }

    /// 每段字节数上限，默认 8 MiB，最小 1；段从 256 KiB（上限更小时取上限）起逐段翻倍，到上限后保持。
    #[must_use]
    pub fn with_chunk_size(mut self, bytes: u64) -> Self {
        self.chunk = bytes.max(1);
        self
    }

    /// 打开时取得的元数据，`size` 是整个对象的字节数。
    pub fn meta(&self) -> &ObjectMeta {
        &self.meta
    }

    /// 下一段内容，读完返回 `None`。读的途中对象被改写时返回 `Precondition` 错误，不会拼出新旧混合的内容。
    pub async fn next_chunk(&mut self) -> Result<Option<Bytes>, ObjectStoreError> {
        if self.offset >= self.end {
            return Ok(None);
        }
        let size = self.step.min(self.chunk);
        let end = self.end.min(self.offset.saturating_add(size));
        let options = GetOptions::new()
            .with_range(Some(self.offset..end))
            .with_if_match(self.meta.e_tag.clone());
        let store = self.stores.store();
        let result = self
            .stores
            .bounded(store.get_opts(&self.meta.location, options))
            .await?;
        let bytes = self.stores.bounded(result.bytes()).await?;
        self.offset = end;
        self.step = size.saturating_mul(2);
        Ok(Some(bytes))
    }
}

#[derive(Debug)]
pub struct ObjectWriter {
    stores: ObjectStores,
    upload: WriteMultipart,
}

impl ObjectWriter {
    pub(super) fn new(stores: ObjectStores, upload: Box<dyn MultipartUpload>) -> Self {
        Self {
            stores,
            upload: WriteMultipart::new_with_chunk_size(upload, PART_SIZE),
        }
    }

    /// 已有 4 片在上传时先等其中一片完成，等待受 `timeout` 约束；某片失败时返回错误，调用方随后 [`Self::abort`]。
    pub async fn write(&mut self, bytes: Bytes) -> Result<(), ObjectStoreError> {
        self.stores
            .bounded(self.upload.wait_for_capacity(PARTS_IN_FLIGHT))
            .await?;
        self.upload.put(bytes);
        Ok(())
    }

    /// 上传剩余分片并合并成对象。失败时底层已尝试清理分片；超时则可能留下未完成的分片上传，
    /// 由 bucket 的 `AbortIncompleteMultipartUpload` 生命周期规则回收。
    pub async fn finish(self) -> Result<PutResult, ObjectStoreError> {
        self.stores.bounded(self.upload.finish()).await
    }

    /// 放弃这次上传并清理已上传的分片，对象不会出现。
    pub async fn abort(self) -> Result<(), ObjectStoreError> {
        self.stores.bounded(self.upload.abort()).await
    }
}
