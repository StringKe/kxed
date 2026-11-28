//! 本地活跃实体注册表：32 分片并发索引、实例与内存字节配额信号量及后台任务跟踪器。

use crate::fabric::placement::key_digest;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use tokio_util::task::TaskTracker;

/// `ResidentTable::wait_absent` 轮询 slot 离表的间隔。
const WAIT_ABSENT_POLL: Duration = Duration::from_millis(5);

pub(crate) const RESIDENT_SHARDS: usize = 32;

/// 容量信号量预留失败的具体预算分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveError {
    Instances,
    IdBytes,
}

mod claims;
mod slot;
mod sweep;
#[cfg(test)]
mod tests;

use claims::ClaimSet;
pub(crate) use claims::{ClaimAdmission, ClaimStamp};
pub(crate) use slot::{
    ActiveEntry, MailboxPermit, ResidentEnvelope, ResidentHandle, ResidentKey, ResidentSlot,
    ShutdownSignal, SweepBatch,
};
use sweep::{SweepPlan, NO_PLAN_ROUND};

pub(crate) struct ResidentTable {
    shards: [RwLock<HashMap<ResidentKey, ResidentSlot>>; RESIDENT_SHARDS],
    instances: Arc<Semaphore>,
    id_bytes: Arc<Semaphore>,
    mailbox_bytes: Arc<Semaphore>,
    mailbox_bytes_limit: usize,
    active: AtomicUsize,
    claims: ClaimSet,
    /// 当前有界差分扫描轮次号。
    sweep_round: AtomicU64,
    sweep_plan: parking_lot::Mutex<SweepPlan>,
    /// 统一跟踪全部实体 actor、接管握手与通知转发任务的生命周期，供停机阶段有界等待析构完成。
    tracker: TaskTracker,
    #[cfg(test)]
    miss_hook: parking_lot::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl ResidentTable {
    pub fn new(instance_limit: usize, id_byte_limit: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(HashMap::new())),
            instances: Arc::new(Semaphore::new(instance_limit)),
            id_bytes: Arc::new(Semaphore::new(id_byte_limit)),
            mailbox_bytes: Arc::new(Semaphore::new(u32::MAX as usize)),
            mailbox_bytes_limit: u32::MAX as usize,
            active: AtomicUsize::new(0),
            claims: ClaimSet::new(instance_limit),
            sweep_round: AtomicU64::new(NO_PLAN_ROUND + 1),
            sweep_plan: parking_lot::Mutex::new(SweepPlan::default()),
            tracker: TaskTracker::new(),
            #[cfg(test)]
            miss_hook: parking_lot::Mutex::new(None),
        }
    }

    /// 配置进程级邮箱字节预算上限，须在共享表实例前调用。
    pub fn with_mailbox_bytes(mut self, limit: usize) -> Self {
        self.mailbox_bytes = Arc::new(Semaphore::new(limit));
        self.mailbox_bytes_limit = limit;
        self
    }

    pub fn tracker(&self) -> &TaskTracker {
        &self.tracker
    }

    /// 先在分片读锁下收集全部取消句柄，释放锁后再逐一调用 `abort()`，避免唤醒的清理钩子重入同一分片写锁。
    pub fn abort_actors(&self) {
        let mut handles: Vec<AbortHandle> = Vec::new();
        for shard in &self.shards {
            for slot in shard.read().values() {
                if let Some(handle) = slot.abort.get() {
                    handles.push(handle.clone());
                }
            }
        }
        for handle in handles {
            handle.abort();
        }
    }

    /// 关闭跟踪器并在 `budget` 时限内等待全部任务结束；超时返回 `false`。
    pub async fn join_actors(&self, budget: Duration) -> bool {
        self.tracker.close();
        tokio::time::timeout(budget, self.tracker.wait())
            .await
            .is_ok()
    }

    pub fn claim_begin(
        &self,
        key: &ResidentKey,
        stamp: ClaimStamp,
        now: Instant,
        ttl: Duration,
    ) -> ClaimAdmission {
        self.claims.begin(key, stamp, now, ttl)
    }

    pub fn claim_mark_cleared(
        &self,
        key: &ResidentKey,
        round: u64,
        stamp: ClaimStamp,
        expires_at: Instant,
    ) {
        self.claims.mark_cleared(key, round, stamp, expires_at);
    }

    pub fn claim_finish(&self, key: &ResidentKey) {
        self.claims.finish(key);
    }

    pub fn claim_abandon(&self, key: &ResidentKey, round: u64) {
        self.claims.abandon(key, round);
    }

    pub fn claim_sweep(&self, now: Instant) {
        self.claims.sweep(now);
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    /// 派生 `(name, id)` 的 128 位摘要，供分片定位与 HRW 放置共享。
    pub fn digest_of(name: &str, id: &str) -> [u8; 16] {
        key_digest(name, id)
    }

    fn shard_index(digest: &[u8; 16]) -> usize {
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&digest[..8]);
        (u64::from_be_bytes(prefix) % RESIDENT_SHARDS as u64) as usize
    }

    pub fn get(&self, key: &ResidentKey, digest: &[u8; 16]) -> Option<ResidentHandle> {
        let handle = self.shards[Self::shard_index(digest)]
            .read()
            .get(key)
            .map(ResidentSlot::handle);
        #[cfg(test)]
        if handle.is_none() {
            let hook = self.miss_hook.lock().take();
            if let Some(hook) = hook {
                hook();
            }
        }
        handle
    }

    /// 测试专用：在下一次查表未命中并释放分片读锁后触发一次回调，构造并发交错。
    #[cfg(test)]
    pub fn on_next_miss(&self, hook: impl FnOnce() + Send + 'static) {
        *self.miss_hook.lock() = Some(Box::new(hook));
    }

    /// 轮询等待指定 key 的 slot 完成停用并从表中移除。
    pub async fn wait_absent(&self, key: &ResidentKey, digest: &[u8; 16]) {
        loop {
            if self.get(key, digest).is_none() {
                return;
            }
            tokio::time::sleep(WAIT_ABSENT_POLL).await;
        }
    }

    /// 租约过期后的全量回收：撤销全部在册 slot 的归属令牌并发出让出通知。
    pub fn relocate_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.ownership.revoke();
                slot.relocate.notify_one();
            }
        }
    }

    /// 非阻塞预留单个实例槽位与对应标识字节配额，任一耗尽时立即返回错误而不排队等待。
    pub fn try_reserve(
        &self,
        id_bytes: usize,
    ) -> Result<(OwnedSemaphorePermit, OwnedSemaphorePermit), ReserveError> {
        let instance = self
            .instances
            .clone()
            .try_acquire_owned()
            .map_err(|_| ReserveError::Instances)?;
        let bytes = u32::try_from(id_bytes).unwrap_or(u32::MAX);
        let id_bytes = self
            .id_bytes
            .clone()
            .try_acquire_many_owned(bytes)
            .map_err(|_| ReserveError::IdBytes)?;
        Ok((instance, id_bytes))
    }

    /// 在分片写锁内复核 key 未落表且 `guard()` 成立后插入新 slot，并在同一锁作用域内维护 `active` 计数。
    pub fn insert_if_absent(
        &self,
        key: ResidentKey,
        digest: &[u8; 16],
        guard: impl FnOnce() -> bool,
        make_slot: impl FnOnce() -> ResidentSlot,
    ) -> Option<ResidentHandle> {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if let Some(existing) = shard.get(&key) {
            return Some(existing.handle());
        }
        if !guard() {
            return None;
        }
        let slot = make_slot();
        let handle = slot.handle();
        shard.insert(key, slot);
        self.active.fetch_add(1, Ordering::Relaxed);
        drop(shard);
        Some(handle)
    }

    /// 仅当表内记录的 `fence` 与当前退出实例一致时移除 slot 并递减 `active` 计数。
    pub fn remove_if_fence_matches(&self, key: &ResidentKey, digest: &[u8; 16], fence: u64) {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if shard.get(key).is_some_and(|slot| slot.fence == fence) {
            shard.remove(key);
            self.active.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// 向全部在册 slot 广播关停信号并同步撤销归属令牌。
    pub fn notify_shutdown_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.shutdown.request(&slot.ownership);
            }
        }
    }
}
