//! 大对象的分段读写。S3 客户端的 `timeout` 覆盖一次请求从连接到读完 body，整对象读写的大小因此受它限制；拆成多次请求后每段单独计时，突破单次请求大小上限。读至多 2 段在内存（当前段与预取段），约 16 MiB，两段都占句柄的读缓冲额度，额度不够时不预取；写至多 4 片在途加 1 片缓冲，约 40 MiB，第一次写入时按这个峰值占句柄的写缓冲额度。

use super::shared_upload::{Committing, Remote, Shared, abort_in_background};
use super::{ObjectStoreClient, ObjectStoreError};
use crate::object_store::events::ObjectStoreOperation;
use bytes::Bytes;
use object_store::path::Path;
use object_store::{
    GetOptions, MultipartUpload, ObjectMeta, ObjectStore, PutResult, WriteMultipart,
};
use std::ops::Range;
use std::sync::atomic::Ordering;
use std::time::Instant;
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
    stores: ObjectStoreClient,
    meta: ObjectMeta,
    offset: u64,
    end: u64,
    chunk: u64,
    step: u64,
    ahead: Option<Ahead>,
    /// 上一次交出的段的额度，调用方再要下一段时它已被取走，这时归还。
    held: Option<OwnedSemaphorePermit>,
    /// `download` 与 `inline` 发响应头之前按一个完整段取好的额度，首段读完后只留首段实际长度。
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
    pub(super) fn new(stores: ObjectStoreClient, meta: ObjectMeta) -> Self {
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

    /// 按一个完整段（剩余更少时按剩余）准入，拿不到时返回 `Busy`：响应头还没发出，客户端得到 503 而不是读到一半断开的内容。
    pub(super) fn reserve_first(&mut self) -> Result<(), ObjectStoreError> {
        let steady = (self.end - self.offset).min(self.chunk);
        let permit = self.stores.read_budget.try_reserve(steady);
        self.reserved = Some(permit.ok_or(ObjectStoreError::Busy)?);
        Ok(())
    }

    /// 只读 `range` 这一段，供 `download` 与 `inline` 应答 `Range` 请求。
    pub(super) fn with_range(mut self, range: std::ops::Range<u64>) -> Self {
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

    /// 下一段内容，读完返回 `None`；读缓冲额度够时交出这一段时已发出下一段的请求。读的途中对象被改写时返回 `Precondition`，不会拼出新旧混合的内容；没有预取的段在 `timeout` 内等不到额度时返回 `Busy`。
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
                let budget = &self.stores.read_budget;
                let len = range.end - range.start;
                let permit = match self.reserved.take() {
                    Some(permit) => permit,
                    None => budget.reserve(len, self.stores.timeout).await?,
                };
                let bytes = read(self.stores.clone(), self.meta.clone(), range.clone()).await?;
                (bytes, Some(budget.shrink(permit, len)))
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
    stores: ObjectStoreClient,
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

/// 一个分片上传的内存峰值：`PARTS_IN_FLIGHT` 片在途加 1 片缓冲。
const WRITE_PEAK: u64 = ((PARTS_IN_FLIGHT + 1) * PART_SIZE) as u64;

#[derive(Debug)]
pub struct ObjectWriter {
    stores: ObjectStoreClient,
    path: Path,
    upload: Option<WriteMultipart>,
    remote: Remote,
    committing: Committing,
    /// 第一次 `write` 一次取足的写缓冲额度，`finish`、`abort` 或丢弃时归还。
    held: Option<OwnedSemaphorePermit>,
    /// 调用方声明的内容字节数上限；准入额度按 `min(上限, 峰值)` 取，写入超出时报错。
    bound: Option<u64>,
    written: u64,
    /// 写入或上限/额度校验失败后置为 `true`，拒绝后续 `write` 与 `finish`，防止提交不完整数据。
    poisoned: bool,
    /// 已通过 `finish` 或 `abort` 接管底层上传清理时置为 `true`，否则 `Drop` 触发后台 abort。
    settled: bool,
}

impl ObjectWriter {
    pub(super) fn new(
        stores: ObjectStoreClient,
        path: Path,
        upload: Box<dyn MultipartUpload>,
        bound: Option<u64>,
    ) -> Self {
        let (shared, remote, committing) = Shared::new(upload);
        Self {
            stores,
            path,
            upload: Some(WriteMultipart::new_with_chunk_size(
                Box::new(shared),
                PART_SIZE,
            )),
            remote,
            committing,
            held: None,
            bound,
            written: 0,
            poisoned: false,
            settled: false,
        }
    }

    fn poisoned_error(&self) -> ObjectStoreError {
        ObjectStoreError::Store(object_store::Error::Precondition {
            path: self.path.to_string(),
            source: "object writer is poisoned after a previous write failure".into(),
        })
    }

    /// 首次写入按峰值 40 MiB 一次取足额度，后续写入沿用该额度，并发上传不会各占一部分互相等；创建时声明了字节数上限的，峰值取 `min(上限, 40 MiB)`；超过整个额度时按整个额度。
    /// 额度与在途分片的等待都受 `timeout` 约束，等不到额度返回 `Busy`。任一校验或分片写入失败后会毒化句柄，拒绝后续 `write` 与 `finish`，调用方可显式 [`Self::abort`] 或直接丢弃由后台清理。
    pub async fn write(&mut self, mut bytes: Bytes) -> Result<(), ObjectStoreError> {
        if self.poisoned {
            return Err(self.poisoned_error());
        }
        let next_written = self.written.checked_add(bytes.len() as u64);
        if next_written.is_none()
            || self
                .bound
                .is_some_and(|bound| next_written.is_some_and(|total| total > bound))
        {
            self.poisoned = true;
            return Err(ObjectStoreError::Store(object_store::Error::Generic {
                store: "ObjectWriter",
                source: "content exceeds the declared size bound".into(),
            }));
        }
        if self.held.is_none() {
            let peak = self.bound.map_or(WRITE_PEAK, |bound| bound.min(WRITE_PEAK));
            let budget = &self.stores.write_budget;
            match budget.reserve(peak, self.stores.timeout).await {
                Ok(permit) => self.held = Some(permit),
                Err(error) => {
                    self.poisoned = true;
                    return Err(error);
                }
            }
        }
        // 每次至多放入一片，在途片数与缓冲因此不超过峰值，与调用方一次交来多少字节无关。
        while !bytes.is_empty() {
            let Some(upload) = self.upload.as_mut() else {
                self.poisoned = true;
                return Err(self.poisoned_error());
            };
            if let Err(error) = self
                .stores
                .bounded(upload.wait_for_capacity(PARTS_IN_FLIGHT))
                .await
            {
                self.poisoned = true;
                return Err(error);
            }
            let part = bytes.split_to(bytes.len().min(PART_SIZE));
            let part_len = part.len() as u64;
            upload.put(part);
            self.written += part_len;
        }
        Ok(())
    }

    /// 上传剩余分片并合并成对象。分片失败时底层已清理分片；还在等分片时超时返回 `TimedOut`，对象不会出现；合并请求发出后超时返回 [`ObjectStoreError::CommitUnknown`]，存储端可能已经合并。两种超时都由后台继续 abort。
    /// 若句柄此前已因写入或超限失败而被毒化，则立即拒绝提交并由 `Drop` 触发后台清理。
    /// 具名 disk 配了 `mirror_to` 时，主存储合并成功后再把整个对象复制到镜像，镜像失败按 `mirror_policy` 处理。
    pub async fn finish(mut self) -> Result<PutResult, ObjectStoreError> {
        let started = Instant::now();
        let upload = (!self.poisoned).then(|| self.upload.take()).flatten();
        let Some(upload) = upload else {
            let error = self.poisoned_error();
            self.stores.observe_mutation(
                ObjectStoreOperation::Put,
                &self.path,
                None,
                Some(self.written),
                started,
                Some(&error),
            );
            return Err(error);
        };
        let merged = match self.stores.bounded(upload.finish()).await {
            Err(ObjectStoreError::TimedOut) => {
                abort_in_background(self.remote.clone());
                self.settled = true;
                if self.committing.load(Ordering::SeqCst) {
                    Err(ObjectStoreError::CommitUnknown)
                } else {
                    Err(ObjectStoreError::TimedOut)
                }
            }
            outcome => {
                self.settled = true;
                outcome
            }
        };
        drop(self.held.take());
        let outcome = match merged {
            Ok(merged) => self.stores.mirror_object(&self.path).await.map(|()| merged),
            Err(error) => Err(error),
        };
        self.stores.observe_mutation(
            ObjectStoreOperation::Put,
            &self.path,
            None,
            Some(self.written),
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 放弃这次上传并清理已上传的分片，对象不会出现。
    /// 超过 `timeout` 返回 `TimedOut`，清理在后台继续，存储恢复后分片随之清掉。
    pub async fn abort(mut self) -> Result<(), ObjectStoreError> {
        let Some(upload) = self.upload.take() else {
            self.settled = true;
            return Ok(());
        };
        let aborted = self.stores.bounded(upload.abort()).await;
        if matches!(aborted, Err(ObjectStoreError::TimedOut)) {
            abort_in_background(self.remote.clone());
        }
        self.settled = true;
        aborted
    }
}

impl Drop for ObjectWriter {
    fn drop(&mut self) {
        if !self.settled {
            abort_in_background(self.remote.clone());
        }
    }
}
