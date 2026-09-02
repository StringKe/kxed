//! 本机 `ResidentTable`：32 分片索引 + 实例/字节预算 + 类型擦除邮箱。N=1
//! 没有跨进程放置表，这里只维护「我现在托管哪些实体」的本机索引；分片函数
//! 复用 `kxed_fabric::placement::key_digest`，与后续 phase 的 HRW 共用同一次哈希。

use crate::ResidentId;
use kxed_fabric::placement::key_digest;
use parking_lot::RwLock;
use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};

/// `ResidentTable::wait_absent` 的轮询间隔；`accept_release` 用它在
/// `release_timeout` 内等待一个 slot 真正完成停用。没有完成通知信道，
/// `release_timeout` 本身已经是这条等待的硬上限，5ms 粒度可忽略不计。
const WAIT_ABSENT_POLL: Duration = Duration::from_millis(5);

pub(crate) const RESIDENT_SHARDS: usize = 32;

/// 表内定位一个实体的复合键；`kind` 来自 `Resident::KIND`，与业务 id 一起
/// 区分同一进程里挂载的不同 Resident 类型。
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ResidentKey {
    pub kind: u16,
    pub id: ResidentId,
}

/// actor 邮箱里的类型擦除消息；实际类型由持有该 slot 的调用方与 actor 任务
/// 共同决定（都由同一个 `R::KIND` 钉住），downcast 失败即框架不变量被打破。
pub(crate) type ResidentEnvelope = Box<dyn Any + Send>;

/// 一个已激活实体在本机的全部资源：邮箱、关停信号、fence 与容量凭证，随
/// `Drop` 归还。`key_digest` 与放置 HRW 共用同一次哈希，`verified_epoch` 是
/// `admit()` 的记忆化标记，`relocate` 是差分 pass 触发 `Relocated` 的信号。
pub(crate) struct ResidentSlot {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub shutdown: Arc<Notify>,
    pub relocate: Arc<Notify>,
    pub fence: u64,
    pub key_digest: [u8; 16],
    pub verified_epoch: Arc<AtomicU64>,
    _instance: OwnedSemaphorePermit,
    _id_bytes: OwnedSemaphorePermit,
}

impl ResidentSlot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        inbox: mpsc::Sender<ResidentEnvelope>,
        shutdown: Arc<Notify>,
        relocate: Arc<Notify>,
        fence: u64,
        key_digest: [u8; 16],
        verified_epoch: u64,
        instance: OwnedSemaphorePermit,
        id_bytes: OwnedSemaphorePermit,
    ) -> Self {
        Self {
            inbox,
            shutdown,
            relocate,
            fence,
            key_digest,
            verified_epoch: Arc::new(AtomicU64::new(verified_epoch)),
            _instance: instance,
            _id_bytes: id_bytes,
        }
    }
}

/// 一个已存在实体的把手快照，供调用方在不持有分片锁的情况下投递消息、做
/// `verified_epoch` 记忆化，以及（`relocate`）触发一次 `Relocated` 停
/// 用——`accept_release` 用它把不再是 owner 但仍有 slot 的实体推向 Yielding。
#[derive(Clone)]
pub(crate) struct ResidentHandle {
    pub inbox: mpsc::Sender<ResidentEnvelope>,
    pub verified_epoch: Arc<AtomicU64>,
    pub relocate: Arc<Notify>,
}

/// watch loop 差分 pass 采样到的一条已激活记录；只携带 sweep 需要的两样东
/// 西，不携带 `ResidentKey`——sweep 只需要判断「还归不归我」与「怎么通知它」。
pub(crate) struct ActiveEntry {
    pub key_digest: [u8; 16],
    pub relocate: Arc<Notify>,
}

/// 容量耗尽时的拒绝原因；细分到具体预算，供 metrics 与错误映射复用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveError {
    Instances,
    IdBytes,
}

mod claims;
#[cfg(test)]
mod tests;

pub(crate) use claims::ClaimAdmission;
use claims::ClaimSet;

pub(crate) struct ResidentTable {
    shards: [RwLock<HashMap<ResidentKey, ResidentSlot>>; RESIDENT_SHARDS],
    instances: Arc<Semaphore>,
    id_bytes: Arc<Semaphore>,
    active: AtomicUsize,
    claims: ClaimSet,
    /// 差分 sweep 上次停下的位置（按 shard 顺序展平后的下标）；有界 sweep 只有
    /// 轮转才能覆盖全部 slot，否则超出 limit 的 slot 永远不会被主动回收。
    sweep_cursor: AtomicUsize,
}

impl ResidentTable {
    pub fn new(instance_limit: usize, id_byte_limit: usize) -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(HashMap::new())),
            instances: Arc::new(Semaphore::new(instance_limit)),
            id_bytes: Arc::new(Semaphore::new(id_byte_limit)),
            active: AtomicUsize::new(0),
            claims: ClaimSet::new(instance_limit),
            sweep_cursor: AtomicUsize::new(0),
        }
    }

    /// 接管门控入口（设计 §5.2）：`route()` 在「placement 判定本机是 owner
    /// 但本机没有 slot」时调用；只有 `Proceed` 允许立即 reserve+spawn。
    pub fn claim_begin(&self, key: &ResidentKey, epoch: u64) -> ClaimAdmission {
        self.claims.begin(key, epoch)
    }

    /// 后台握手任务（`placement/claim.rs::run_handshake`）全部前任清除后
    /// 调用；同 `epoch` 的下一次 `route()` 把这个 key 转成 `Proceed` 并消费掉。
    pub fn claim_mark_cleared(&self, key: &ResidentKey, epoch: u64) {
        self.claims.mark_cleared(key, epoch);
    }

    /// 门控超时放弃，或 `route()` 判定 `Full` 时不需要保留占位。
    pub fn claim_abandon(&self, key: &ResidentKey) {
        self.claims.abandon(key);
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
        let shard = self.shards[Self::shard_index(digest)].read();
        shard.get(key).map(|slot| ResidentHandle {
            inbox: slot.inbox.clone(),
            verified_epoch: slot.verified_epoch.clone(),
            relocate: slot.relocate.clone(),
        })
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

    /// 租约失效后的全量回收：对每个已激活 slot 发 relocate。只在租约失效这个
    /// 罕见事件上走 O(active) 扫描，不参与常规 tick。
    pub fn relocate_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.relocate.notify_one();
            }
        }
    }

    /// watch loop 差分 pass 用：从上次停下的位置起至多采样 `limit` 条已激活
    /// 记录，走到末尾就回绕。sweep 不承担安全性，跳过的记录会在自己的下一次
    /// 调用里被 `admit()` 正确处理；轮转只保证每条记录最终都会被主动回收。
    pub fn sample_active(&self, limit: usize) -> Vec<ActiveEntry> {
        let skip = self.sweep_cursor.load(Ordering::Relaxed);
        let mut sampled = Vec::new();
        let mut seen = 0usize;
        for shard in &self.shards {
            for slot in shard.read().values() {
                seen += 1;
                if seen <= skip {
                    continue;
                }
                if sampled.len() >= limit {
                    self.sweep_cursor.store(seen - 1, Ordering::Relaxed);
                    return sampled;
                }
                sampled.push(ActiveEntry {
                    key_digest: slot.key_digest,
                    relocate: slot.relocate.clone(),
                });
            }
        }
        self.sweep_cursor.store(0, Ordering::Relaxed);
        if sampled.is_empty() && skip > 0 {
            return self.sample_active(limit);
        }
        sampled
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

    /// 在持有写锁期间完成「再检查一次是否已存在，否则插入」，避免并发冷激活
    /// 为同一个 id 竞态出两个 actor：并发调用方要么复用刚插入的 slot，要么
    /// 各自拿到不同的容量许可证后把多余的一份还给信号量。
    pub fn insert_if_absent(
        &self,
        key: ResidentKey,
        digest: &[u8; 16],
        make_slot: impl FnOnce() -> ResidentSlot,
    ) -> ResidentHandle {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if let Some(existing) = shard.get(&key) {
            return ResidentHandle {
                inbox: existing.inbox.clone(),
                verified_epoch: existing.verified_epoch.clone(),
                relocate: existing.relocate.clone(),
            };
        }
        let slot = make_slot();
        let handle = ResidentHandle {
            inbox: slot.inbox.clone(),
            verified_epoch: slot.verified_epoch.clone(),
            relocate: slot.relocate.clone(),
        };
        shard.insert(key, slot);
        drop(shard);
        self.active.fetch_add(1, Ordering::Relaxed);
        handle
    }

    /// actor 完成 Deactivating 后自摘：只有 fence 仍匹配时才移除，防止一个
    /// 已经被新激活替换的旧 slot 误删新 slot（本 slice 不会发生，因为冷激活
    /// 只在 slot 缺席时发生，但保持这条检查让语义在下一 phase 仍然成立）。
    pub fn remove_if_fence_matches(&self, key: &ResidentKey, digest: &[u8; 16], fence: u64) {
        let mut shard = self.shards[Self::shard_index(digest)].write();
        if shard.get(key).is_some_and(|slot| slot.fence == fence) {
            shard.remove(key);
            drop(shard);
            self.active.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// 通知全部在册 slot 关停；实际停用由各自的 actor 任务异步完成并自摘，
    /// 这里只广播信号，不等待、不阻塞调用方。
    pub fn notify_shutdown_all(&self) {
        for shard in &self.shards {
            for slot in shard.read().values() {
                slot.shutdown.notify_one();
            }
        }
    }
}
