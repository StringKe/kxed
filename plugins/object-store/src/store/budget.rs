//! 读写缓冲字节预算：读进内存、尚未被调用方取走的段，以及写入后还在缓冲或在途的分片，各占一份额度。额度属于一个
//! `ObjectStoreClient` 句柄及其克隆，只在 plugin 发布句柄之前设定；与 HttpClient 的回包字节预算同一写法。

use super::ObjectStoreError;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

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

    /// 响应头已发出后的段等额度，`timeout` 内等不到返回 `Busy`。
    pub(super) async fn reserve(
        &self,
        len: u64,
        timeout: Duration,
    ) -> Result<OwnedSemaphorePermit, ObjectStoreError> {
        self.acquire(self.cost(len), timeout).await
    }

    /// 把 `held` 调到 `target` 字节：多出的归还，不够的在 `timeout` 内补齐，等不到返回 `Busy`。`target` 按整个预算封顶，
    /// 单独一个持有者因此不会等自己占着的额度。
    pub(super) async fn hold(
        &self,
        held: &mut Option<OwnedSemaphorePermit>,
        target: u64,
        timeout: Duration,
    ) -> Result<(), ObjectStoreError> {
        let target = self.cost(target) as usize;
        let current = held.as_ref().map_or(0, OwnedSemaphorePermit::num_permits);
        if let Some(permit) = held.as_mut().filter(|_| target <= current) {
            drop(permit.split(current - target));
            return Ok(());
        }
        let more = u32::try_from(target - current).unwrap_or(u32::MAX);
        let mut more = self.acquire(more, timeout).await?;
        if let Some(permit) = held.take() {
            more.merge(permit);
        }
        *held = Some(more);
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
