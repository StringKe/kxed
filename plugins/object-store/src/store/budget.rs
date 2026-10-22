//! 读写缓冲字节预算：读进内存、尚未被调用方取走的段，以及一个分片上传按峰值一次取足的份额，各占一份额度。额度属于
//! plugin 发布的全部句柄（缺省存储与各具名 disk）及其克隆，只在发布之前设定；与 HttpClient 的回包字节预算同一写法。

use super::ObjectStoreError;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 读与写两份额度，由 [`super::ObjectStoreClient::with_buffers`] 装到句柄上，多个句柄装同一份即共用。
#[derive(Clone, Debug)]
pub(crate) struct Buffers {
    pub(super) read: BufferBudget,
    pub(super) write: BufferBudget,
}

impl Buffers {
    pub(crate) fn new(read: u64, write: u64) -> Self {
        Self {
            read: BufferBudget::new(read),
            write: BufferBudget::new(write),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct BufferBudget {
    permits: Arc<Semaphore>,
    bytes: u32,
}

impl BufferBudget {
    /// `bytes` 截到 1..=u32::MAX，`acquire_many` 一次只收 u32 个名额。
    pub(super) fn new(bytes: u64) -> Self {
        let bytes = u32::try_from(bytes).unwrap_or(u32::MAX).max(1);
        Self {
            permits: Arc::new(Semaphore::new(bytes as usize)),
            bytes,
        }
    }

    /// 超过整个预算的段按整个预算计，空闲时总能读出一段。
    fn cost(&self, len: u64) -> u32 {
        u32::try_from(len).unwrap_or(u32::MAX).min(self.bytes)
    }

    pub(super) fn try_reserve(&self, len: u64) -> Option<OwnedSemaphorePermit> {
        self.permits
            .clone()
            .try_acquire_many_owned(self.cost(len))
            .ok()
    }

    /// 只留 `len` 字节的额度，其余归还。
    pub(super) fn shrink(
        &self,
        mut permit: OwnedSemaphorePermit,
        len: u64,
    ) -> OwnedSemaphorePermit {
        permit.split(self.cost(len) as usize).unwrap_or(permit)
    }

    /// 响应头已发出后的段与分片上传的一次性准入等额度，`timeout` 内等不到返回 `Busy`。
    pub(super) async fn reserve(
        &self,
        len: u64,
        timeout: Duration,
    ) -> Result<OwnedSemaphorePermit, ObjectStoreError> {
        self.acquire(self.cost(len), timeout).await
    }

    /// 把已持有的额度补到 `len` 字节（同样按整个额度封顶），`timeout` 内等不到返回 `Busy`；持有的部分不先归还。
    pub(super) async fn grow(
        &self,
        permit: &mut OwnedSemaphorePermit,
        len: u64,
        timeout: Duration,
    ) -> Result<(), ObjectStoreError> {
        let held = u32::try_from(permit.num_permits()).unwrap_or(u32::MAX);
        let wanted = self.cost(len);
        if wanted > held {
            permit.merge(self.acquire(wanted - held, timeout).await?);
        }
        Ok(())
    }

    async fn acquire(
        &self,
        permits: u32,
        timeout: Duration,
    ) -> Result<OwnedSemaphorePermit, ObjectStoreError> {
        let acquire = self.permits.clone().acquire_many_owned(permits);
        match tokio::time::timeout(timeout, acquire).await {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) | Err(_) => Err(ObjectStoreError::Busy),
        }
    }
}
