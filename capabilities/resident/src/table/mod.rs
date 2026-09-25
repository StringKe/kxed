//! 本机 `ResidentTable`：32 分片索引 + 实例/字节预算 + 类型擦除邮箱。N=1
//! 没有跨进程放置表，这里只维护「我现在托管哪些实体」的本机索引；分片函数
//! 复用 `kxed_fabric::placement::key_digest`，与后续 phase 的 HRW 共用同一次哈希。

use kxed_fabric::placement::key_digest;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use tokio_util::task::TaskTracker;

/// `ResidentTable::wait_absent` 的轮询间隔；`accept_release` 用它在
/// `release_timeout` 内等待一个 slot 真正完成停用。没有完成通知信道，
/// `release_timeout` 本身已经是这条等待的硬上限，5ms 粒度可忽略不计。
const WAIT_ABSENT_POLL: Duration = Duration::from_millis(5);

pub(crate) const RESIDENT_SHARDS: usize = 32;

/// 容量耗尽时的拒绝原因；细分到具体预算，供 metrics 与错误映射复用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveError {
    Instances,
    IdBytes,
}

mod claims;
mod slot;
#[cfg(test)]
mod tests;

use claims::ClaimSet;
pub(crate) use claims::{ClaimAdmission, ClaimStamp};
pub(crate) use slot::{
    ActiveEntry, ResidentEnvelope, ResidentHandle, ResidentKey, ResidentSlot, SweepBatch,
};

/// `SweepPlan::round` 的「还没有计划」哨兵；`sweep_round` 永不取这个值，因此
/// 第一次采样总会先拍一份快照。
const NO_PLAN_ROUND: u64 = 0;

/// 一轮差分 sweep 的迭代计划。轮次开始时一次性拍下全部 key，之后每次采样只
/// 从游标继续走 `limit` 条；没有它，每次采样都要从第 0 个分片重扫全表，跑完
/// 一轮的代价是 O(n²)。
struct SweepPlan {
    round: u64,
    keys: Vec<(usize, ResidentKey)>,
    cursor: usize,
}

pub(crate) struct ResidentTable {
    shards: [RwLock<HashMap<ResidentKey, ResidentSlot>>; RESIDENT_SHARDS],
    instances: Arc<Semaphore>,
    id_bytes: Arc<Semaphore>,
    active: AtomicUsize,
    claims: ClaimSet,
    /// 当前差分 sweep 轮次；有界 sweep 只有轮转才能覆盖全部 slot，否则超出
    /// limit 的 slot 永远不会被主动回收。
    sweep_round: AtomicU64,
    sweep_plan: parking_lot::Mutex<SweepPlan>,
    /// actor、接管握手与 notify 转发的共同 join 点。它们不在 PluginManager 的
    /// managed task 组里（每实体一条，逐个注册会把关停变成 O(n)），没有这个
    /// tracker 就没有任何办法证明它们的 future 真的被析构过。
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
            active: AtomicUsize::new(0),
            claims: ClaimSet::new(instance_limit),
            sweep_round: AtomicU64::new(NO_PLAN_ROUND + 1),
            sweep_plan: parking_lot::Mutex::new(SweepPlan {
                round: NO_PLAN_ROUND,
                keys: Vec::new(),
                cursor: 0,
            }),
            tracker: TaskTracker::new(),
            #[cfg(test)]
            miss_hook: parking_lot::Mutex::new(None),
        }
    }

    /// actor 与后台任务的 spawn 入口；直接 `tokio::spawn` 出去的任务没有 join
    /// 点，关停时只能被进程退出丢弃。
    pub fn tracker(&self) -> &TaskTracker {
        &self.tracker
    }

    /// 强制取消全部在册 actor；同步不 await，`abort` 之后才轮到有界 join。
    /// 句柄先在读锁下收齐再统一 abort：abort 会唤醒 actor，让它在自己的 cleanup
    /// guard 里回头拿同一把分片写锁，持锁 abort 就是自锁。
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

    /// 在 `budget` 内等待全部 actor 与后台任务的 future 真正结束。返回 false 表示
    /// 预算耗尽，此时仍有 future 在跑，调用方必须如实报告而不是当作已收口。
    pub async fn join_actors(&self, budget: Duration) -> bool {
        self.tracker.close();
        tokio::time::timeout(budget, self.tracker.wait())
            .await
            .is_ok()
    }

    /// 接管门控入口（设计 §5.2）：`route()` 在「placement 判定本机是 owner
    /// 但本机没有 slot」时调用；只有 `Proceed` 允许立即 reserve+spawn。
    pub fn claim_begin(
        &self,
        key: &ResidentKey,
        stamp: ClaimStamp,
        now: Instant,
        ttl: Duration,
    ) -> ClaimAdmission {
        self.claims.begin(key, stamp, now, ttl)
    }

    /// 后台握手任务（`placement/claim.rs::run_handshake`）全部前任清除后
    /// 调用；同代次的下一次 `route()` 把这个 key 转成 `Proceed` 并消费掉。
    /// `round` 区分重叠的两轮握手，迟到的上一轮结论不覆盖新一轮的 in-flight。
    pub fn claim_mark_cleared(
        &self,
        key: &ResidentKey,
        round: u64,
        stamp: ClaimStamp,
        expires_at: Instant,
    ) {
        self.claims.mark_cleared(key, round, stamp, expires_at);
    }

    /// slot 已经装好，撤掉本次 `Proceed` 留下的占位。
    pub fn claim_finish(&self, key: &ResidentKey) {
        self.claims.finish(key);
    }

    /// 门控超时放弃，或 `route()` 判定 `Full` 时不需要保留占位。
    pub fn claim_abandon(&self, key: &ResidentKey, round: u64) {
        self.claims.abandon(key, round);
    }

    /// watch loop 每 tick 的周期清理：过期占位既不代表进行中的握手，也不会被
    /// 任何后续调用消费，留着只会顶满有界的握手 key 预算。
    pub fn claim_sweep(&self, now: Instant) {
        self.claims.sweep(now);
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    /// 把 `(namespace, id)` 派生成分片键与放置 key digest；调用方把返回的
    /// digest 原样传给 `get` / `insert` / `remove`，避免同一次调用重复哈希。
    pub fn digest_of(namespace: &str, id: &str) -> [u8; 16] {
        key_digest(namespace, id)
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

    /// 测试专用：下一次查表未命中、释放分片锁之后执行一次，用来确定性地构造查表与后续判定之间的交错。
    #[cfg(test)]
    pub fn on_next_miss(&self, hook: impl FnOnce() + Send + 'static) {
        *self.miss_hook.lock() = Some(Box::new(hook));
    }

    /// `accept_release` 在 `release_timeout` 内轮询等待一个 slot 真正从表
    /// 里消失；没有专门的完成通知信道，见 `WAIT_ABSENT_POLL` 的取舍说明。
    pub async fn wait_absent(&self, key: &ResidentKey, digest: &[u8; 16]) {
        loop {
            if self.get(key, digest).is_none() {
                return;
            }
            tokio::time::sleep(WAIT_ABSENT_POLL).await;
        }
    }

    /// 租约失效后的全量回收：对每个已激活 slot 撤销归属并发 relocate。只在租
    /// 约失效这个罕见事件上走 O(active) 扫描，不参与常规 tick。
    pub fn relocate_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.ownership.revoke();
                slot.relocate.notify_one();
            }
        }
    }

    /// 视图变化后开启新一轮 sweep：上一轮的覆盖结论按旧候选集做出，全部 slot
    /// 都要按新视图重新判定一次。上一轮的迭代计划随轮次作废。
    pub fn begin_sweep_round(&self) {
        self.advance_round();
    }

    fn advance_round(&self) {
        let round = self.sweep_round.load(Ordering::Relaxed);
        self.sweep_round.store(
            round.wrapping_add(1).max(NO_PLAN_ROUND + 1),
            Ordering::Relaxed,
        );
    }

    /// watch loop 差分 pass 用：至多采样 `limit` 条本轮还没采过的已激活记录，全部采完就自动进入下一轮并报告 `completed`。sweep 不承担安全性，跳过的记录会在自己的下一次调用里被 `admit()` 正确处理。
    /// 本轮第一次调用拍一份 key 快照（O(n)），之后每次调用只从游标走 `limit` 条（O(limit)），整轮总代价因此是 O(n)；快照上界是 `instances_limit` 个 `ResidentKey`（默认 16384），与已激活实体同数量级。
    /// 快照之后新插入的 slot 本轮不采、下一轮才轮到；快照之后被停用的 slot 查不到就跳过，既不报错也不消耗 `limit` 预算。轮转保证每条记录最终都被采到，且不依赖 `HashMap` 迭代序稳定。
    pub fn sample_active(&self, limit: usize) -> SweepBatch {
        let round = self.sweep_round.load(Ordering::Relaxed);
        let mut plan = self.sweep_plan.lock();
        if plan.round != round {
            *plan = SweepPlan {
                round,
                keys: self.snapshot_keys(),
                cursor: 0,
            };
        }
        let mut entries = Vec::new();
        while plan.cursor < plan.keys.len() && entries.len() < limit {
            let cursor = plan.cursor;
            plan.cursor += 1;
            let (shard_index, key) = &plan.keys[cursor];
            let shard = self.shards[*shard_index].read();
            if let Some(slot) = shard.get(key) {
                entries.push(ActiveEntry {
                    key_digest: slot.key_digest,
                    relocate: slot.relocate.clone(),
                    ownership: slot.ownership.clone(),
                });
            }
        }
        let completed = plan.cursor >= plan.keys.len();
        if completed {
            self.advance_round();
        }
        SweepBatch { entries, completed }
    }

    fn snapshot_keys(&self) -> Vec<(usize, ResidentKey)> {
        let mut keys = Vec::with_capacity(self.active());
        for (index, shard) in self.shards.iter().enumerate() {
            keys.extend(shard.read().keys().map(|key| (index, key.clone())));
        }
        keys
    }

    /// 尝试预留一个实例名额与该 id 的字节预算；容量耗尽时立即失败，不排队
    /// 等待——`Busy` 对调用方必须是即时可重试的信号，不是隐性阻塞。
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

    /// 在持有写锁期间完成「再检查一次是否已存在，复核提交条件，否则插入」。
    /// `guard` 在确认 key 缺席之后、插入之前求值：调用方在锁外做的归属判定可
    /// 能已被 OS 级挂起拖过一整个 takeover window，false 时不插入也不计数。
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
        // 计数留在临界区内：同一个 key 必然落在同一分片，插入与删除被同一把写
        // 锁串行化，`fetch_sub` 不可能排到配对的 `fetch_add` 之前把 active 从
        // 0 环绕成 `usize::MAX`，那会让租约永不续约、本进程永久 Unavailable。
        self.active.fetch_add(1, Ordering::Relaxed);
        drop(shard);
        Some(handle)
    }

    /// actor 完成 Deactivating 后自摘：只有 fence 仍匹配时才移除，防止一个
    /// 已经被新激活替换的旧 slot 误删新 slot（本 slice 不会发生，因为冷激活
    /// 只在 slot 缺席时发生，但保持这条检查让语义在下一 phase 仍然成立）。
    pub fn remove_if_fence_matches(&self, key: &ResidentKey, digest: &[u8; 16], fence: u64) {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if shard.get(key).is_some_and(|slot| slot.fence == fence) {
            shard.remove(key);
            self.active.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// 通知全部在册 slot 关停：先撤销归属凭证再发信号，业务的自驱 IO 因此在
    /// `deactivate` 开始之前就能停下。实际停用异步完成，这里只广播不等待，
    /// 等待是 `ResidentService::wait_drained` 的事。
    pub fn notify_shutdown_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.ownership.revoke();
                slot.shutdown.notify_one();
            }
        }
    }
}
