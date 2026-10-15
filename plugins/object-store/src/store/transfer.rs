//! 大对象的分段读写。S3 客户端的 `timeout` 覆盖一次请求从连接到读完 body，整对象读写的大小因此受它限制；
//! 拆成多次请求后每段单独计时，对象大小不再受单次请求上限约束。读至多 2 段在内存（当前段与预取段），约 16 MiB，
//! 两段都占进程级读缓冲额度，额度不够时不预取；写至多 4 片在途加 1 片缓冲，约 40 MiB。取舍见 docs/BENCH.md 第 1.1 节。

use super::{ObjectStoreError, ObjectStores};
use bytes::Bytes;
use object_store::{
    GetOptions, MultipartUpload, ObjectMeta, ObjectStore, PutResult, WriteMultipart,
};
use std::ops::Range;
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinHandle;

const READ_CHUNK: u64 = 8 * 1024 * 1024;
/// 剩余超过一段上限时首段从这里起翻倍，大对象的首字节不用等一整段读完。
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
    ahead: Option<Ahead>,
    /// 上一次交出的段的额度，调用方再要下一段时它已被取走，这时归还。
    held: Option<OwnedSemaphorePermit>,
    /// `download` 与 `inline` 发响应头之前为首段取好的额度。
    reserved: Option<OwnedSemaphorePermit>,
}

/// 交出一段时已经发出的下一段请求，往返与调用方处理这一段重叠；读者被丢弃时取消它，客户端断开后不留在途的请求。
#[derive(Debug)]
struct Ahead {
    range: Range<u64>,
    task: JoinHandle<Result<Bytes, ObjectStoreError>>,
    permit: Option<OwnedSemaphorePermit>,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.task.abort();
    }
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
            ahead: None,
            held: None,
            reserved: None,
        }
    }

    /// 首段拿不到额度时返回 `Busy`，响应头还没发出，客户端得到 503 而不是中途断开的内容。
    pub(super) fn reserve_first(&mut self) -> Result<(), ObjectStoreError> {
        let range = self.next_range();
        let budget = &self.stores.read_budget;
        let permit = budget.try_reserve(range.end - range.start);
        self.reserved = Some(permit.ok_or(ObjectStoreError::Busy)?);
        Ok(())
    }

    /// 只读 `range` 这一段，供 `download` 与 `inline` 应答 `Range` 请求。
    pub(super) fn within(mut self, range: std::ops::Range<u64>) -> Self {
        self.offset = range.start;
        self.end = range.end.min(self.meta.size);
        self
    }

    /// 每段字节数上限，默认 8 MiB，最小 1。剩余不超过上限时一段读完；否则从 256 KiB（上限更小时取上限）起逐段翻倍，到上限后保持。
    #[must_use]
    pub fn with_chunk_size(mut self, bytes: u64) -> Self {
        self.chunk = bytes.max(1);
        self
    }

    /// 打开时取得的元数据，`size` 是整个对象的字节数。
    pub fn meta(&self) -> &ObjectMeta {
        &self.meta
    }

    /// 下一段内容，读完返回 `None`；读缓冲额度够时交出这一段时已发出下一段的请求。读的途中对象被改写时返回 `Precondition`，
    /// 不会拼出新旧混合的内容；没有预取的段在 `timeout` 内等不到额度时返回 `Busy`。
    pub async fn next_chunk(&mut self) -> Result<Option<Bytes>, ObjectStoreError> {
        self.held = None;
        if self.offset >= self.end {
            self.reserved = None;
            return Ok(None);
        }
        let range = self.next_range();
        let (bytes, permit) = match self.ahead.take() {
            Some(mut ahead) if ahead.range == range => {
                let permit = ahead.permit.take();
                match (&mut ahead.task).await {
                    Ok(fetched) => (fetched?, permit),
                    Err(error) => return Err(abandoned(error)),
                }
            }
            _ => {
                let permit = match self.reserved.take() {
                    Some(permit) => permit,
                    None => {
                        let budget = &self.stores.read_budget;
                        let len = range.end - range.start;
                        budget.reserve(len, self.stores.timeout).await?
                    }
                };
                let stores = self.stores.clone();
                (
                    read(stores, self.meta.clone(), range.clone()).await?,
                    Some(permit),
                )
            }
        };
        self.step = (range.end - range.start).saturating_mul(2);
        self.offset = range.end;
        if self.offset < self.end {
            let next = self.next_range();
            if let Some(permit) = self.stores.read_budget.try_reserve(next.end - next.start) {
                let task = tokio::spawn(read(self.stores.clone(), self.meta.clone(), next.clone()));
                let permit = Some(permit);
                self.ahead = Some(Ahead {
                    range: next,
                    task,
                    permit,
                });
            }
        }
        self.held = permit;
        Ok(Some(bytes))
    }

    fn next_range(&self) -> Range<u64> {
        let remaining = self.end - self.offset;
        let size = if remaining <= self.chunk {
            remaining
        } else {
            self.step.min(self.chunk)
        };
        self.offset..self.offset + size
    }
}

/// 一段带 `If-Match` 的 range 请求，请求与读完 body 各受一次 `timeout`。
async fn read(
    stores: ObjectStores,
    meta: ObjectMeta,
    range: Range<u64>,
) -> Result<Bytes, ObjectStoreError> {
    let options = GetOptions::new()
        .with_range(Some(range))
        .with_if_match(meta.e_tag);
    let result = stores
        .bounded(stores.store().get_opts(&meta.location, options))
        .await?;
    stores.bounded(result.bytes()).await
}

fn abandoned(error: tokio::task::JoinError) -> ObjectStoreError {
    ObjectStoreError::Store(object_store::Error::Generic {
        store: "ObjectReader",
        source: Box::new(error),
    })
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
